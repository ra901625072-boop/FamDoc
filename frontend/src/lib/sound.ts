/**
 * FamDoc Procedural Acoustic Feedback Engine (Web Audio API)
 *
 * Zero external assets · Zero network overhead · Studio-calibrated calm palette
 * Inspired by macOS / iOS / Linear micro-acoustics: soft filtered sine/triangle
 * envelopes with subtle pitch variation to avoid listener fatigue.
 */

export type SoundEffect =
  | 'tap'
  | 'nav'
  | 'toggleOn'
  | 'toggleOff'
  | 'copy'
  | 'preview'
  | 'modalOpen'
  | 'modalClose'
  | 'uploadStart'
  | 'success'
  | 'delete'
  | 'warning'
  | 'error';

const STORAGE_ENABLED_KEY = 'famdoc_sound_enabled';
const STORAGE_VOLUME_KEY = 'famdoc_sound_volume';

let audioCtx: AudioContext | null = null;
let lastPlayAt: Record<string, number> = {};

function getAudioContext(): AudioContext | null {
  if (typeof window === 'undefined') return null;
  const Ctx =
    window.AudioContext ||
    (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!Ctx) return null;

  if (!audioCtx) {
    try {
      audioCtx = new Ctx();
    } catch {
      return null;
    }
  }
  if (audioCtx.state === 'suspended') {
    audioCtx.resume().catch(() => {
      // Ignore autoplay policy rejection prior to user gesture
    });
  }
  return audioCtx;
}

function readPersistedEnabled(): boolean {
  if (typeof window === 'undefined') return true;
  try {
    const val = localStorage.getItem(STORAGE_ENABLED_KEY);
    if (val === null) return true;
    return val === 'true';
  } catch {
    return true;
  }
}

function readPersistedVolume(): number {
  if (typeof window === 'undefined') return 0.55;
  try {
    const raw = parseFloat(localStorage.getItem(STORAGE_VOLUME_KEY) ?? '');
    if (Number.isFinite(raw)) return Math.min(1, Math.max(0, raw));
  } catch {
    // Fallback to default
  }
  return 0.55;
}

function playTone(
  ctx: AudioContext,
  opts: {
    freq: number;
    endFreq?: number;
    type?: OscillatorType;
    gain: number;
    attack?: number;
    duration: number;
    delay?: number;
    filterFreq?: number;
  }
) {
  const now = ctx.currentTime + (opts.delay ?? 0);
  const osc = ctx.createOscillator();
  const gainNode = ctx.createGain();
  const filter = ctx.createBiquadFilter();

  osc.type = opts.type ?? 'sine';
  osc.frequency.setValueAtTime(opts.freq, now);
  if (opts.endFreq && opts.endFreq !== opts.freq) {
    osc.frequency.exponentialRampToValueAtTime(Math.max(20, opts.endFreq), now + opts.duration);
  }

  filter.type = 'lowpass';
  filter.frequency.setValueAtTime(opts.filterFreq ?? 2400, now);
  filter.Q.setValueAtTime(0.7, now);

  const attack = Math.min(opts.attack ?? 0.006, opts.duration * 0.35);
  const peak = Math.max(0.0001, opts.gain);

  gainNode.gain.setValueAtTime(0.0001, now);
  gainNode.gain.linearRampToValueAtTime(peak, now + attack);
  gainNode.gain.exponentialRampToValueAtTime(0.0001, now + opts.duration);

  osc.connect(filter);
  filter.connect(gainNode);
  gainNode.connect(ctx.destination);

  osc.start(now);
  osc.stop(now + opts.duration + 0.015);
}

/**
 * Play a gentle, tactile UI sound effect.
 * Automatically honors persisted mute/volume preferences and debounces rapid bursts.
 */
