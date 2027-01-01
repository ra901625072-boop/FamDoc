import { create } from 'zustand';
import type { User } from '../api/types';

interface AuthState {
  token: string | null;
  sessionId: string | null;
  user: User | null;
  isAuthenticated: boolean;
  setAuth: (token: string, user?: User | null, sessionId?: string | null) => void;
  setUser: (user: User) => void;
  logout: () => void;
}

export const useAuthStore = create<AuthState>((set) => {
  const initialToken = typeof window !== 'undefined' ? localStorage.getItem('famdoc_token') : null;
  const initialSessionId = typeof window !== 'undefined' ? localStorage.getItem('famdoc_session_id') : null;
  let initialUser: User | null = null;
  if (typeof window !== 'undefined') {
    try {
      const stored = localStorage.getItem('famdoc_user');
      if (stored) initialUser = JSON.parse(stored);
    } catch {
      // ignore
    }
  }

  return {
    token: initialToken,
    sessionId: initialSessionId,
    user: initialUser,
    isAuthenticated: Boolean(initialToken),

    setAuth: (token: string, user?: User | null, sessionId?: string | null) => {
      if (typeof window !== 'undefined') {
        localStorage.setItem('famdoc_token', token);
        if (sessionId) {
          localStorage.setItem('famdoc_session_id', sessionId);
        }
        if (user) {
          localStorage.setItem('famdoc_user', JSON.stringify(user));
        }
      }
      const nextSessionId =
        sessionId ?? (typeof window !== 'undefined' ? localStorage.getItem('famdoc_session_id') : null);
      set({ token, sessionId: nextSessionId, user: user || null, isAuthenticated: true });
    },

    setUser: (user: User) => {
      if (typeof window !== 'undefined') {
        localStorage.setItem('famdoc_user', JSON.stringify(user));
      }
      set({ user });
    },

    logout: () => {
      if (typeof window !== 'undefined') {
        localStorage.removeItem('famdoc_token');
        localStorage.removeItem('famdoc_session_id');
        localStorage.removeItem('famdoc_user');
      }
      set({ token: null, sessionId: null, user: null, isAuthenticated: false });
    },
  };
});
