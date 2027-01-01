import type {
  AuthResponse,
  DashboardStats,
  FamilyDetails,
  FamilyJoinResponse,
  FamilyLeaveResponse,
  FamilyListResponse,
  FamilyMember,
  FamilySwitchResponse,
  FileItem,
  Folder,
  PublicShareInfo,
  SearchParams,
  ShareLink,
  StorageAccount,
  StorageConfig,
  TrashItem,
  User,
} from './types';

export function resolveApiBaseUrl(): string {
  const custom = typeof window !== 'undefined' ? localStorage.getItem('famdoc_api_base_url') : null;
  if (custom) return custom.trim().replace(/\/+$/, '');

  const envUrl = import.meta.env.VITE_API_BASE_URL || import.meta.env.VITE_API_URL;
  if (envUrl) return envUrl.trim().replace(/\/+$/, '');

  if (typeof window !== 'undefined' && window.location) {
    const host = window.location.hostname;
    // On production hosts (e.g. Vercel), connect directly to Railway backend
    if (
      host &&
      host !== 'localhost' &&
      host !== '127.0.0.1'
    ) {
      return 'https://famdoc-api-production-4260f70c.up.railway.app';
    }
  }
  return '';
}

export const API_BASE_URL = resolveApiBaseUrl();

export class ApiError extends Error {
  status: number;
  details?: unknown;
  data?: Record<string, unknown>;

  constructor(message: string, status: number, details?: unknown, data?: Record<string, unknown>) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.details = details;
    this.data = data;
  }
}

function translateValidationError(field: string, message: string): string {
  const cleanMsg = message.replace(/^value error,\s*/i, '');
  if (cleanMsg.toLowerCase().startsWith(field.toLowerCase())) {
    return cleanMsg.charAt(0).toUpperCase() + cleanMsg.slice(1);
  }

  let friendlyField = field.charAt(0).toUpperCase() + field.slice(1);
  friendlyField = friendlyField.replace(/_/g, ' ');

  let friendlyMsg = cleanMsg;
  if (cleanMsg.includes("match pattern '^[a-zA-Z0-9_]+$'")) {
    friendlyMsg = 'should contain only letters, numbers, and underscores (no spaces or special characters).';
  } else if (cleanMsg.includes('match pattern')) {
    friendlyMsg = 'contains unsupported characters.';
  } else if (cleanMsg === 'Field required') {
    friendlyMsg = 'is required.';
  } else if (cleanMsg.includes('valid email address')) {
    friendlyMsg = 'must be a valid email address.';
  } else if (cleanMsg.includes('at least')) {
    const match = cleanMsg.match(/at least (\d+)/);
    friendlyMsg = match ? `must be at least ${match[1]} characters long.` : 'is too short.';
  } else if (cleanMsg.includes('at most')) {
    const match = cleanMsg.match(/at most (\d+)/);
    friendlyMsg = match ? `must be at most ${match[1]} characters long.` : 'is too long.';
  }

  return `${friendlyField} ${friendlyMsg}`;
}

