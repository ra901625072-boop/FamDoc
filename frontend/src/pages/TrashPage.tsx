import { useState } from 'react';
import { motion, AnimatePresence } from 'motion/react';
import { useTrashItems, useRestoreTrash, usePurgeTrash, useCurrentUser } from '../api/hooks';
import { api } from '../api/client';
import { confirmDialog } from '../stores/useConfirmStore';
import { toast } from '../stores/useToastStore';
import { playSound } from '../lib/sound';
import { springs } from '../lib/motion';

export function TrashPage() {
  const { data: user } = useCurrentUser();
  const { data: items = [], isLoading } = useTrashItems();
  const restoreMut = useRestoreTrash();
  const purgeMut = usePurgeTrash();

  const [selectedKeys, setSelectedKeys] = useState<string[]>([]);
  const isAdmin = user?.role === 'admin';

  const handleToggleSelect = (key: string) => {
    setSelectedKeys((prev) => {
      const exists = prev.includes(key);
      playSound(exists ? 'toggleOff' : 'toggleOn');
      return exists ? prev.filter((k) => k !== key) : [...prev, key];
    });
  };

  const isAllSelected = items.length > 0 && selectedKeys.length === items.length;

  const handleToggleSelectAll = () => {
    if (isAllSelected) {
      playSound('toggleOff');
      setSelectedKeys([]);
    } else {
      playSound('toggleOn');
      setSelectedKeys(items.map((i) => `${i.item_type}-${i.id}`));
    }
  };

  const handleClearSelection = () => setSelectedKeys([]);

  const handleRestore = async (type: 'file' | 'folder', id: number, name: string) => {
    const ok = await confirmDialog({
      title: `Restore "${name}"?`,
      description: 'This item will be returned to the family vault.',
      confirmLabel: 'Restore Item',
      tone: 'primary',
    });
    if (!ok) return;
    try {
      await restoreMut.mutateAsync({ itemType: type, itemId: id });
      setSelectedKeys((prev) => prev.filter((k) => k !== `${type}-${id}`));
      toast.success(`Restored "${name}".`);
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to restore item.');
    }
  };

  const handlePurge = async (type: 'file' | 'folder', id: number, name: string) => {
    const ok = await confirmDialog({
      title: `Permanently delete "${name}"?`,
      description: 'This cannot be undone. The item and its stored copy will be removed forever.',
      confirmLabel: 'Purge Permanently',
      tone: 'danger',
    });
    if (!ok) return;
    try {
      await purgeMut.mutateAsync({ itemType: type, itemId: id });
      setSelectedKeys((prev) => prev.filter((k) => k !== `${type}-${id}`));
      toast.info(`Permanently purged "${name}".`, { sound: false });
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to purge item.');
    }
  };

  const handleBulkRestore = async () => {
    const count = selectedKeys.length;
    const ok = await confirmDialog({
      title: `Restore ${count} item${count > 1 ? 's' : ''}?`,
      description: 'All selected items will be returned to your shared family vault.',
      confirmLabel: `Restore ${count}`,
      tone: 'primary',
    });
    if (!ok) return;
    try {
      for (const key of selectedKeys) {
        const [type, idStr] = key.split('-');
        await restoreMut.mutateAsync({ itemType: type as 'file' | 'folder', itemId: parseInt(idStr, 10) });
      }
      toast.success(`Restored ${count} item${count > 1 ? 's' : ''}.`);
      handleClearSelection();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to restore selected items.');
    }
  };

  const handleBulkPurge = async () => {
    const count = selectedKeys.length;
    const ok = await confirmDialog({
      title: `Permanently purge ${count} item${count > 1 ? 's' : ''}?`,
      description: 'This action is irreversible and removes all selected files permanently.',
      confirmLabel: `Purge ${count} Forever`,
      tone: 'danger',
    });
    if (!ok) return;
    try {
      for (const key of selectedKeys) {
        const [type, idStr] = key.split('-');
        await purgeMut.mutateAsync({ itemType: type as 'file' | 'folder', itemId: parseInt(idStr, 10) });
      }
      toast.info(`Permanently purged ${count} item${count > 1 ? 's' : ''}.`, { sound: false });
      handleClearSelection();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to purge selected items.');
    }
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '1.15rem' }}>
      {/* Content Header */}
      <div className="content-header" style={{ marginBottom: 0 }}>
        <div>
          <h1 className="page-title">Recycle Bin</h1>
          <p className="page-subtitle">
            Recover soft-deleted items. Only vault administrators can permanently purge records.
          </p>
        </div>
      </div>

      {/* Toolbar */}
      <div className="browser-toolbar" style={{ marginBottom: 0 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
          <label className="fd-select-checkbox-container" style={{ marginBottom: 0 }} title="Select all items">
            <input
              type="checkbox"
              id="select-all-checkbox"
              checked={isAllSelected}
              onChange={handleToggleSelectAll}
            />
            <span className="fd-select-checkmark" />
          </label>
          <button
            type="button"
            id="select-all-text-btn"
            onClick={handleToggleSelectAll}
            style={{
              background: 'transparent',
              border: 'none',
              fontSize: '0.84rem',
              color: 'var(--text-ink-secondary)',
              fontWeight: 600,
              cursor: 'pointer',
            }}
          >
            Select All
          </button>
        </div>

        <span className="badge badge-secondary tabular-nums">
          {items.length} item{items.length !== 1 ? 's' : ''} in trash
        </span>
      </div>

      {/* Surface */}
      <div className="famdoc-card" style={{ minHeight: '360px' }}>
        {isLoading ? (
          <div className="empty-state">
            <i className="fas fa-spinner fa-spin" style={{ fontSize: '1.5rem', color: 'var(--color-primary)' }} aria-hidden="true" />
            <p className="empty-state-text">Loading deleted records...</p>
          </div>
        ) : items.length === 0 ? (
          <div id="recycle-empty" className="empty-state">
            <i className="fas fa-trash-restore empty-state-icon" aria-hidden="true" />
            <h3 className="empty-state-title">Recycle bin is empty</h3>
            <p className="empty-state-text">No folders or files have been deleted recently.</p>
          </div>
        ) : (
          <div id="recycle-list" className="items-list">
            {items.map((item, index) => {
              const key = `${item.item_type}-${item.id}`;
              const isSelected = selectedKeys.includes(key);
              const iconClass =
                item.item_type === 'folder'
                  ? 'item-icon folder fas fa-folder'
                  : `item-icon ${api.helpers.getFileIconClass(item.name, '')}`;

              return (
                <div
                  key={key}
                  className={`vault-item fd-fade-up fd-stagger ${isSelected ? 'selected' : ''}`}
                  style={{ '--fd-delay': `${Math.min(index * 0.025, 0.16)}s` } as React.CSSProperties}
                >
                  <label
                    className="fd-select-checkbox-container"
                    style={{ marginRight: 0 }}
                    onClick={(e) => e.stopPropagation()}
                  >
                    <input
                      type="checkbox"
                      className="item-select-checkbox"
                      checked={isSelected}
                      onChange={() => handleToggleSelect(key)}
                    />
                    <span className="fd-select-checkmark" />
                  </label>

                  <i className={iconClass} aria-hidden="true" />

                  <div className="item-details">
                    <div className="item-name" title={item.name}>{item.name}</div>
                    <div className="item-meta-size">
                      {item.size ? api.helpers.formatBytes(item.size) : item.item_type === 'folder' ? 'Folder' : '—'}
                    </div>
                    <div className="item-meta-date">
                      Deleted {api.helpers.formatDate(item.deleted_at).split(',')[0]}
                    </div>
                    <div className="item-meta-uploader">—</div>
                  </div>

                  <div className="item-actions-buttons" style={{ display: 'flex', alignItems: 'center', gap: '0.45rem' }}>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => handleRestore(item.item_type, item.id, item.name)}
                    >
                      <i className="fas fa-undo" aria-hidden="true" />
                      <span>Restore</span>
                    </button>

                    {isAdmin && (
                      <button
                        type="button"
                        className="btn btn-danger btn-sm"
                        onClick={() => handlePurge(item.item_type, item.id, item.name)}
                      >
                        <i className="fas fa-trash-alt" aria-hidden="true" />
                        <span>Purge</span>
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Bulk Actions Bar */}
      <AnimatePresence>
        {selectedKeys.length > 0 && (
          <motion.div
            id="bulk-actions-bar"
            className="bulk-actions-bar"
            initial={{ opacity: 0, y: 24, x: '-50%' }}
            animate={{ opacity: 1, y: 0, x: '-50%' }}
            exit={{ opacity: 0, y: 24, x: '-50%' }}
            transition={springs.gentle}
          >
            <div className="bulk-selected-count">
              <span id="bulk-selected-text">
                {selectedKeys.length} item{selectedKeys.length !== 1 ? 's' : ''} selected
              </span>
            </div>
            <div className="bulk-action-buttons">
              <button
                type="button"
                className="btn btn-secondary"
                id="bulk-clear-btn"
                onClick={() => {
                  playSound('tap');
                  handleClearSelection();
                }}
              >
                <i className="fas fa-times" aria-hidden="true" /> Cancel
              </button>
              <button type="button" className="btn btn-secondary" id="bulk-restore-btn" onClick={handleBulkRestore}>
                <i className="fas fa-undo" aria-hidden="true" /> Restore
              </button>
              {isAdmin && (
                <button type="button" className="btn btn-danger" id="bulk-purge-btn" onClick={handleBulkPurge}>
                  <i className="fas fa-trash-alt" aria-hidden="true" /> Purge
                </button>
              )}
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