export function playSound(effect: SoundEffect, options?: { force?: boolean; volume?: number }) {
  if (typeof window === 'undefined') return;
  if (!options?.force && !readPersistedEnabled()) return;

  const userVol = options?.volume ?? readPersistedVolume();
  if (userVol <= 0.001) return;

  // Debounce identical sounds inside 35ms to avoid stacking glitches
  const nowMs = performance.now();
  const prev = lastPlayAt[effect] ?? 0;
  if (!options?.force && nowMs - prev < 35) return;
  lastPlayAt[effect] = nowMs;

  const ctx = getAudioContext();
  if (!ctx) return;

  // Master acoustic ceiling stays subtle and refined (<= 0.16 linear peak)
  const v = Math.min(1, Math.max(0, userVol)) * 0.16;
  // Subtle +/- 1.5% organic pitch variation so repeated clicks never sound robotic
  const jitter = 0.985 + Math.random() * 0.03;

  try {
    switch (effect) {
      case 'tap':
        playTone(ctx, {
          freq: 780 * jitter,
          endFreq: 390 * jitter,
          type: 'sine',
          gain: v * 0.55,
          attack: 0.003,
          duration: 0.036,
          filterFreq: 1800,
        });
        break;

      case 'nav':
        playTone(ctx, {
          freq: 520 * jitter,
          endFreq: 690 * jitter,
          type: 'sine',
          gain: v * 0.42,
          attack: 0.005,
          duration: 0.055,
          filterFreq: 2000,
        });
        break;

      case 'toggleOn':
        playTone(ctx, {
          freq: 460 * jitter,
          endFreq: 660 * jitter,
          type: 'sine',
          gain: v * 0.52,
          attack: 0.005,
          duration: 0.068,
          filterFreq: 2200,
        });
        break;

      case 'toggleOff':
        playTone(ctx, {
          freq: 620 * jitter,
          endFreq: 420 * jitter,
          type: 'sine',
          gain: v * 0.46,
          attack: 0.005,
          duration: 0.062,
          filterFreq: 1800,
        });
        break;

      case 'copy':
        playTone(ctx, {
          freq: 988,
          type: 'sine',
          gain: v * 0.48,
          attack: 0.004,
          duration: 0.055,
          filterFreq: 3200,
        });
        playTone(ctx, {
          freq: 1318.5,
          type: 'sine',
          gain: v * 0.42,
          attack: 0.004,
          duration: 0.09,
          delay: 0.048,
          filterFreq: 3600,
        });
        break;

      case 'preview':
        playTone(ctx, {
          freq: 494 * jitter,
          endFreq: 740 * jitter,
          type: 'triangle',
          gain: v * 0.36,
          attack: 0.006,
          duration: 0.082,
          filterFreq: 1900,
        });
        break;

      case 'modalOpen':
        playTone(ctx, {
          freq: 392,
          endFreq: 523.25,
          type: 'sine',
          gain: v * 0.38,
          attack: 0.01,
          duration: 0.095,
          filterFreq: 1800,
        });
        break;

      case 'modalClose':
        playTone(ctx, {
          freq: 494,
          endFreq: 350,
          type: 'sine',
          gain: v * 0.32,
          attack: 0.006,
          duration: 0.085,
          filterFreq: 1500,
        });
        break;

      case 'uploadStart':
        playTone(ctx, {
          freq: 330,
          endFreq: 587.33,
          type: 'sine',
          gain: v * 0.45,
          attack: 0.01,
          duration: 0.12,
          filterFreq: 2100,
        });
        break;

      case 'success':
        // Warm, calm C5–E5–G5 major triad harmonic bloom
        playTone(ctx, { freq: 523.25, type: 'sine', gain: v * 0.55, attack: 0.008, duration: 0.21, delay: 0, filterFreq: 2800 });
        playTone(ctx, { freq: 659.25, type: 'sine', gain: v * 0.48, attack: 0.008, duration: 0.22, delay: 0.055, filterFreq: 3000 });
        playTone(ctx, { freq: 783.99, type: 'sine', gain: v * 0.34, attack: 0.012, duration: 0.28, delay: 0.11, filterFreq: 3200 });
        break;

      case 'delete':
        playTone(ctx, {
          freq: 290,
          endFreq: 165,
          type: 'triangle',
          gain: v * 0.55,
          attack: 0.005,
          duration: 0.125,
          filterFreq: 900,
        });
        break;

      case 'warning':
        playTone(ctx, { freq: 392, type: 'triangle', gain: v * 0.45, attack: 0.006, duration: 0.11, delay: 0, filterFreq: 1300 });
        playTone(ctx, { freq: 349.23, type: 'triangle', gain: v * 0.36, attack: 0.006, duration: 0.14, delay: 0.09, filterFreq: 1100 });
        break;

      case 'error':
        playTone(ctx, { freq: 277.18, type: 'triangle', gain: v * 0.5, attack: 0.005, duration: 0.11, delay: 0, filterFreq: 950 });
        playTone(ctx, { freq: 220, type: 'triangle', gain: v * 0.52, attack: 0.005, duration: 0.17, delay: 0.095, filterFreq: 800 });
        break;
    }
  } catch {
    // Gracefully silence any Web Audio scheduling issue
  }
}

/**
 * Unlock AudioContext proactively on the first user gesture if desired.
 */
export function unlockAudio() {
  getAudioContext();
}