async function performRequest<T>(path: string, options: RequestInit = {}): Promise<T> {
  if (typeof navigator !== 'undefined' && navigator.onLine === false) {
    throw new ApiError('You appear to be offline. Please check your network connection.', 0);
  }

  const baseUrl = resolveApiBaseUrl();
  const url = `${baseUrl}${path}`;
  const headers = new Headers(options.headers || {});

  if (!(options.body instanceof FormData) && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }

  const token = typeof window !== 'undefined' ? localStorage.getItem('famdoc_token') : null;
  if (token && !headers.has('Authorization')) {
    headers.set('Authorization', `Bearer ${token}`);
  }

  const response = await fetch(url, {
    ...options,
    headers,
  });

  if (response.status === 401) {
    const cleanPath = path.split('?')[0];
    const isAuthCredentialEndpoint =
      cleanPath === '/api/auth/login' ||
      cleanPath === '/api/auth/family-login' ||
      cleanPath === '/api/auth/family-login/verify-otp' ||
      cleanPath === '/api/auth/family-login/resend-otp' ||
      cleanPath === '/api/auth/register' ||
      cleanPath === '/api/auth/google/verify';

    let detailMsg = '';
    let errBody: Record<string, unknown> | undefined;
    try {
      const errData = await response.json();
      if (errData && typeof errData === 'object') {
        errBody = errData as Record<string, unknown>;
      }
      if (typeof errData.detail === 'string') {
        detailMsg = errData.detail;
      } else if (Array.isArray(errData.detail) && errData.detail.length > 0) {
        const firstErr = errData.detail[0];
        const field = firstErr.loc ? firstErr.loc[firstErr.loc.length - 1] : 'field';
        detailMsg = translateValidationError(String(field), firstErr.msg || 'Invalid value');
      }
    } catch {
      // JSON parse failed, fall back to contextual default
    }

    if (!isAuthCredentialEndpoint && typeof window !== 'undefined') {
      const isMockToken = token && token.startsWith('mock_e2e_');
      if (!isMockToken) {
        localStorage.removeItem('famdoc_token');
        localStorage.removeItem('famdoc_session_id');
        localStorage.removeItem('famdoc_user');
        const hash = window.location.hash || '';
        const pathname = window.location.pathname || '';
        const isPublic =
          hash.includes('login') ||
          hash.includes('register') ||
          hash.includes('join') ||
          hash.includes('forgot-password') ||
          hash.includes('shared') ||
          pathname.includes('login') ||
          pathname.includes('register') ||
          pathname.includes('join') ||
          pathname.includes('forgot-password') ||
          pathname.includes('shared');

        if (!isPublic) {
          window.location.href = '#/login';
        }
      }
    }

    const fallbackMsg = isAuthCredentialEndpoint
      ? 'Authentication failed. Please check your credentials and try again.'
      : 'Session expired. Please log in again.';
    throw new ApiError(detailMsg || fallbackMsg, 401, undefined, errBody);
  }

  if (!response.ok) {
    let errorMsg = `Server error (${response.status})`;
    let errBody: Record<string, unknown> | undefined;
    try {
      const errData = await response.json();
      if (errData && typeof errData === 'object') {
        errBody = errData as Record<string, unknown>;
      }
      if (typeof errData.detail === 'string') {
        errorMsg = errData.detail;
      } else if (Array.isArray(errData.detail) && errData.detail.length > 0) {
        const firstErr = errData.detail[0];
        const field = firstErr.loc ? firstErr.loc[firstErr.loc.length - 1] : 'field';
        errorMsg = translateValidationError(String(field), firstErr.msg || 'Invalid value');
      }
    } catch {
      // JSON parse failed, use fallback message
    }
    throw new ApiError(errorMsg, response.status, undefined, errBody);
  }

  if (response.status === 204) {
    return {} as T;
  }

  return response.json();
}

