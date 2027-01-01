import { create } from 'zustand';
import { playSound } from '../lib/sound';

const STORAGE_ENABLED_KEY = 'famdoc_sound_enabled';
const STORAGE_VOLUME_KEY = 'famdoc_sound_volume';

interface SoundState {
  enabled: boolean;
  volume: number; // 0.0 to 1.0
  setEnabled: (enabled: boolean) => void;
  toggleEnabled: () => void;
  setVolume: (volume: number) => void;
}

function getInitialEnabled(): boolean {
  if (typeof window === 'undefined') return true;
  try {
    const raw = localStorage.getItem(STORAGE_ENABLED_KEY);
    if (raw === null) return true;
    return raw === 'true';
  } catch {
    return true;
  }
}

function getInitialVolume(): number {
  if (typeof window === 'undefined') return 0.55;
  try {
    const raw = parseFloat(localStorage.getItem(STORAGE_VOLUME_KEY) ?? '');
    if (Number.isFinite(raw)) return Math.min(1, Math.max(0, raw));
  } catch {
    // Fallback
  }
  return 0.55;
}

export const useSoundStore = create<SoundState>((set, get) => ({
  enabled: getInitialEnabled(),
  volume: getInitialVolume(),

  setEnabled: (enabled: boolean) => {
    try {
      localStorage.setItem(STORAGE_ENABLED_KEY, String(enabled));
    } catch {
      // Ignore storage errors
    }
    set({ enabled });
    if (enabled) {
      playSound('toggleOn', { force: true, volume: get().volume });
    }
  },

  toggleEnabled: () => {
    const next = !get().enabled;
    try {
      localStorage.setItem(STORAGE_ENABLED_KEY, String(next));
    } catch {
      // Ignore storage errors
    }
    set({ enabled: next });
    if (next) {
      playSound('toggleOn', { force: true, volume: get().volume });
    }
  },

  setVolume: (volume: number) => {
    const clamped = Math.min(1, Math.max(0, volume));
    try {
      localStorage.setItem(STORAGE_VOLUME_KEY, String(clamped));
    } catch {
      // Ignore storage errors
    }
    set({ volume: clamped });
  },
}));
