import { create } from 'zustand';
import { playSound, type SoundEffect } from '../lib/sound';

export type ToastKind = 'success' | 'error' | 'warning' | 'info';

export interface ToastItem {
  id: string;
  title?: string;
  message: string;
  kind: ToastKind;
  durationMs: number;
}

interface ToastState {
  toasts: ToastItem[];
  show: (
    message: string,
    options?: {
      kind?: ToastKind;
      title?: string;
      durationMs?: number;
      sound?: SoundEffect | false;
    }
  ) => string;
  dismiss: (id: string) => void;
  clear: () => void;
}

const DEFAULT_SOUND_BY_KIND: Record<ToastKind, SoundEffect> = {
  success: 'success',
  error: 'error',
  warning: 'warning',
  info: 'tap',
};

const timers = new Map<string, ReturnType<typeof setTimeout>>();

export const useToastStore = create<ToastState>((set, get) => ({
  toasts: [],

  show: (message, options = {}) => {
    const kind = options.kind ?? 'info';
    const durationMs = options.durationMs ?? (kind === 'error' ? 5200 : 3400);
    const id = `toast_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`;

    if (options.sound !== false) {
      playSound(options.sound ?? DEFAULT_SOUND_BY_KIND[kind]);
    }

    set((state) => ({
      // Keep max 4 visible toasts so UI never crowds
      toasts: [...state.toasts.slice(-3), { id, title: options.title, message, kind, durationMs }],
    }));

    const timer = setTimeout(() => {
      get().dismiss(id);
    }, durationMs);
    timers.set(id, timer);

    return id;
  },

  dismiss: (id) => {
    const existing = timers.get(id);
    if (existing) {
      clearTimeout(existing);
      timers.delete(id);
    }
    set((state) => ({
      toasts: state.toasts.filter((t) => t.id !== id),
    }));
  },

  clear: () => {
    timers.forEach((timer) => clearTimeout(timer));
    timers.clear();
    set({ toasts: [] });
  },
}));

export const toast = {
  success: (message: string, opts?: { title?: string; durationMs?: number; sound?: SoundEffect | false }) =>
    useToastStore.getState().show(message, { ...opts, kind: 'success' }),
  error: (message: string, opts?: { title?: string; durationMs?: number; sound?: SoundEffect | false }) =>
    useToastStore.getState().show(message, { ...opts, kind: 'error' }),
  warning: (message: string, opts?: { title?: string; durationMs?: number; sound?: SoundEffect | false }) =>
    useToastStore.getState().show(message, { ...opts, kind: 'warning' }),
  info: (message: string, opts?: { title?: string; durationMs?: number; sound?: SoundEffect | false }) =>
    useToastStore.getState().show(message, { ...opts, kind: 'info' }),
};
