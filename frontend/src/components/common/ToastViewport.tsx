import { AnimatePresence, motion } from 'motion/react';
import { CheckCircle2, AlertCircle, AlertTriangle, Info, X } from 'lucide-react';
import { useToastStore, type ToastKind } from '../../stores/useToastStore';
import { toastVariants } from '../../lib/motion';

const ICON_MAP: Record<ToastKind, React.ReactNode> = {
  success: <CheckCircle2 className="w-4 h-4" />,
  error: <AlertCircle className="w-4 h-4" />,
  warning: <AlertTriangle className="w-4 h-4" />,
  info: <Info className="w-4 h-4" />,
};

export function ToastViewport() {
  const { toasts, dismiss } = useToastStore();

  return (
    <div className="fd-toast-viewport" aria-live="polite" aria-atomic="false" role="region" aria-label="Notifications">
      <AnimatePresence initial={false}>
        {toasts.map((item) => (
          <motion.div
            key={item.id}
            layout
            variants={toastVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            role={item.kind === 'error' ? 'alert' : 'status'}
            className={`fd-toast fd-toast--${item.kind}`}
          >
            <div className="fd-toast__icon" aria-hidden="true">
              {ICON_MAP[item.kind]}
            </div>
            <div className="fd-toast__content">
              {item.title && <div className="fd-toast__title">{item.title}</div>}
              <div className="fd-toast__message">{item.message}</div>
            </div>
            <button
              type="button"
              className="fd-toast__close"
              onClick={() => dismiss(item.id)}
              aria-label="Dismiss notification"
            >
              <X className="w-3.5 h-3.5" />
            </button>
            <motion.div
              className="fd-toast__progress"
              initial={{ scaleX: 1 }}
              animate={{ scaleX: 0 }}
              transition={{ duration: item.durationMs / 1000, ease: 'linear' }}
            />
          </motion.div>
        ))}
      </AnimatePresence>
    </div>
  );
}
