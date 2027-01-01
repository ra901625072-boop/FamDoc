import { create } from 'zustand';
import { playSound } from '../lib/sound';

export interface ConfirmOptions {
  title: string;
  description: string;
  confirmLabel?: string;
  cancelLabel?: string;
  tone?: 'danger' | 'primary' | 'warning';
}

interface ConfirmState {
  isOpen: boolean;
  options: ConfirmOptions | null;
  resolve: ((value: boolean) => void) | null;
  confirm: (options: ConfirmOptions) => Promise<boolean>;
  close: (result: boolean) => void;
}

export const useConfirmStore = create<ConfirmState>((set, get) => ({
  isOpen: false,
  options: null,
  resolve: null,

  confirm: (options) => {
    const prevResolve = get().resolve;
    if (prevResolve) prevResolve(false);

    playSound('modalOpen');

    return new Promise<boolean>((resolve) => {
      set({
        isOpen: true,
        options: {
          confirmLabel: options.tone === 'danger' ? 'Delete' : 'Confirm',
          cancelLabel: 'Cancel',
          tone: 'primary',
          ...options,
        },
        resolve,
      });
    });
  },

  close: (result) => {
    const { resolve, options } = get();
    if (result) {
      playSound(options?.tone === 'danger' ? 'delete' : 'tap');
    } else {
      playSound('modalClose');
    }
    set({ isOpen: false, options: null, resolve: null });
    resolve?.(result);
  },
}));

export function confirmDialog(options: ConfirmOptions): Promise<boolean> {
  return useConfirmStore.getState().confirm(options);
}
