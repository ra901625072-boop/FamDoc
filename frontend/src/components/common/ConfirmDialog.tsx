import { useEffect, useRef } from 'react';
import { AnimatePresence, motion } from 'motion/react';
import { AlertTriangle, Trash2, HelpCircle, X } from 'lucide-react';
import { useConfirmStore } from '../../stores/useConfirmStore';
import { modalBackdropVariants, modalDialogVariants } from '../../lib/motion';

export function ConfirmDialog() {
  const { isOpen, options, close } = useConfirmStore();
  const confirmBtnRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!isOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        close(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    const focusTimer = window.setTimeout(() => confirmBtnRef.current?.focus(), 40);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.clearTimeout(focusTimer);
    };
  }, [isOpen, close]);

  const tone = options?.tone ?? 'primary';

  return (
    <AnimatePresence>
      {isOpen && options && (
        <motion.div
          className="modal-overlay show fd-confirm-overlay"
          variants={modalBackdropVariants}
          initial="initial"
          animate="animate"
          exit="exit"
          onClick={() => close(false)}
        >
          <motion.div
            className="famdoc-modal fd-confirm-dialog"
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="fd-confirm-title"
            aria-describedby="fd-confirm-desc"
            variants={modalDialogVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="fd-confirm-header">
              <div className={`fd-confirm-icon fd-confirm-icon--${tone}`} aria-hidden="true">
                {tone === 'danger' ? (
                  <Trash2 className="w-5 h-5" />
                ) : tone === 'warning' ? (
                  <AlertTriangle className="w-5 h-5" />
                ) : (
                  <HelpCircle className="w-5 h-5" />
                )}
              </div>
              <button
                type="button"
                className="modal-close"
                aria-label="Close confirmation"
                onClick={() => close(false)}
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <div className="fd-confirm-body">
              <h3 id="fd-confirm-title" className="fd-confirm-title">
                {options.title}
              </h3>
              <p id="fd-confirm-desc" className="fd-confirm-desc">
                {options.description}
              </p>
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn btn-secondary"
                onClick={() => close(false)}
              >
                {options.cancelLabel ?? 'Cancel'}
              </button>
              <button
                ref={confirmBtnRef}
                type="button"
                className={`btn ${tone === 'danger' ? 'btn-danger' : 'btn-primary'}`}
                onClick={() => close(true)}
              >
                {options.confirmLabel ?? 'Confirm'}
              </button>
            </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
