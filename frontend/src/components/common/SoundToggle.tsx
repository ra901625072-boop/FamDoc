import { Volume2, VolumeX } from 'lucide-react';
import { motion, AnimatePresence } from 'motion/react';
import { useSoundStore } from '../../stores/useSoundStore';
import { springs } from '../../lib/motion';

interface SoundToggleProps {
  className?: string;
  showLabel?: boolean;
}

export function SoundToggle({ className = '', showLabel = false }: SoundToggleProps) {
  const { enabled, toggleEnabled } = useSoundStore();

  return (
    <motion.button
      type="button"
      onClick={toggleEnabled}
      whileTap={{ scale: 0.94 }}
      aria-label={enabled ? 'Mute interface sounds' : 'Enable interface sounds'}
      aria-pressed={enabled}
      title={enabled ? 'Interface sounds: On (click to mute)' : 'Interface sounds: Off (click to enable)'}
      className={`icon-control-btn ${enabled ? 'is-active' : ''} ${className}`}
    >
      <AnimatePresence mode="wait" initial={false}>
        {enabled ? (
          <motion.span
            key="sound-on"
            initial={{ scale: 0.78, opacity: 0 }}
            animate={{ scale: 1, opacity: 1 }}
            exit={{ scale: 0.78, opacity: 0 }}
            transition={springs.snappy}
            style={{ display: 'inline-flex', alignItems: 'center', gap: '0.4rem' }}
          >
            <Volume2 className="w-4 h-4" />
            {showLabel && <span>Sounds On</span>}
          </motion.span>
        ) : (
          <motion.span
            key="sound-off"
            initial={{ scale: 0.78, opacity: 0 }}
            animate={{ scale: 1, opacity: 1 }}
            exit={{ scale: 0.78, opacity: 0 }}
            transition={springs.snappy}
            style={{ display: 'inline-flex', alignItems: 'center', gap: '0.4rem' }}
          >
            <VolumeX className="w-4 h-4" />
            {showLabel && <span>Muted</span>}
          </motion.span>
        )}
      </AnimatePresence>
    </motion.button>
  );
}
