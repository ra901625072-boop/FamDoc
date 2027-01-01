/**
 * FamDoc Motion System (Refined · Compositor-Only · Accessible)
 * Single source of truth for duration hierarchy, natural physics curves,
 * and reusable motion variants.
 *
 * Rules:
 * - Animate only compositor properties (`transform`, `opacity`).
 * - Fast exits (`easeIn`), calm decelerated entrances (`easeOut`).
 * - Cap stagger sequences <= 180ms total so power users never wait.
 * - Honored globally via <MotionConfig reducedMotion="user"> in App.tsx.
 */

import { type Transition, type Variants } from 'motion/react';

// ============================================================================
// 1. DESIGN TOKENS
// ============================================================================

export const durations = {
  instant: 0.09, // 90ms  — press feedback, micro clicks
  fast: 0.16,    // 160ms — hover, dropdowns, exits, tooltips
  base: 0.24,    // 240ms — modals, cards, toasts, tabs
  slow: 0.36,    // 360ms — route switches, capacity bar reveals
} as const;

export const easings = {
  // Fast arrival deceleration (elements land calmly)
  easeOut: [0.16, 1, 0.3, 1] as const,
  // Subtle departure acceleration (exits feel brisk and responsive)
  easeIn: [0.7, 0, 0.84, 0] as const,
  // Balanced standard state morphing
  easeInOut: [0.45, 0, 0.55, 1] as const,
  // Gentle continuous curve for hero marketing ambiance only
  ambient: [0.42, 0, 0.58, 1] as const,
} as const;

export const springs = {
  default: {
    type: 'spring',
    stiffness: 340,
    damping: 32,
    mass: 0.9,
  } as Transition,

  gentle: {
    type: 'spring',
    stiffness: 260,
    damping: 30,
    mass: 1,
  } as Transition,

  snappy: {
    type: 'spring',
    stiffness: 460,
    damping: 34,
    mass: 0.75,
  } as Transition,

  success: {
    type: 'spring',
    stiffness: 360,
    damping: 26,
    mass: 0.85,
  } as Transition,
} as const;

export const transforms = {
  entryTranslateY: 8,
  hoverLiftY: -2,
  pressScale: 0.97,
  modalInitialScale: 0.96,
  staggerInterval: 0.028, // Capped quickly for snappy grids
} as const;

// ============================================================================
// 2. REUSABLE ANIMATION VARIANTS (GPU Compositor Properties Only)
// ============================================================================

export const fadeInVariants: Variants = {
  initial: { opacity: 0 },
  animate: {
    opacity: 1,
    transition: { duration: durations.fast, ease: easings.easeOut },
  },
  exit: {
    opacity: 0,
    transition: { duration: durations.instant, ease: easings.easeIn },
  },
};

export const fadeUpVariants: Variants = {
  initial: { opacity: 0, y: transforms.entryTranslateY },
  animate: {
    opacity: 1,
    y: 0,
    transition: { duration: durations.base, ease: easings.easeOut },
  },
  exit: {
    opacity: 0,
    y: -4,
    transition: { duration: durations.fast, ease: easings.easeIn },
  },
};

export const scaleInVariants: Variants = {
  initial: { opacity: 0, scale: transforms.modalInitialScale },
  animate: {
    opacity: 1,
    scale: 1,
    transition: { ...springs.gentle },
  },
  exit: {
    opacity: 0,
    scale: 0.97,
    transition: { duration: durations.fast, ease: easings.easeIn },
  },
};

export const pageTransitionVariants: Variants = {
  initial: { opacity: 0, y: 6 },
  animate: {
    opacity: 1,
    y: 0,
    transition: { duration: durations.base, ease: easings.easeOut },
  },
  exit: {
    opacity: 0,
    y: -4,
    transition: { duration: durations.instant, ease: easings.easeIn },
  },
};

/**
 * Pure opacity fade on backdrop (backdrop-filter is set statically in CSS
 * to avoid costly per-frame compositor blurs on laptops and mobile GPUs).
 */
