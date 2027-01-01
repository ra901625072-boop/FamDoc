import { useState, useRef } from 'react';
import { motion, AnimatePresence } from 'motion/react';
import {
  useStorageConfig,
  useStorageAccounts,
  useUpdateStorageMode,
  useDeleteStorageAccount,
  useFamilyMembers,
} from '../api/hooks';
import { api, resolveApiBaseUrl } from '../api/client';
import { confirmDialog } from '../stores/useConfirmStore';
import { toast } from '../stores/useToastStore';
import { playSound } from '../lib/sound';
import type { StorageAccount } from '../api/types';
import { modalBackdropVariants, modalDialogVariants, springs, durations, easings } from '../lib/motion';

export function StoragePage() {
  const { data: config, refetch: refetchConfig } = useStorageConfig();
  const { data: accounts = [], isLoading: accountsLoading, refetch: refetchAccounts } = useStorageAccounts();
  const { data: members = [] } = useFamilyMembers();
  const updateModeMut = useUpdateStorageMode();
  const deleteAccountMut = useDeleteStorageAccount();

  const [connecting, setConnecting] = useState(false);
  const [oauthDrawerOpen, setOauthDrawerOpen] = useState(false);
  const [clientId, setClientId] = useState('');
  const [clientSecret, setClientSecret] = useState('');
  const [showClientId, setShowClientId] = useState(false);
  const [showClientSecret, setShowClientSecret] = useState(false);
  const [copiedUri, setCopiedUri] = useState(false);
  const credFileInputRef = useRef<HTMLInputElement>(null);

  const [editingAccount, setEditingAccount] = useState<StorageAccount | null>(null);
  const [newLabelText, setNewLabelText] = useState('');
  const [assigningAccount, setAssigningAccount] = useState<StorageAccount | null>(null);
  const [selectedAssignUserId, setSelectedAssignUserId] = useState<number | null>(null);

  const activeAccounts = accounts.filter((a) => a.status === 'active');
  const fallbackRawCapacity = activeAccounts.reduce((sum, a) => sum + (a.raw_capacity_bytes ?? a.cached_quota_total ?? 0), 0);
  const fallbackAvailable = activeAccounts.reduce((sum, a) => {
    const raw = a.raw_capacity_bytes ?? a.cached_quota_total ?? 0;
    if (a.available_bytes !== undefined && a.available_bytes !== null) return sum + a.available_bytes;
    if (raw > 0) return sum + Math.max(0, raw - (a.cached_quota_used || 0));
    return sum;
  }, 0);
  const fallbackFamdocUsed = activeAccounts.reduce((sum, a) => sum + (a.famdoc_used_bytes || 0), 0);
  const fallbackOtherUsed = activeAccounts.reduce((sum, a) => sum + (a.other_used_bytes || 0), 0);

  const usedBytes = config?.total_used_bytes ?? fallbackFamdocUsed;
  const freeBytes = config?.available_bytes ?? config?.free_bytes ?? fallbackAvailable;
  const totalBytes = config?.total_capacity_bytes !== undefined && config.total_capacity_bytes > 0
    ? config.total_capacity_bytes
    : freeBytes + usedBytes;
  const rawCapacityBytes = config?.raw_capacity_bytes ?? (fallbackRawCapacity > 0 ? fallbackRawCapacity : totalBytes);
  const otherUsedBytes = config?.other_used_bytes ?? fallbackOtherUsed;
  const hasUnlimited = Boolean(config?.has_unlimited_account);
  const isPoolingActive = Boolean(config?.is_pooling_active ?? (config?.storage_provider !== 'local' && activeAccounts.length > 0));
  const usedRatio = !hasUnlimited && totalBytes > 0 ? Math.min(1, usedBytes / totalBytes) : 0;
  const usedPct = Math.round(usedRatio * 100);

  const apiBaseUrl = resolveApiBaseUrl();
  const redirectUri = `${apiBaseUrl || window.location.origin}/api/storage/oauth2callback`;

  const handleCopyRedirectUri = () => {
    navigator.clipboard.writeText(redirectUri);
    setCopiedUri(true);
    toast.success('Redirect URI copied to clipboard.', { sound: 'copy' });
    setTimeout(() => setCopiedUri(false), 2000);
  };

  const handleConnectGoogleDrive = async () => {
    playSound('tap');
    setConnecting(true);
    try {
      const res = await api.storage.getGoogleAuthUrl();
      if (res && res.url) {
        window.location.href = res.url;
      }
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to initialize Google OAuth flow.');
    } finally {
      setConnecting(false);
    }
  };

  const handleCredentialsFile = (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    if (!file) return;

    const reader = new FileReader();
    reader.onload = (event) => {
      try {
        const text = event.target?.result as string;
        const parsed = JSON.parse(text);
        const web = parsed.web || parsed.installed;
        if (web) {
          if (web.client_id) setClientId(web.client_id);
          if (web.client_secret) setClientSecret(web.client_secret);
          toast.success('Credentials parsed from JSON file.');
        } else {
          toast.error('Invalid credentials.json format. Expected "web" or "installed" key.');
        }
      } catch {
        toast.error('Failed to parse JSON file.');
      }
    };
    reader.readAsText(file);
  };

  const handleSaveCredentials = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      const res = await api.storage.getGoogleAuthUrl(clientId, clientSecret);
      if (res && res.url) {
        playSound('success');
        window.location.href = res.url;
      }
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to save credentials and connect.');
    }
  };

  const handleDeleteAccount = async (id: number, email: string) => {
    const ok = await confirmDialog({
      title: 'Disconnect Google Drive?',
      description: `Remove "${email}" from the pooled family vault. Existing files already stored elsewhere will remain intact.`,
      confirmLabel: 'Disconnect Drive',
      tone: 'danger',
    });
    if (!ok) return;
    try {
      await deleteAccountMut.mutateAsync(id);
      toast.info(`Disconnected "${email}".`, { sound: false });
      refetchAccounts();
      refetchConfig();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to disconnect account.');
    }
  };

  const handleSaveLabel = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!editingAccount) return;
    try {
      await api.storage.updateAccount(editingAccount.id, { label: newLabelText.trim() });
      setEditingAccount(null);
      toast.success('Drive label updated.');
      refetchAccounts();
      refetchConfig();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to update account label.');
    }
  };

  const handleSaveAssignment = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!assigningAccount) return;
    try {
      await api.storage.updateAccount(assigningAccount.id, { user_id: selectedAssignUserId });
      setAssigningAccount(null);
      toast.success('Member assignment saved.');
      refetchAccounts();
      refetchConfig();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to assign member to account.');
    }
  };

  const handleSwitchMode = (mode: 'google' | 'local') => {
    if ((mode === 'local') === (config?.storage_provider === 'local')) return;
    playSound(mode === 'google' ? 'toggleOn' : 'toggleOff');
    updateModeMut.mutate(mode, {
      onSuccess: () => toast.success(`Switched to ${mode === 'google' ? 'Google Drive Pooling' : 'Local Server Storage'}.`),
      onError: (err) => toast.error(err instanceof Error ? err.message : 'Failed to switch storage mode.'),
    });
  };

  const isGoogleMode = config?.storage_provider !== 'local';

  return (
    <div>
      {/* Header */}
      <div className="content-header storage-header-container">
        <div>
          <h1 className="page-title">Cloud Storage &amp; Quotas</h1>
          <p className="page-subtitle">Multi-account Google Drive pooling, family storage quotas, and live capacity.</p>
        </div>
        <div className="storage-header-actions" id="storage-header-actions-slot">
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={() => {
              playSound(oauthDrawerOpen ? 'toggleOff' : 'toggleOn');
              setOauthDrawerOpen(!oauthDrawerOpen);
            }}
          >
            <i className="fas fa-cog" style={{ color: 'var(--brand-accent)' }} aria-hidden="true" />
            <span>API Credentials</span>
          </button>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            onClick={handleConnectGoogleDrive}
            disabled={connecting}
          >
            <i className={connecting ? 'fas fa-spinner fa-spin' : 'fab fa-google'} aria-hidden="true" />
            <span>{connecting ? 'Connecting...' : 'Connect Google Drive'}</span>
          </button>
        </div>
      </div>

      {/* Collapsible OAuth Credentials Drawer */}
      <AnimatePresence>
        {oauthDrawerOpen && (
          <motion.div
            id="oauth-config-drawer"
            className="oauth-config-drawer"
            initial={{ opacity: 0, y: -8 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -8 }}
            transition={{ duration: durations.base, ease: easings.easeOut }}
          >
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '0.6rem' }}>
              <h3 style={{ fontFamily: 'var(--font-display)', fontSize: '1.1rem', margin: 0, display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
                <i className="fab fa-google" style={{ color: '#4285F4' }} aria-hidden="true" />
                <span>Google OAuth Setup &amp; Credentials</span>
              </h3>
              <button
                type="button"
                id="btn-close-oauth-drawer"
                className="modal-close"
                aria-label="Close credentials drawer"
                onClick={() => {
                  playSound('toggleOff');
                  setOauthDrawerOpen(false);
                }}
              >
                <i className="fas fa-times" aria-hidden="true" />
              </button>
            </div>

            <p style={{ fontSize: '0.84rem', color: 'var(--text-ink-muted)', marginBottom: '1.15rem' }}>
              Configure Google Cloud OAuth credentials once so all family members can link their Google Drive accounts with one click.
            </p>

            <div
              style={{
                marginBottom: '1.15rem',
                background: 'var(--surface-paper-tint)',
                border: '1px solid var(--border-paper)',
                borderRadius: 'var(--radius-md)',
                padding: '0.9rem 1rem',
              }}
            >
              <div style={{ fontSize: '0.8rem', fontWeight: 600, color: 'var(--text-ink)', marginBottom: '0.45rem', display: 'flex', justifyContent: 'space-between', flexWrap: 'wrap', gap: '0.4rem' }}>
                <span>
                  <i className="fas fa-link" style={{ color: 'var(--color-primary)', marginRight: '0.35rem' }} aria-hidden="true" />
                  Authorized Redirect URI
                </span>
                <span style={{ fontSize: '0.74rem', color: 'var(--text-ink-muted)', fontWeight: 500 }}>
                  Add this in Google Cloud Console
                </span>
              </div>

              <div className="uri-copy-container">
                <span id="txt-redirect-uri" style={{ flex: 1, userSelect: 'all', wordBreak: 'break-all' }}>
                  {redirectUri}
                </span>
                <button
                  type="button"
                  id="btn-copy-redirect-uri"
                  className="btn btn-secondary btn-sm"
                  onClick={handleCopyRedirectUri}
                  style={{ flexShrink: 0 }}
                >
                  <i className={`fas ${copiedUri ? 'fa-check' : 'fa-copy'}`} aria-hidden="true" />
                  <span>{copiedUri ? 'Copied' : 'Copy'}</span>
                </button>
              </div>
            </div>

            <div
              className="credentials-dropzone"
              id="credentials-dropzone"
              role="button"
              tabIndex={0}
              onClick={() => credFileInputRef.current?.click()}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault();
                  credFileInputRef.current?.click();
                }
              }}
            >
              <input
                type="file"
                id="file-credentials-input"
                ref={credFileInputRef}
                accept=".json"
                style={{ display: 'none' }}
                onChange={handleCredentialsFile}
              />
              <div style={{ fontSize: '1.75rem', color: 'var(--color-primary)', marginBottom: '0.4rem' }}>
                <i className="fas fa-file-import" aria-hidden="true" />
              </div>
              <div style={{ fontWeight: 600, fontSize: '0.88rem', color: 'var(--text-ink)' }}>
                Click to load <code>credentials.json</code>
              </div>
              <p style={{ fontSize: '0.78rem', color: 'var(--text-ink-muted)', margin: '0.2rem 0 0' }}>
                Auto-fills Client ID and Client Secret from your Google Cloud Console download.
              </p>
            </div>

            <form id="google-credentials-form" onSubmit={handleSaveCredentials}>
              <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))', gap: '1rem' }}>
                <div className="form-group" style={{ marginBottom: 0 }}>
                  <label className="form-label" htmlFor="google-client-id">Google Client ID</label>
                  <div className="password-input-wrapper">
                    <input
                      type={showClientId ? 'text' : 'password'}
                      id="google-client-id"
                      className="form-control"
                      placeholder="12345-abc.apps.googleusercontent.com"
                      value={clientId}
                      onChange={(e) => setClientId(e.target.value)}
                      required
                    />
                    <button
                      type="button"
                      className="password-toggle-btn"
                      aria-label="Toggle Client ID visibility"
                      onClick={() => {
                        playSound('tap');
                        setShowClientId(!showClientId);
                      }}
                    >
                      <i className={`fas ${showClientId ? 'fa-eye-slash' : 'fa-eye'}`} aria-hidden="true" />
                    </button>
                  </div>
                </div>

                <div className="form-group" style={{ marginBottom: 0 }}>
                  <label className="form-label" htmlFor="google-client-secret">Google Client Secret</label>
                  <div className="password-input-wrapper">
                    <input
                      type={showClientSecret ? 'text' : 'password'}
                      id="google-client-secret"
                      className="form-control"
                      placeholder="GOCSPX-xxxxxxxxxxxxxx"
                      value={clientSecret}
                      onChange={(e) => setClientSecret(e.target.value)}
                      required
                    />
                    <button
                      type="button"
                      className="password-toggle-btn"
                      aria-label="Toggle Client Secret visibility"
                      onClick={() => {
                        playSound('tap');
                        setShowClientSecret(!showClientSecret);
                      }}
                    >
                      <i className={`fas ${showClientSecret ? 'fa-eye-slash' : 'fa-eye'}`} aria-hidden="true" />
                    </button>
                  </div>
                </div>
              </div>

              <div style={{ display: 'flex', gap: '0.75rem', marginTop: '1.15rem', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap' }}>
                <a
                  href="https://console.cloud.google.com/apis/credentials"
                  target="_blank"
                  rel="noopener noreferrer"
                  style={{ fontSize: '0.8rem', fontWeight: 600, display: 'inline-flex', alignItems: 'center', gap: '0.35rem' }}
                >
                  <i className="fas fa-external-link-alt" aria-hidden="true" />
                  <span>Open Google Cloud Console</span>
                </a>
                <button type="submit" id="btn-save-credentials-action" className="btn btn-primary btn-sm">
                  <i className="fas fa-save" aria-hidden="true" />
                  <span>Save &amp; Connect Account</span>
                </button>
              </div>
            </form>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Hero Storage Pool Summary Card */}
      <div className="storage-hero-card">
        <div className="storage-hero-header">
          <div className="storage-hero-title-group">
            <span id="hero-status-pill" className="status-badge-active">
              <i className="fas fa-check-circle" aria-hidden="true" />
              Active Pool
            </span>
            <h2 className="storage-hero-title">Family Storage Capacity</h2>
          </div>
          <div className="storage-hero-metrics">
            <div className="hero-metric-item">
              <span className="hero-metric-label">Available</span>
              <span className="hero-metric-value" id="hero-free-space">
                {hasUnlimited ? 'Unlimited' : api.helpers.formatBytes(freeBytes)}
              </span>
            </div>
            <div className="hero-metric-item">
              <span className="hero-metric-label">FamDoc Used</span>
              <span className="hero-metric-value accent" id="hero-used-space">
                {api.helpers.formatBytes(usedBytes)}{hasUnlimited ? '' : ` (${usedPct}%)`}
              </span>
            </div>
            <div className="hero-metric-item">
              <span className="hero-metric-label">Total Pool</span>
              <span className="hero-metric-value" id="hero-total-cap">
                {hasUnlimited ? 'Unlimited' : api.helpers.formatBytes(totalBytes)}
              </span>
            </div>
          </div>
        </div>

        <p style={{ fontSize: '0.82rem', color: 'var(--text-ink-muted)', marginBottom: '0.9rem', lineHeight: 1.5, fontVariantNumeric: 'tabular-nums' }}>
          {hasUnlimited ? (
            <>At least one connected Google Workspace account reports unlimited capacity.</>
          ) : isPoolingActive ? (
            <>
              <strong style={{ color: 'var(--text-ink)' }}>
                {api.helpers.formatBytes(freeBytes)} available out of {api.helpers.formatBytes(totalBytes)}
              </strong>{' '}
              ({api.helpers.formatBytes(freeBytes)} free on Drive + {api.helpers.formatBytes(usedBytes)} FamDoc).
              {otherUsedBytes > 0 && (
                <>
                  {' '}
                  {api.helpers.formatBytes(otherUsedBytes)} used outside FamDoc across{' '}
                  {api.helpers.formatBytes(rawCapacityBytes)} raw Drive capacity.
                </>
              )}
            </>
          ) : (
            <>
              <strong style={{ color: 'var(--text-ink)' }}>
                {api.helpers.formatBytes(freeBytes)} available out of {api.helpers.formatBytes(totalBytes)}
              </strong>{' '}
              in local server failover storage.
            </>
          )}
        </p>

        <div className="hero-progress-wrapper">
          <div className="hero-progress-bar-container" id="hero-progress-bar" role="progressbar" aria-valuenow={usedPct} aria-valuemin={0} aria-valuemax={100}>
            <motion.div
              className="storage-progress-segment"
              initial={{ scaleX: 0 }}
              animate={{ scaleX: usedRatio }}
              transition={{ duration: durations.slow, ease: easings.easeOut }}
              style={{
                width: '100%',
                background: 'linear-gradient(90deg, var(--color-primary) 0%, var(--info-sky) 100%)',
              }}
            />
          </div>

          <div className="hero-legend-row" id="hero-legend-row">
            <span className="hero-legend-item"><span className="hero-legend-dot" style={{ backgroundColor: 'var(--cat-video)' }} />Videos</span>
            <span className="hero-legend-item"><span className="hero-legend-dot" style={{ backgroundColor: 'var(--cat-images)' }} />Images</span>
            <span className="hero-legend-item"><span className="hero-legend-dot" style={{ backgroundColor: 'var(--cat-pdfs)' }} />PDFs</span>
            <span className="hero-legend-item"><span className="hero-legend-dot" style={{ backgroundColor: 'var(--cat-docs)' }} />Docs</span>
            <span className="hero-legend-item"><span className="hero-legend-dot" style={{ backgroundColor: 'var(--cat-sheets)' }} />Sheets</span>
          </div>
        </div>

        {/* Mode Segmented Control with Gliding Pill */}
        <div className="storage-hero-footer">
          <div style={{ display: 'flex', alignItems: 'center', gap: '0.75rem', flexWrap: 'wrap' }}>
            <span style={{ fontSize: '0.8rem', fontWeight: 600, color: 'var(--text-ink-muted)' }}>
              Active Mode
            </span>
            <div className="mode-segmented-control" role="group" aria-label="Storage provider mode">
              <button
                type="button"
                className={`mode-segment-btn ${isGoogleMode ? 'active' : ''}`}
                aria-pressed={isGoogleMode}
                onClick={() => handleSwitchMode('google')}
              >
                {isGoogleMode && (
                  <motion.span layoutId="storage-mode-pill" className="mode-segment-active-bg" transition={springs.snappy} />
                )}
                <span className="mode-segment-label">
                  <i className="fab fa-google" style={{ color: '#4285F4' }} aria-hidden="true" />
                  Google Drive Pooling
                </span>
              </button>
              <button
                type="button"
                className={`mode-segment-btn ${!isGoogleMode ? 'active' : ''}`}
                aria-pressed={!isGoogleMode}
                onClick={() => handleSwitchMode('local')}
              >
                {!isGoogleMode && (
                  <motion.span layoutId="storage-mode-pill" className="mode-segment-active-bg" transition={springs.snappy} />
                )}
                <span className="mode-segment-label">
                  <i className="fas fa-server" aria-hidden="true" />
                  Local Storage
                </span>
              </button>
            </div>
          </div>
          <div id="hero-mode-note" style={{ fontSize: '0.78rem', color: 'var(--text-ink-muted)' }}>
            {isGoogleMode
              ? 'Uploads balance across connected family Google Drive accounts.'
              : 'Uploads store directly inside the encrypted local failover volume.'}
          </div>
        </div>
      </div>

      {/* Two-Column Grid */}
      <div className="storage-dashboard-grid">
        {/* Connected Google Drives */}
        <section className="famdoc-card">
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '1.15rem', gap: '0.75rem' }}>
            <div>
              <h3 className="famdoc-card-title" style={{ display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
                <i className="fab fa-google" style={{ color: '#4285F4' }} aria-hidden="true" />
                <span>Connected Google Drives</span>
              </h3>
              <span id="drives-count-badge" style={{ fontSize: '0.76rem', color: 'var(--text-ink-muted)', fontWeight: 500 }}>
                {accounts.length} active drive{accounts.length !== 1 ? 's' : ''}
              </span>
            </div>
            <button type="button" className="btn btn-primary btn-sm" onClick={handleConnectGoogleDrive}>
              <i className="fas fa-plus" aria-hidden="true" />
              <span>Add Drive</span>
            </button>
          </div>

          <div className="account-cards-list">
            {accountsLoading ? (
              <div className="empty-state" style={{ padding: '2rem' }}>
                <i className="fas fa-spinner fa-spin" style={{ color: 'var(--color-primary)', fontSize: '1.3rem' }} aria-hidden="true" />
                <p className="empty-state-text">Loading connected accounts...</p>
              </div>
            ) : accounts.length === 0 ? (
              <div className="empty-state" style={{ padding: '2rem', background: 'var(--surface-paper-tint)', borderRadius: 'var(--radius-md)', border: '1px dashed var(--border-paper-dark)' }}>
                <p className="empty-state-text" style={{ marginBottom: '0.5rem' }}>No external Google Drive accounts connected yet.</p>
                <button type="button" onClick={handleConnectGoogleDrive} className="btn btn-secondary btn-sm">
                  <i className="fab fa-google" style={{ color: '#4285F4' }} aria-hidden="true" />
                  <span>Connect your first Google account</span>
                </button>
              </div>
            ) : (
              accounts.map((acc) => {
                const rawLimit = acc.raw_capacity_bytes ?? acc.cached_quota_total ?? 0;
                const isUnlimitedAcc = Boolean(acc.is_unlimited);
                const famdocUsed = acc.famdoc_used_bytes || 0;
                const driveUsed = acc.drive_used_bytes ?? acc.cached_quota_used ?? 0;
                const otherUsed = acc.other_used_bytes ?? Math.max(0, driveUsed - famdocUsed);
                const avail =
                  acc.available_bytes !== undefined && acc.available_bytes !== null
                    ? acc.available_bytes
                    : rawLimit > 0
                    ? Math.max(0, rawLimit - driveUsed)
                    : 0;
                const effCap =
                  acc.effective_capacity_bytes !== undefined && acc.effective_capacity_bytes !== null
                    ? acc.effective_capacity_bytes
                    : avail + famdocUsed;
                const ratio = !isUnlimitedAcc && effCap > 0 ? Math.min(1, famdocUsed / effCap) : 0;
                const pct = Math.round(ratio * 100);
                const displayName = acc.label || acc.email || 'Google Account';

                return (
                  <div key={acc.id} className="account-card">
                    <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: '0.65rem' }}>
                      <div style={{ display: 'flex', alignItems: 'center', gap: '0.65rem', minWidth: 0 }}>
                        <div className="account-google-badge">
                          <i className="fab fa-google" style={{ color: '#4285F4', fontSize: '0.95rem' }} aria-hidden="true" />
                        </div>
                        <div style={{ minWidth: 0 }}>
                          <div style={{ display: 'flex', alignItems: 'center', gap: '0.45rem', flexWrap: 'wrap' }}>
                            <span style={{ fontWeight: 700, fontSize: '0.9rem', color: 'var(--text-ink)' }}>{displayName}</span>
                            <span className={acc.status === 'active' ? 'status-badge-active' : 'status-badge-warning'}>
                              {acc.status === 'active' ? 'Active' : acc.status}
                            </span>
                          </div>
                          <div style={{ fontSize: '0.74rem', color: 'var(--text-ink-muted)', overflow: 'hidden', textOverflow: 'ellipsis' }}>
                            {acc.email} &bull; {acc.member_username ? `Assigned to ${acc.member_username}` : 'Shared Pool'}
                          </div>
                        </div>
                      </div>

                      <div style={{ display: 'flex', alignItems: 'center', gap: '0.3rem', flexShrink: 0 }}>
                        <button
                          type="button"
                          className="icon-control-btn"
                          style={{ width: '30px', height: '30px' }}
                          onClick={() => {
                            playSound('modalOpen');
                            setEditingAccount(acc);
                            setNewLabelText(acc.label || '');
                          }}
                          aria-label={`Edit label for ${displayName}`}
                          title="Edit label"
                        >
                          <i className="fas fa-edit" style={{ fontSize: '0.76rem' }} aria-hidden="true" />
                        </button>
                        <button
                          type="button"
                          className="icon-control-btn"
                          style={{ width: '30px', height: '30px' }}
                          onClick={() => {
                            playSound('modalOpen');
                            setAssigningAccount(acc);
                            setSelectedAssignUserId(acc.user_id || null);
                          }}
                          aria-label={`Assign ${displayName} to family member`}
                          title="Assign to family member"
                        >
                          <i className="fas fa-user-tag" style={{ fontSize: '0.76rem' }} aria-hidden="true" />
                        </button>
                        <button
                          type="button"
                          className="icon-control-btn"
                          style={{ width: '30px', height: '30px', color: 'var(--warning-red)' }}
                          onClick={() => handleDeleteAccount(acc.id, acc.email || displayName)}
                          aria-label={`Disconnect ${displayName}`}
                          title="Disconnect account"
                        >
                          <i className="fas fa-trash-alt" style={{ fontSize: '0.76rem' }} aria-hidden="true" />
                        </button>
                      </div>
                    </div>

                    <div style={{ background: 'var(--surface-card)', border: '1px solid var(--border-subtle)', height: '6px', borderRadius: '999px', overflow: 'hidden' }}>
                      <motion.div
                        initial={{ scaleX: 0 }}
                        animate={{ scaleX: ratio }}
                        transition={{ duration: durations.slow, ease: easings.easeOut }}
                        style={{
                          width: '100%',
                          height: '100%',
                          transformOrigin: 'left center',
                          background: 'var(--accent-gradient)',
                        }}
                      />
                    </div>

                    <div style={{ display: 'flex', justifyContent: 'space-between', flexWrap: 'wrap', gap: '0.35rem', fontSize: '0.75rem', color: 'var(--text-ink-muted)', fontVariantNumeric: 'tabular-nums' }}>
                      {isUnlimitedAcc ? (
                        <span>Unlimited Workspace Drive &bull; FamDoc: <strong>{api.helpers.formatBytes(famdocUsed)}</strong></span>
                      ) : (
                        <>
                          <span>
                            <strong>{api.helpers.formatBytes(avail)}</strong> available of{' '}
                            <strong>{api.helpers.formatBytes(effCap)}</strong>{' '}
                            (FamDoc: {api.helpers.formatBytes(famdocUsed)}, {pct}%)
                          </span>
                          {otherUsed > 0 && rawLimit > 0 && (
                            <span>
                              {api.helpers.formatBytes(otherUsed)} other apps ({api.helpers.formatBytes(rawLimit)} total)
                            </span>
                          )}
                        </>
                      )}
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </section>

        {/* Family Contributors Roster */}
        <section className="famdoc-card">
          <div style={{ marginBottom: '0.75rem' }}>
            <h3 className="famdoc-card-title" style={{ display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
              <i className="fas fa-users" style={{ color: 'var(--color-primary)' }} aria-hidden="true" />
              <span>Family Cloud Contributors</span>
            </h3>
            <span id="contributors-count-badge" style={{ fontSize: '0.76rem', color: 'var(--text-ink-muted)', fontWeight: 500 }}>
              {members.length} household member{members.length !== 1 ? 's' : ''}
            </span>
          </div>

          <p style={{ fontSize: '0.82rem', color: 'var(--text-ink-muted)', marginBottom: '1rem' }}>
            Every family member who links their Google Drive expands the shared family pool with zero subscription fees.
          </p>

          <div className="contributors-roster-list">
            {members.map((m) => {
              const linkedAccount = accounts.find(
                (a) => a.user_id === m.user_id || (a.email && a.email.toLowerCase() === m.email.toLowerCase())
              );
              const isConnected = Boolean(linkedAccount || m.storage_connected);
              const isUnlimitedMember = Boolean(linkedAccount?.is_unlimited || m.storage_is_unlimited);
              const memberAvailable = linkedAccount?.available_bytes ?? m.storage_available_bytes ?? 0;
              const memberPool = linkedAccount?.effective_capacity_bytes ?? m.storage_contributed_bytes ?? 0;
              const badgeText = isUnlimitedMember
                ? 'Unlimited'
                : memberPool > 0
                ? `${api.helpers.formatBytes(memberAvailable)} free / ${api.helpers.formatBytes(memberPool)}`
                : 'Active Drive';

              return (
                <div key={m.id} className="contributor-list-item">
                  <div style={{ display: 'flex', alignItems: 'center', gap: '0.65rem', minWidth: 0 }}>
                    <div
                      style={{
                        width: '32px',
                        height: '32px',
                        borderRadius: '50%',
                        backgroundColor: 'var(--color-primary-container)',
                        color: 'var(--color-primary)',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        fontWeight: 700,
                        fontSize: '0.75rem',
                        flexShrink: 0,
                      }}
                    >
                      {m.username.substring(0, 2).toUpperCase()}
                    </div>
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontWeight: 600, fontSize: '0.86rem', color: 'var(--text-ink)' }}>{m.username}</div>
                      <div style={{ fontSize: '0.73rem', color: 'var(--text-ink-muted)', overflow: 'hidden', textOverflow: 'ellipsis' }}>
                        {linkedAccount ? `Linked: ${linkedAccount.label || linkedAccount.email}` : m.email}
                      </div>
                    </div>
                  </div>

                  {isConnected ? (
                    <span className="cloud-member-badge active">
                      <i className="fab fa-google" style={{ color: '#4285F4' }} aria-hidden="true" />
                      {badgeText}
                    </span>
                  ) : (
                    <span className="cloud-member-badge none">
                      <i className="fas fa-layer-group" aria-hidden="true" />
                      Shared Pool
                    </span>
                  )}
                </div>
              );
            })}
          </div>
        </section>
      </div>

      {/* Edit Label Modal */}
      <AnimatePresence>
        {editingAccount && (
          <motion.div
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setEditingAccount(null);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{ maxWidth: '420px' }}
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 className="modal-title">Edit Drive Label</h3>
                <button type="button" className="modal-close" aria-label="Close modal" onClick={() => { playSound('modalClose'); setEditingAccount(null); }}>
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <form onSubmit={handleSaveLabel}>
                <div className="modal-body">
                  <p style={{ fontSize: '0.84rem', color: 'var(--text-ink-muted)', marginBottom: '1rem' }}>
                    Choose a friendly label for <strong style={{ color: 'var(--text-ink)' }}>{editingAccount.email}</strong>.
                  </p>
                  <div className="form-group" style={{ marginBottom: 0 }}>
                    <label className="form-label" htmlFor="edit-drive-label">Drive Label</label>
                    <input
                      type="text"
                      id="edit-drive-label"
                      className="form-control"
                      value={newLabelText}
                      onChange={(e) => setNewLabelText(e.target.value)}
                      placeholder="e.g. Papa's Drive"
                      required
                      maxLength={50}
                      autoFocus
                    />
                  </div>
                </div>
                <div className="modal-footer">
                  <button type="button" className="btn btn-secondary" onClick={() => { playSound('modalClose'); setEditingAccount(null); }}>Cancel</button>
                  <button type="submit" className="btn btn-primary">Save Label</button>
                </div>
              </form>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Assign Member Modal */}
      <AnimatePresence>
        {assigningAccount && (
          <motion.div
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setAssigningAccount(null);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{ maxWidth: '440px' }}
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 className="modal-title">Assign to Family Member</h3>
                <button type="button" className="modal-close" aria-label="Close modal" onClick={() => { playSound('modalClose'); setAssigningAccount(null); }}>
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <form onSubmit={handleSaveAssignment}>
                <div className="modal-body">
                  <p style={{ fontSize: '0.84rem', color: 'var(--text-ink-muted)', marginBottom: '1rem' }}>
                    Select who contributed <strong style={{ color: 'var(--text-ink)' }}>{assigningAccount.email}</strong>:
                  </p>
                  <div className="form-group" style={{ marginBottom: 0 }}>
                    <label className="form-label" htmlFor="assign-member-select">Household Member</label>
                    <select
                      id="assign-member-select"
                      className="form-control"
                      value={selectedAssignUserId || ''}
                      onChange={(e) => setSelectedAssignUserId(e.target.value ? Number(e.target.value) : null)}
                    >
                      <option value="">Shared Family Pool (Unassigned)</option>
                      {members.map((m) => (
                        <option key={m.user_id} value={m.user_id}>
                          {m.username} ({m.email})
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
                <div className="modal-footer">
                  <button type="button" className="btn btn-secondary" onClick={() => { playSound('modalClose'); setAssigningAccount(null); }}>Cancel</button>
                  <button type="submit" className="btn btn-primary">Save Assignment</button>
                </div>
              </form>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