export const api = {
  request: performRequest,

  auth: {
    async register(username: string, email: string, password: string): Promise<AuthResponse> {
      return performRequest<AuthResponse>('/api/auth/register', {
        method: 'POST',
        body: JSON.stringify({ username, email, password }),
      });
    },

    async login(email: string, password: string): Promise<AuthResponse> {
      const data = await performRequest<AuthResponse>('/api/auth/login', {
        method: 'POST',
        body: JSON.stringify({ email, password }),
      });
      if (data && data.access_token && typeof window !== 'undefined') {
        localStorage.setItem('famdoc_token', data.access_token);
        if (data.session_id) {
          localStorage.setItem('famdoc_session_id', data.session_id);
        }
        if (data.user) {
          localStorage.setItem('famdoc_user', JSON.stringify(data.user));
        }
      }
      return data;
    },

    async googleVerify(idToken: string, inviteCode?: string): Promise<AuthResponse> {
      const data = await performRequest<AuthResponse>('/api/auth/google/verify', {
        method: 'POST',
        body: JSON.stringify({
          id_token: idToken,
          invite_code: inviteCode,
        }),
      });
      if (data && data.access_token && typeof window !== 'undefined') {
        localStorage.setItem('famdoc_token', data.access_token);
        if (data.session_id) {
          localStorage.setItem('famdoc_session_id', data.session_id);
        }
        if (data.user) {
          localStorage.setItem('famdoc_user', JSON.stringify(data.user));
        }
      }
      return data;
    },

    async joinFamily(username: string, email: string, secretCode: string, password?: string): Promise<AuthResponse> {
      const payload: { username: string; email: string; secret_code: string; password?: string } = {
        username,
        email,
        secret_code: secretCode,
      };
      if (password && password.trim()) {
        payload.password = password;
      }
      const data = await performRequest<AuthResponse>('/api/auth/family-login', {
        method: 'POST',
        body: JSON.stringify(payload),
      });
      if (data && data.access_token && typeof window !== 'undefined') {
        localStorage.setItem('famdoc_token', data.access_token);
        if (data.session_id) {
          localStorage.setItem('famdoc_session_id', data.session_id);
        }
        if (data.user) {
          localStorage.setItem('famdoc_user', JSON.stringify(data.user));
        }
      }
      return data;
    },

    async verifyJoinOtp(email: string, secretCode: string, otpCode: string): Promise<AuthResponse> {
      const data = await performRequest<AuthResponse>('/api/auth/family-login/verify-otp', {
        method: 'POST',
        body: JSON.stringify({
          email,
          secret_code: secretCode,
          otp_code: otpCode,
        }),
      });
      if (data && data.access_token && typeof window !== 'undefined') {
        localStorage.setItem('famdoc_token', data.access_token);
        if (data.session_id) {
          localStorage.setItem('famdoc_session_id', data.session_id);
        }
        if (data.user) {
          localStorage.setItem('famdoc_user', JSON.stringify(data.user));
        }
      }
      return data;
    },

    async resendJoinOtp(email: string, secretCode: string): Promise<{ message: string; email: string; family_name: string }> {
      return performRequest('/api/auth/family-login/resend-otp', {
        method: 'POST',
        body: JSON.stringify({
          email,
          secret_code: secretCode,
        }),
      });
    },

    async me(): Promise<User> {
      const user = await performRequest<User>('/api/auth/me');
      if (user && typeof window !== 'undefined') {
        localStorage.setItem('famdoc_user', JSON.stringify(user));
      }
      return user;
    },

    getUser(): User | null {
      if (typeof window === 'undefined') return null;
      const raw = localStorage.getItem('famdoc_user');
      try {
        return raw ? JSON.parse(raw) : null;
      } catch {
        return null;
      }
    },

    async updateProfile(payload: { username?: string; password?: string; current_password?: string }): Promise<User> {
      return performRequest<User>('/api/auth/profile', {
        method: 'PUT',
        body: JSON.stringify(payload),
      });
    },

    async logout(): Promise<void> {
      try {
        await performRequest('/api/auth/logout', { method: 'POST' });
      } catch {
        // Ignore network errors on logout
      } finally {
        if (typeof window !== 'undefined') {
          localStorage.removeItem('famdoc_token');
          localStorage.removeItem('famdoc_session_id');
          localStorage.removeItem('famdoc_user');
        }
      }
    },

    async requestPasswordReset(email: string): Promise<{ message: string }> {
      return performRequest('/api/auth/forgot-password/request', {
        method: 'POST',
        body: JSON.stringify({ email }),
      });
    },

    async verifyResetOTP(email: string, otpCode: string): Promise<{ message: string }> {
      return performRequest('/api/auth/forgot-password/verify', {
        method: 'POST',
        body: JSON.stringify({ email, otp_code: otpCode }),
      });
    },

    async confirmPasswordReset(email: string, otpCode: string, newPassword: string): Promise<{ message: string }> {
      return performRequest('/api/auth/forgot-password/reset', {
        method: 'POST',
        body: JSON.stringify({ email, otp_code: otpCode, new_password: newPassword }),
      });
    },
  },

  family: {
    async setup(name: string, maxMembers = 10): Promise<FamilyDetails> {
      return performRequest<FamilyDetails>('/api/family/setup', {
        method: 'POST',
        body: JSON.stringify({ name, max_members: maxMembers }),
      });
    },

    async list(): Promise<FamilyListResponse> {
      return performRequest<FamilyListResponse>('/api/family/list');
    },

    async join(secretCode: string): Promise<FamilyJoinResponse> {
      const data = await performRequest<FamilyJoinResponse>('/api/family/join', {
        method: 'POST',
        body: JSON.stringify({ secret_code: secretCode }),
      });
      if (data?.user && typeof window !== 'undefined') {
        localStorage.setItem('famdoc_user', JSON.stringify(data.user));
      }
      return data;
    },

    async switchFamily(familyId: string): Promise<FamilySwitchResponse> {
      const data = await performRequest<FamilySwitchResponse>('/api/family/switch', {
        method: 'POST',
        body: JSON.stringify({ family_id: familyId }),
      });
      if (data?.user && typeof window !== 'undefined') {
        localStorage.setItem('famdoc_user', JSON.stringify(data.user));
      }
      return data;
    },

    async leave(familyId?: string): Promise<FamilyLeaveResponse> {
      const data = await performRequest<FamilyLeaveResponse>('/api/family/leave', {
        method: 'POST',
        body: JSON.stringify(familyId ? { family_id: familyId } : {}),
      });
      if (data?.user && typeof window !== 'undefined') {
        localStorage.setItem('famdoc_user', JSON.stringify(data.user));
      }
      return data;
    },

    async getMembers(): Promise<FamilyMember[]> {
      return performRequest<FamilyMember[]>('/api/family/members');
    },

    async removeMember(userId: number): Promise<{ message: string }> {
      return performRequest(`/api/family/members/${userId}`, {
        method: 'DELETE',
      });
    },

    async getDetails(): Promise<FamilyDetails> {
      return performRequest<FamilyDetails>('/api/family/details');
    },

    async updateDetails(name: string, maxMembers: number): Promise<FamilyDetails> {
      try {
        return await performRequest<FamilyDetails>('/api/family/details', {
          method: 'PUT',
          body: JSON.stringify({ name, max_members: maxMembers }),
        });
      } catch (err: unknown) {
        // Fallback to POST /details or regenerateCode if PUT is rejected by any network intermediary or outdated backend
        const apiErr = err as { status?: number; message?: string };
        if (apiErr?.status === 405 || (typeof apiErr?.message === 'string' && apiErr.message.includes('Method Not Allowed'))) {
          try {
            return await performRequest<FamilyDetails>('/api/family/details', {
              method: 'POST',
              body: JSON.stringify({ name, max_members: maxMembers }),
            });
          } catch {
            const res = await api.family.regenerateCode(name, maxMembers);
            return {
              id: 0,
              name,
              max_members: maxMembers,
              secret_code: res.secret_code,
              expires_at: res.expires_at,
              created_at: new Date().toISOString(),
            };
          }
        }
        throw err;
      }
    },

    async regenerateCode(name = 'Family Vault', maxMembers = 10): Promise<{ family_id?: string; secret_code: string; expires_at?: string }> {
      return performRequest<{ family_id?: string; secret_code: string; expires_at?: string }>('/api/family/regenerate-code', {
        method: 'POST',
        body: JSON.stringify({ name, max_members: maxMembers }),
      });
    },
  },

  storage: {
    async getConfig(): Promise<StorageConfig> {
      return performRequest<StorageConfig>('/api/storage/config');
    },

    async getAccounts(): Promise<StorageAccount[]> {
      return performRequest<StorageAccount[]>('/api/storage/accounts');
    },

    async getGoogleAuthUrl(clientId?: string, clientSecret?: string, action = 'connect'): Promise<{ url: string }> {
      return performRequest<{ url: string }>('/api/storage/oauth/url', {
        method: 'POST',
        body: JSON.stringify({ client_id: clientId, client_secret: clientSecret, action }),
      });
    },

    async updateAccount(accountId: number, payload: Partial<StorageAccount>): Promise<StorageAccount> {
      return performRequest<StorageAccount>(`/api/storage/accounts/${accountId}`, {
        method: 'PATCH',
        body: JSON.stringify(payload),
      });
    },

    async disconnectAccount(accountId: number): Promise<{ message: string }> {
      return performRequest(`/api/storage/accounts/${accountId}/disconnect`, {
        method: 'POST',
      });
    },

    async deleteAccount(accountId: number): Promise<{ message: string }> {
      return performRequest(`/api/storage/accounts/${accountId}`, {
        method: 'DELETE',
      });
    },

    async updateMode(storageProvider: string): Promise<StorageConfig> {
      return performRequest<StorageConfig>('/api/storage/config/mode', {
        method: 'POST',
        body: JSON.stringify({ storage_provider: storageProvider }),
      });
    },
  },

  folders: {
    async getFolders(): Promise<Folder[]> {
      return performRequest<Folder[]>('/api/folders');
    },

    async create(name: string, parentId: number | null = null): Promise<Folder> {
      return performRequest<Folder>('/api/folders', {
        method: 'POST',
        body: JSON.stringify({ name, parent_id: parentId }),
      });
    },

    async rename(folderId: number, name: string): Promise<Folder> {
      return performRequest<Folder>(`/api/folders/${folderId}`, {
        method: 'PUT',
        body: JSON.stringify({ name }),
      });
    },

    async move(folderId: number, parentId: number | null): Promise<Folder> {
      return performRequest<Folder>(`/api/folders/${folderId}/move`, {
        method: 'PATCH',
        body: JSON.stringify({ parent_id: parentId }),
      });
    },

    async delete(folderId: number): Promise<{ message: string }> {
      return performRequest(`/api/folders/${folderId}`, {
        method: 'DELETE',
      });
    },
  },

  files: {
    async getFiles(folderId: number | null = null): Promise<FileItem[]> {
      const q = folderId !== null ? `?folder_id=${folderId}` : '';
      const items = await performRequest<FileItem[]>(`/api/files${q}`);
      return (items || []).map((file) => {
        const safeName = api.helpers.ensureFilenameWithExtension(file.filename, file.file_type);
        return {
          ...file,
          filename: safeName,
          file_size: file.file_size ?? file.size_bytes ?? 0,
          size_bytes: file.size_bytes ?? file.file_size ?? 0,
          created_at: file.created_at ?? file.upload_date ?? new Date().toISOString(),
        };
      });
    },

    async rename(fileId: number, filename: string): Promise<FileItem> {
      return performRequest<FileItem>(`/api/files/${fileId}`, {
        method: 'PUT',
        body: JSON.stringify({ filename }),
      });
    },

    async move(fileId: number, folderId: number | null): Promise<FileItem> {
      return performRequest<FileItem>(`/api/files/${fileId}/move`, {
        method: 'PATCH',
        body: JSON.stringify({ folder_id: folderId }),
      });
    },

    async delete(fileId: number): Promise<{ message: string }> {
      return performRequest(`/api/files/${fileId}`, {
        method: 'DELETE',
      });
    },

    getDownloadUrl(fileId: number, token?: string): string {
      const authToken = token || (typeof window !== 'undefined' ? localStorage.getItem('famdoc_token') : null);
      const base = resolveApiBaseUrl();
      const params = new URLSearchParams();
      if (authToken) params.set('token', authToken);
      const qs = params.toString();
      return `${base}/api/files/${fileId}/download${qs ? `?${qs}` : ''}`;
    },

    getPreviewUrl(fileId: number, token?: string, thumbnail = false): string {
      const authToken = token || (typeof window !== 'undefined' ? localStorage.getItem('famdoc_token') : null);
      const base = resolveApiBaseUrl();
      const params = new URLSearchParams();
      if (authToken) params.set('token', authToken);
      if (thumbnail) params.set('thumbnail', 'true');
      const qs = params.toString();
      return `${base}/api/files/${fileId}/preview${qs ? `?${qs}` : ''}`;
    },
  },

  trash: {
    async get(): Promise<TrashItem[]> {
      const res = await performRequest<{
        files?: Array<{
          id: number;
          filename: string;
          file_type?: string;
          size_bytes?: number;
          uploader_id?: number;
          folder_id?: number | null;
          upload_date?: string;
          deleted_at: string;
        }>;
        folders?: Array<{
          id: number;
          name: string;
          parent_id?: number | null;
          created_at?: string;
          deleted_at: string;
        }>;
      }>('/api/recycle-bin');

      const items: TrashItem[] = [];
      if (res.folders && Array.isArray(res.folders)) {
        for (const fo of res.folders) {
          items.push({
            id: fo.id,
            item_type: 'folder',
            name: fo.name,
            original_folder_id: fo.parent_id,
            deleted_at: fo.deleted_at,
          });
        }
      }
      if (res.files && Array.isArray(res.files)) {
        for (const fi of res.files) {
          items.push({
            id: fi.id,
            item_type: 'file',
            name: fi.filename,
            filename: fi.filename,
            size: fi.size_bytes,
            size_bytes: fi.size_bytes,
            original_folder_id: fi.folder_id,
            deleted_at: fi.deleted_at,
          });
        }
      }
      return items;
    },

    async restore(itemType: 'file' | 'folder', itemId: number): Promise<{ message: string }> {
      return performRequest<{ message: string }>(`/api/recycle-bin/${itemType}/${itemId}/restore`, {
        method: 'POST',
      });
    },

    async purge(itemType: 'file' | 'folder', itemId: number): Promise<{ message: string }> {
      return performRequest<{ message: string }>(`/api/recycle-bin/${itemType}/${itemId}/purge`, {
        method: 'DELETE',
      });
    },
  },

  search: {
    async search(params: SearchParams = {}): Promise<FileItem[]> {
      const queryParams = new URLSearchParams();
      if (params.query) queryParams.set('query', params.query);
      if (params.category) queryParams.set('file_type', params.category);
      if (params.folder_id !== undefined && params.folder_id !== null) {
        queryParams.set('folder_id', String(params.folder_id));
      }
      return performRequest<FileItem[]>(`/api/search?${queryParams.toString()}`);
    },
  },

  dashboard: {
    async getStats(): Promise<DashboardStats> {
      return performRequest<DashboardStats>('/api/dashboard/stats');
    },
  },

  sharing: {
    async createLink(
      fileId: number,
      password: string | null = null,
      expiresAt: string | null = null,
      maxDownloads: number | null = null
    ): Promise<ShareLink> {
      return performRequest<ShareLink>(`/api/files/${fileId}/share`, {
        method: 'POST',
        body: JSON.stringify({
          password,
          expires_at: expiresAt,
          max_downloads: maxDownloads,
        }),
      });
    },

    async getLinks(fileId: number): Promise<ShareLink[]> {
      return performRequest<ShareLink[]>(`/api/files/${fileId}/share`);
    },

    async revokeLink(token: string): Promise<{ message: string }> {
      return performRequest(`/api/shared/links/${token}`, {
        method: 'DELETE',
      });
    },

    async getPublicInfo(token: string): Promise<PublicShareInfo> {
      const data = await performRequest<{
        token?: string;
        file_name?: string;
        filename?: string;
        file_size?: number;
        size_bytes?: number;
        file_type: string;
        has_password?: boolean;
        is_password_protected?: boolean;
        expires_at?: string | null;
        uploader_username?: string;
      }>(`/api/shared/${token}`);
      return {
        token: data.token || token,
        file_name: data.file_name || data.filename || 'document',
        file_size: data.file_size ?? data.size_bytes ?? 0,
        file_type: data.file_type,
        has_password: Boolean(data.has_password ?? data.is_password_protected),
        expires_at: data.expires_at ?? null,
        uploader_username: data.uploader_username,
      };
    },

    async downloadPublic(token: string, password: string | null = null): Promise<Blob> {
      const base = resolveApiBaseUrl();
      const url = `${base}/api/shared/${token}/download`;
      const response = await fetch(url, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(password ? { password } : undefined),
      });
      if (!response.ok) {
        let msg = 'Failed to download shared file';
        try {
          const err = await response.json();
          if (err.detail) msg = err.detail;
        } catch {
          // ignore
        }
        throw new ApiError(msg, response.status);
      }
      return response.blob();
    },
  },

  helpers: {
    formatBytes(bytes?: number | null, decimals = 1): string {
      if (!bytes || bytes <= 0 || isNaN(Number(bytes))) return '0 B';
      const numBytes = Number(bytes);
      const k = 1024;
      const dm = decimals < 0 ? 0 : decimals;
      const sizes = ['B', 'KB', 'MB', 'GB', 'TB'];
      const i = Math.floor(Math.log(numBytes) / Math.log(k));
      return `${parseFloat((numBytes / Math.pow(k, i)).toFixed(dm))} ${sizes[i]}`;
    },

    formatDate(dateStr?: string): string {
      if (!dateStr) return '—';
      try {
        const d = new Date(dateStr);
        return d.toLocaleDateString('en-US', {
          year: 'numeric',
          month: 'short',
          day: 'numeric',
        });
      } catch {
        return dateStr;
      }
    },

    getRelativeTime(dateStr?: string): string {
      if (!dateStr) return '—';
      try {
        const d = new Date(dateStr);
        const now = new Date();
        const diffSec = Math.floor((now.getTime() - d.getTime()) / 1000);
        if (diffSec < 60) return 'Just now';
        const diffMin = Math.floor(diffSec / 60);
        if (diffMin < 60) return `${diffMin}m ago`;
        const diffHours = Math.floor(diffMin / 60);
        if (diffHours < 24) return `${diffHours}h ago`;
        const diffDays = Math.floor(diffHours / 24);
        if (diffDays < 7) return `${diffDays}d ago`;
        return d.toLocaleDateString('en-US', { month: 'short', day: 'numeric' });
      } catch {
        return dateStr;
      }
    },

    ensureFilenameWithExtension(filename = '', fileType = ''): string {
      const cleanName = filename.trim();
      if (!cleanName) return 'document';
      const hasExt = cleanName.includes('.') && cleanName.lastIndexOf('.') > 0 && cleanName.length - cleanName.lastIndexOf('.') <= 6;
      if (hasExt) {
        return cleanName;
      }
      const mime = (fileType || '').toLowerCase();
      const mimeMap: Record<string, string> = {
        'image/jpeg': '.jpg',
        'image/jpg': '.jpg',
        'image/png': '.png',
        'image/webp': '.webp',
        'image/gif': '.gif',
        'image/svg+xml': '.svg',
        'image/bmp': '.bmp',
        'application/pdf': '.pdf',
        'application/zip': '.zip',
        'application/json': '.json',
        'text/plain': '.txt',
        'text/csv': '.csv',
        'video/mp4': '.mp4',
        'video/webm': '.webm',
        'video/quicktime': '.mov',
        'application/msword': '.doc',
        'application/vnd.openxmlformats-officedocument.wordprocessingml.document': '.docx',
        'application/vnd.ms-excel': '.xls',
        'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet': '.xlsx',
      };
      if (mimeMap[mime]) {
        return `${cleanName}${mimeMap[mime]}`;
      }
      if (mime.includes('image')) return `${cleanName}.jpg`;
      if (mime.includes('pdf')) return `${cleanName}.pdf`;
      if (mime.includes('video')) return `${cleanName}.mp4`;
      return cleanName;
    },

    getFileFormatLabel(filename = '', fileType = ''): string {
      const parts = filename.split('.');
      if (parts.length > 1) {
        const ext = parts.pop()?.toUpperCase() || '';
        if (ext.length >= 2 && ext.length <= 5) return ext;
      }
      const mime = (fileType || '').toLowerCase();
      if (mime.includes('jpeg') || mime.includes('jpg')) return 'JPG';
      if (mime.includes('png')) return 'PNG';
      if (mime.includes('webp')) return 'WEBP';
      if (mime.includes('gif')) return 'GIF';
      if (mime.includes('pdf')) return 'PDF';
      if (mime.includes('video')) return 'MP4';
      if (mime.includes('word')) return 'DOC';
      if (mime.includes('sheet') || mime.includes('excel')) return 'XLS';
      return 'FILE';
    },

    getFileIconClass(filename = '', fileType = ''): string {
      const ext = filename.split('.').pop()?.toLowerCase() || '';
      const mime = fileType.toLowerCase();

      if (mime.includes('video') || ['mp4', 'm4v', 'webm', 'mkv', 'mov', 'avi'].includes(ext)) {
        return 'file-video fas fa-file-video';
      }
      if (mime.includes('pdf') || ext === 'pdf') {
        return 'file-pdf fas fa-file-pdf';
      }
      if (mime.includes('image') || ['jpg', 'jpeg', 'png', 'gif', 'webp', 'svg'].includes(ext)) {
        return 'file-image fas fa-file-image';
      }
      if (mime.includes('word') || mime.includes('officedocument.word') || ['doc', 'docx'].includes(ext)) {
        return 'file-doc fas fa-file-word';
      }
      if (mime.includes('sheet') || mime.includes('excel') || mime.includes('spreadsheet') || ['xls', 'xlsx', 'csv'].includes(ext)) {
        return 'file-sheet fas fa-file-excel';
      }
      if (mime.includes('text') || ext === 'txt') {
        return 'file-text fas fa-file-alt';
      }
      return 'file-generic fas fa-file';
    },
  },
};