export const modalBackdropVariants: Variants = {
  initial: { opacity: 0 },
  animate: {
    opacity: 1,
    transition: { duration: durations.fast, ease: easings.easeOut },
  },
  exit: {
    opacity: 0,
    transition: { duration: durations.instant, ease: easings.easeIn },
  },
};

export const modalDialogVariants: Variants = {
  initial: { opacity: 0, scale: 0.96, y: 10 },
  animate: {
    opacity: 1,
    scale: 1,
    y: 0,
    transition: { ...springs.gentle },
  },
  exit: {
    opacity: 0,
    scale: 0.97,
    y: 6,
    transition: { duration: durations.fast, ease: easings.easeIn },
  },
};

export const bottomSheetVariants: Variants = {
  initial: { y: '100%', opacity: 0.6 },
  animate: {
    y: 0,
    opacity: 1,
    transition: { ...springs.gentle },
  },
  exit: {
    y: '100%',
    opacity: 0,
    transition: { duration: durations.fast, ease: easings.easeIn },
  },
};

export const dropdownVariants: Variants = {
  initial: { opacity: 0, scale: 0.95, y: -4 },
  animate: {
    opacity: 1,
    scale: 1,
    y: 0,
    transition: { duration: durations.fast, ease: easings.easeOut },
  },
  exit: {
    opacity: 0,
    scale: 0.96,
    y: -4,
    transition: { duration: durations.instant, ease: easings.easeIn },
  },
};

export const toastVariants: Variants = {
  initial: { opacity: 0, y: 14, scale: 0.96 },
  animate: {
    opacity: 1,
    y: 0,
    scale: 1,
    transition: { ...springs.default },
  },
  exit: {
    opacity: 0,
    y: 10,
    scale: 0.96,
    transition: { duration: durations.fast, ease: easings.easeIn },
  },
};

export const staggerContainerVariants: Variants = {
  initial: {},
  animate: {
    transition: {
      staggerChildren: transforms.staggerInterval,
      delayChildren: 0.01,
    },
  },
};

export const staggerItemVariants: Variants = {
  initial: { opacity: 0, y: 7 },
  animate: {
    opacity: 1,
    y: 0,
    transition: { duration: durations.base, ease: easings.easeOut },
  },
  exit: {
    opacity: 0,
    y: -3,
    transition: { duration: durations.instant, ease: easings.easeIn },
  },
};

/**
 * Calm static settle for empty states in productivity views (no endless bobbing).
 * Kept exported under original name for compatibility.
 */
export const emptyStateFloatVariants: Variants = {
  initial: { opacity: 0, scale: 0.94 },
  animate: {
    opacity: 1,
    scale: 1,
    transition: { duration: durations.base, ease: easings.easeOut },
  },
};

export const errorShakeAnimation = {
  x: [0, -4, 4, -3, 3, -1, 0],
  transition: { duration: 0.32, ease: easings.easeInOut },
};

export const tactilePress = {
  whileHover: { y: -1, transition: { duration: durations.fast, ease: easings.easeOut } },
  whileTap: { scale: transforms.pressScale, transition: { duration: durations.instant, ease: easings.easeOut } },
};

export const tactileCard = {
  whileHover: { y: transforms.hoverLiftY, transition: { duration: durations.fast, ease: easings.easeOut } },
  whileTap: { scale: 0.985, transition: { duration: durations.instant, ease: easings.easeOut } },
};

export function getReducedMotionVariants(variants: Variants, shouldReduceMotion: boolean | null): Variants {
  if (!shouldReduceMotion) return variants;

  const reduced: Variants = {};
  for (const [key, val] of Object.entries(variants)) {
    if (typeof val === 'object' && val !== null) {
      reduced[key] = {
        ...val,
        x: 0,
        y: 0,
        scale: 1,
        rotate: 0,
        transition: { duration: durations.instant },
      };
    } else {
      reduced[key] = val;
    }
  }
  return reduced;
}
