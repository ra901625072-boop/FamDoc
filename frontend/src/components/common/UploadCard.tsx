import { useState, useEffect } from 'react';
import { ChevronDown, ChevronUp, CheckCircle2, AlertCircle, Loader2, X } from 'lucide-react';
import { motion, AnimatePresence } from 'motion/react';
import { uploadService, type UploadQueueItem } from '../../services/uploadManager';
import { api } from '../../api/client';
import { playSound } from '../../lib/sound';
import { springs, durations, easings } from '../../lib/motion';

export function UploadCard() {
  const [queue, setQueue] = useState<UploadQueueItem[]>([]);
  const [isCollapsed, setIsCollapsed] = useState(false);

  useEffect(() => {
    return uploadService.subscribe((items) => setQueue(items));
  }, []);

  const activeCount = queue.filter((i) => i.status === 'uploading' || i.status === 'pending').length;
  const completedCount = queue.filter((i) => i.status === 'completed').length;
  const failedCount = queue.filter((i) => i.status === 'failed').length;
  const totalCount = queue.length;

  const toggleCollapse = () => {
    playSound('tap');
    setIsCollapsed((prev) => !prev);
  };

  return (
    <AnimatePresence>
      {queue.length > 0 && (
        <motion.div
          id="famdoc-upload-card"
          initial={{ opacity: 0, y: 20, scale: 0.96 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={{ opacity: 0, y: 16, scale: 0.96 }}
          transition={springs.gentle}
          className="fixed bottom-20 md:bottom-6 right-4 z-50 w-[332px] max-w-[calc(100vw-2rem)] rounded-2xl bg-[var(--surface-elevated)] border border-[var(--border-paper-dark)] shadow-[var(--shadow-xl)] backdrop-blur-md overflow-hidden"
          role="region"
          aria-label="Upload queue"
        >
          <div
            role="button"
            tabIndex={0}
            aria-expanded={!isCollapsed}
            onClick={toggleCollapse}
            onKeyDown={(e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                toggleCollapse();
              }
            }}
            className="flex items-center justify-between p-3.5 px-4 cursor-pointer select-none border-b border-[var(--border-paper)] bg-[var(--surface-paper-tint)] hover:bg-[var(--surface-paper-hover)] transition-colors"
          >
            <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text-ink)]">
              {activeCount > 0 ? (
                <Loader2 className="w-4 h-4 animate-spin text-[var(--color-primary)]" />
              ) : failedCount > 0 ? (
                <motion.span initial={{ scale: 0.85 }} animate={{ scale: 1 }} transition={springs.snappy} className="inline-flex">
                  <AlertCircle className="w-4 h-4 text-[var(--warning-red)]" />
                </motion.span>
              ) : (
                <motion.span initial={{ scale: 0.85 }} animate={{ scale: 1 }} transition={springs.success} className="inline-flex">
                  <CheckCircle2 className="w-4 h-4 text-[var(--success-sage)]" />
                </motion.span>
              )}
              <span className="tabular-nums">
                {activeCount > 0
                  ? `Uploading ${Math.min(completedCount + 1, totalCount)} of ${totalCount}...`
                  : failedCount > 0
                  ? `${failedCount} upload${failedCount > 1 ? 's' : ''} failed`
                  : 'All uploads complete'}
              </span>
            </div>
            <span className="text-[var(--text-ink-muted)] inline-flex" aria-hidden="true">
              {isCollapsed ? <ChevronUp className="w-4 h-4" /> : <ChevronDown className="w-4 h-4" />}
            </span>
          </div>

          <AnimatePresence initial={false}>
            {!isCollapsed && (
              <motion.div
                initial={{ opacity: 0, y: -4 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -4 }}
                transition={{ duration: durations.fast, ease: easings.easeOut }}
                className="max-h-60 overflow-y-auto p-3 divide-y divide-[var(--border-subtle)]"
              >
                {queue.map((item) => (
                  <div key={item.id} className="py-2.5 first:pt-1 last:pb-1">
                    <div className="flex items-center justify-between text-xs mb-1.5 gap-2">
                      <span className="font-medium text-[var(--text-ink)] truncate" title={item.name}>
                        {item.name}
                      </span>
                      <span className="text-[var(--text-ink-muted)] tabular-nums shrink-0 font-medium">
                        {item.status === 'completed'
                          ? 'Done'
                          : item.status === 'failed'
                          ? 'Failed'
                          : `${item.progress}%`}
                      </span>
                    </div>
                    <div className="w-full bg-[var(--surface-paper-tint)] rounded-full h-1.5 overflow-hidden">
                      <motion.div
                        className={`h-full w-full rounded-full ${
                          item.status === 'completed'
                            ? 'bg-[var(--success-sage)]'
                            : item.status === 'failed'
                            ? 'bg-[var(--warning-red)]'
                            : 'bg-[var(--color-primary)]'
                        }`}
                        style={{ transformOrigin: 'left center' }}
                        initial={{ scaleX: 0 }}
                        animate={{ scaleX: Math.max(0.02, item.progress / 100) }}
                        transition={{ duration: durations.fast, ease: easings.easeOut }}
                      />
                    </div>
                    <div className="flex items-center justify-between mt-1.5 text-[11px] text-[var(--text-ink-muted)] tabular-nums">
                      <span>{api.helpers.formatBytes(item.size)}</span>
                      {item.status === 'pending' || item.status === 'uploading' ? (
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            playSound('delete');
                            uploadService.cancelUpload(item.id);
                          }}
                          className="hover:text-[var(--warning-red)] flex items-center gap-0.5 transition-colors cursor-pointer"
                        >
                          <X className="w-3 h-3" /> Cancel
                        </button>
                      ) : item.error ? (
                        <span className="text-[var(--warning-red)] truncate max-w-[180px]" title={item.error}>
                          {item.error}
                        </span>
                      ) : null}
                    </div>
                  </div>
                ))}
                {activeCount === 0 && (
                  <div className="pt-2.5 text-right">
                    <button
                      type="button"
                      onClick={() => {
                        playSound('tap');
                        uploadService.clearCompleted();
                      }}
                      className="text-xs font-semibold text-[var(--color-primary)] hover:underline cursor-pointer"
                    >
                      Clear finished
                    </button>
                  </div>
                )}
              </motion.div>
            )}
          </AnimatePresence>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
