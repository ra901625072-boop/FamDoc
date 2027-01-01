import { Moon, Sun } from 'lucide-react';
import { motion, AnimatePresence } from 'motion/react';
import { useThemeStore } from '../../stores/useThemeStore';
import { playSound } from '../../lib/sound';
import { springs } from '../../lib/motion';

export function ThemeToggle({ className = '' }: { className?: string }) {
  const { theme, toggleTheme } = useThemeStore();

  return (
    <motion.button
      type="button"
      id="theme-toggle"
      onClick={() => {
        playSound(theme === 'dark' ? 'toggleOn' : 'toggleOff');
        toggleTheme();
      }}
      whileTap={{ scale: 0.94 }}
      aria-label={`Switch to ${theme === 'dark' ? 'light' : 'dark'} mode`}
      title={`Switch to ${theme === 'dark' ? 'light' : 'dark'} mode`}
      className={`icon-control-btn theme-icon-btn ${className}`}
    >
      <AnimatePresence mode="wait" initial={false}>
        {theme === 'dark' ? (
          <motion.span
            key="sun"
            initial={{ rotate: -35, scale: 0.78, opacity: 0 }}
            animate={{ rotate: 0, scale: 1, opacity: 1 }}
            exit={{ rotate: 35, scale: 0.78, opacity: 0 }}
            transition={springs.snappy}
            style={{ display: 'inline-flex', alignItems: 'center', justifyContent: 'center' }}
          >
            <Sun className="w-4 h-4 text-amber-400" />
          </motion.span>
        ) : (
          <motion.span
            key="moon"
            initial={{ rotate: 35, scale: 0.78, opacity: 0 }}
            animate={{ rotate: 0, scale: 1, opacity: 1 }}
            exit={{ rotate: -35, scale: 0.78, opacity: 0 }}
            transition={springs.snappy}
            style={{ display: 'inline-flex', alignItems: 'center', justifyContent: 'center' }}
          >
            <Moon className="w-4 h-4 text-[var(--color-primary)]" />
          </motion.span>
        )}
      </AnimatePresence>
    </motion.button>
  );
}
