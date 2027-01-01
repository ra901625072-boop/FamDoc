import { useRef, useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { motion } from 'motion/react';
import { useDashboardStats, useCurrentUser } from '../api/hooks';
import { api } from '../api/client';
import { uploadService } from '../services/uploadManager';
import { toast } from '../stores/useToastStore';
import { playSound } from '../lib/sound';
import {
  staggerContainerVariants,
  staggerItemVariants,
  durations,
  easings,
} from '../lib/motion';

export function DashboardPage() {
  const { data: stats, isLoading: statsLoading, refetch } = useDashboardStats();
  const { data: user } = useCurrentUser();
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [isUploading, setIsUploading] = useState(false);
  const navigate = useNavigate();

  const totalFiles = stats?.total_files ?? 0;
  const totalFolders = stats?.total_folders ?? 0;
  const totalSize = stats?.total_size_bytes ?? stats?.total_storage_bytes ?? 0;
  const memberCount = stats?.total_members ?? 1;

  const breakdown = stats?.storage_breakdown || {};
  const getCatData = (key: string) => {
    if (breakdown[key]) return breakdown[key];
    const catFallback = stats?.category_breakdown as Record<string, number> | undefined;
    const count = catFallback?.[key] ?? 0;
    return { size: 0, count };
  };

  const quotaBytes = stats?.storage_quota_bytes ?? 524_288_000;
  const usedBytes = totalSize;
  const availableBytes = stats?.storage_available_bytes ?? Math.max(0, quotaBytes - usedBytes);
  const rawCapacityBytes = stats?.storage_raw_capacity_bytes ?? quotaBytes;
  const otherUsedBytes = stats?.storage_other_used_bytes ?? 0;
  const hasUnlimited = Boolean(stats?.storage_has_unlimited);
  const usesPooledDrives = Boolean(stats?.storage_uses_pooled_drives);
  const usedRatio = !hasUnlimited && quotaBytes > 0 ? Math.min(1, usedBytes / quotaBytes) : 0;
  const usedPct = Math.round(usedRatio * 100);

  const categorySegments = [
    { key: 'video', label: 'Videos', colorClass: 'storage-segment-video', dotClass: 'dot-video', ...getCatData('video') },
    { key: 'image', label: 'Images', colorClass: 'storage-segment-image', dotClass: 'dot-image', ...getCatData('image') },
    { key: 'pdf', label: 'PDFs', colorClass: 'storage-segment-pdf', dotClass: 'dot-pdf', ...getCatData('pdf') },
    { key: 'document', label: 'Docs', colorClass: 'storage-segment-document', dotClass: 'dot-document', ...getCatData('document') },
    { key: 'sheet', label: 'Sheets', colorClass: 'storage-segment-sheet', dotClass: 'dot-sheet', ...getCatData('sheet') },
    { key: 'text', label: 'Text', colorClass: 'storage-segment-text', dotClass: 'dot-text', ...getCatData('text') },
    { key: 'other', label: 'Other', colorClass: 'storage-segment-other', dotClass: 'dot-other', ...getCatData('other') },
  ];

  const nonEmptyCategories = categorySegments.filter((c) => c.size > 0);
  const totalCategorySize = nonEmptyCategories.reduce((sum, c) => sum + c.size, 0);

  const recentUploads = stats?.recent_uploads || stats?.recent_files || [];
  const recentActivity = stats?.recent_activity || [];

  const getGreeting = () => {
    const hour = new Date().getHours();
    if (hour < 12) return 'Good morning';
    if (hour < 18) return 'Good afternoon';
    return 'Good evening';
  };

  const handleQuickUpload = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const files = e.target.files;
    if (!files || files.length === 0) return;

    setIsUploading(true);
    try {
      await uploadService.addFiles(files);
      const label = files.length === 1 ? files[0].name : `${files.length} files`;
      toast.success(`Added ${label} to upload queue.`, { title: 'Upload started', sound: false });
      refetch();
    } catch (err: unknown) {
      const msg = err instanceof Error ? err.message : 'Upload failed';
      toast.error(msg, { title: 'Upload failed' });
    } finally {
      setIsUploading(false);
      if (fileInputRef.current) fileInputRef.current.value = '';
    }
  };

  const getActionLabel = (action = '') => {
    const map: Record<string, string> = {
      DOWNLOAD_FILE: 'Downloaded file',
      UPLOAD_FILE: 'Uploaded file',
      CREATE_FOLDER: 'Created folder',
      DELETE_FILE: 'Moved item to trash',
      DELETE_FOLDER: 'Moved folder to trash',
      SHARE_LINK_CREATE: 'Created share link',
      SHARE_LINK_REVOKE: 'Revoked share link',
      RESTORE_FILE: 'Restored file from trash',
      RESTORE_FOLDER: 'Restored folder from trash',
      RENAME_FILE: 'Renamed file',
      RENAME_FOLDER: 'Renamed folder',
      MOVE_FILE: 'Moved file',
      MOVE_FOLDER: 'Moved folder',
      LOGIN: 'Signed in',
      REGISTER: 'Registered account',
    };
    return map[action] || action.replace(/_/g, ' ').toLowerCase().replace(/^\w/, (c) => c.toUpperCase());
  };

  const getActivityIcon = (action = '') => {
    const a = action.toLowerCase();
    if (a.includes('download')) return 'fas fa-download';
    if (a.includes('upload') || a.includes('file')) return 'fas fa-cloud-upload-alt';
    if (a.includes('folder')) return 'fas fa-folder-plus';
    if (a.includes('share')) return 'fas fa-link';
    if (a.includes('restore')) return 'fas fa-undo';
    if (a.includes('member') || a.includes('invite')) return 'fas fa-user-plus';
    if (a.includes('login') || a.includes('auth')) return 'fas fa-sign-in-alt';
    if (a.includes('delete') || a.includes('trash')) return 'fas fa-trash-alt';
    return 'fas fa-history';
  };

  return (
    <div className="dashboard-page-container">
      {/* Header — Greeting & Single Dominant Primary Action */}
      <div className="content-header dashboard-header">
        <div>
          <h1 className="page-title" id="welcome-message">
            {getGreeting()}, {user?.username || 'FamDoc User'}
          </h1>
          <p className="page-subtitle">
            Your family keepsake vault is active and protected.
          </p>
        </div>

        <div>
          <input
            type="file"
            ref={fileInputRef}
            multiple
            style={{ display: 'none' }}
            onChange={handleQuickUpload}
          />
          <motion.button
            type="button"
            className="quick-action-btn primary"
            id="btn-quick-upload"
            disabled={isUploading}
            onClick={() => {
              playSound('tap');
              fileInputRef.current?.click();
            }}
            whileHover={{ y: -1 }}
            whileTap={{ scale: 0.97 }}
          >
            <i className={isUploading ? 'fas fa-spinner fa-spin' : 'fas fa-plus'} aria-hidden="true" />
            <span>{isUploading ? 'Queueing...' : 'Upload document'}</span>
          </motion.button>
        </div>
      </div>

      {/* Quiet Secondary Actions */}
      <div className="quick-actions-bar">
        <Link to="/vault?action=new-folder" className="quick-action-btn" id="btn-quick-folder" onClick={() => playSound('nav')}>
          <i className="fas fa-folder-plus" aria-hidden="true" />
          <span>New folder</span>
        </Link>
        <Link to="/profile?invite=true" className="quick-action-btn" id="btn-quick-invite" onClick={() => playSound('nav')}>
          <i className="fas fa-user-plus" aria-hidden="true" />
          <span>Invite member</span>
        </Link>
        <Link to="/storage" className="quick-action-btn" id="btn-quick-storage" onClick={() => playSound('nav')}>
          <i className="fas fa-cloud" aria-hidden="true" />
          <span>Storage pool</span>
        </Link>
      </div>

      {/* Metric Cards Row */}
      <motion.div
        className="dashboard-grid"
        variants={staggerContainerVariants}
        initial="initial"
        animate="animate"
      >
        <motion.div variants={staggerItemVariants}>
          <Link to="/vault" id="card-stat-files" className="stat-card" onClick={() => playSound('nav')}>
            <div className="stat-card-top">
              <div className="stat-icon stat-icon--blue">
                <i className="fas fa-file-alt" aria-hidden="true" />
              </div>
              <i className="fas fa-arrow-right stat-arrow" aria-hidden="true" />
            </div>
            <span className="stat-label">Total files</span>
            <div id="stat-files" className="stat-val">
              {statsLoading ? '—' : totalFiles.toLocaleString()}
            </div>
            <div className="stat-subtext">Stored across vault</div>
          </Link>
        </motion.div>

        <motion.div variants={staggerItemVariants}>
          <Link to="/vault" id="card-stat-folders" className="stat-card" onClick={() => playSound('nav')}>
            <div className="stat-card-top">
              <div className="stat-icon stat-icon--amber">
                <i className="fas fa-folder" aria-hidden="true" />
              </div>
              <i className="fas fa-arrow-right stat-arrow" aria-hidden="true" />
            </div>
            <span className="stat-label">Folders</span>
            <div id="stat-folders" className="stat-val">
              {statsLoading ? '—' : totalFolders.toLocaleString()}
            </div>
            <div className="stat-subtext">Organized collections</div>
          </Link>
        </motion.div>

        <motion.div variants={staggerItemVariants}>
          <Link to="/storage" id="card-stat-size" className="stat-card" onClick={() => playSound('nav')}>
            <div className="stat-card-top">
              <div className="stat-icon stat-icon--sky">
                <i className="fas fa-database" aria-hidden="true" />
              </div>
              <i className="fas fa-arrow-right stat-arrow" aria-hidden="true" />
            </div>
            <span className="stat-label">Storage used</span>
            <div id="stat-size" className="stat-val">
              {statsLoading ? '—' : api.helpers.formatBytes(totalSize)}
            </div>
            <div className="stat-subtext">
              {statsLoading
                ? 'Calculating capacity...'
                : hasUnlimited
                ? 'Unlimited Workspace pool'
                : `${usedPct}% of ${api.helpers.formatBytes(quotaBytes)}`}
            </div>
            {!hasUnlimited && (
              <div className="stat-card-bottom-progress">
                <motion.div
                  className="progress-bar-fill"
                  initial={{ scaleX: 0 }}
                  animate={{ scaleX: usedRatio }}
                  transition={{ duration: durations.slow, ease: easings.easeOut }}
                  style={{ background: 'var(--color-primary)' }}
                />
              </div>
            )}
          </Link>
        </motion.div>

        <motion.div variants={staggerItemVariants}>
          <Link to="/family" id="card-stat-members" className="stat-card" onClick={() => playSound('nav')}>
            <div className="stat-card-top">
              <div className="stat-icon stat-icon--slate">
                <i className="fas fa-users" aria-hidden="true" />
              </div>
              <i className="fas fa-arrow-right stat-arrow" aria-hidden="true" />
            </div>
            <span className="stat-label">Family members</span>
            <div id="stat-members" className="stat-val">
              {statsLoading ? '—' : memberCount.toLocaleString()}
            </div>
            <div className="stat-subtext">Active vault access</div>
          </Link>
        </motion.div>
      </motion.div>

      {/* Proportional Storage Distribution Card */}
      <motion.div
        id="dashboard-storage-card"
        className="storage-breakdown-card"
        initial={{ opacity: 0, y: 8 }}
        animate={{ opacity: 1, y: 0 }}
        transition={{ duration: durations.base, ease: easings.easeOut }}
      >
        <div className="breakdown-header">
          <h2 className="breakdown-title">
            <i className="fas fa-cloud" style={{ color: 'var(--color-primary)' }} aria-hidden="true" />
            <span>Family storage pool</span>
          </h2>
          <Link to="/storage" id="breakdown-pooled-info" className="breakdown-subtitle" onClick={() => playSound('nav')}>
            Manage storage &rarr;
          </Link>
        </div>

        <div className="breakdown-summary-line">
          {hasUnlimited ? (
            <>
              <strong>{api.helpers.formatBytes(usedBytes)}</strong> used &bull; Unlimited Google Workspace pool
            </>
          ) : (
            <>
              <strong>{api.helpers.formatBytes(availableBytes)}</strong> available of{' '}
              <strong>{api.helpers.formatBytes(quotaBytes)}</strong>
              {usesPooledDrives && (
                <>
                  {' '}
                  &bull; {api.helpers.formatBytes(usedBytes)} FamDoc ({usedPct}%)
                  {otherUsedBytes > 0
                    ? ` • ${api.helpers.formatBytes(otherUsedBytes)} outside FamDoc of ${api.helpers.formatBytes(rawCapacityBytes)}`
                    : ''}
                </>
              )}
            </>
          )}
        </div>

        {/* Honest Proportional Category Bar */}
        <div id="category-progress-container" className="breakdown-progress-container" role="progressbar" aria-valuenow={usedPct} aria-valuemin={0} aria-valuemax={100}>
          {nonEmptyCategories.length > 0 && totalCategorySize > 0 ? (
            nonEmptyCategories.map((c) => {
              const sharePct = (c.size / (hasUnlimited ? totalCategorySize : Math.max(totalCategorySize, quotaBytes * 0.01))) * 100;
              // Scale relative to used space so small vaults remain visually informative
              const visualPct = (c.size / totalCategorySize) * (hasUnlimited ? 100 : Math.max(usedPct, 6));
              return (
                <motion.div
                  key={c.key}
                  className={`storage-progress-segment ${c.colorClass}`}
                  initial={{ scaleX: 0 }}
                  animate={{ scaleX: 1 }}
                  transition={{ duration: durations.slow, ease: easings.easeOut }}
                  style={{ width: `${Math.max(1.5, visualPct)}%`, minWidth: '4px' }}
                  title={`${c.label}: ${api.helpers.formatBytes(c.size)} (${Math.round(sharePct)}%)`}
                />
              );
            })
          ) : (
            <div style={{ width: '100%' }} />
          )}
        </div>

        {nonEmptyCategories.length > 0 ? (
          <div id="breakdown-legend-grid" className="breakdown-legend-grid">
            {nonEmptyCategories.map((c) => (
              <div key={c.key} className="breakdown-legend-chip">
                <span className={`chip-color-dot ${c.dotClass}`} aria-hidden="true" />
                <div className="chip-info">
                  <span className="chip-label">{c.label}</span>
                  <span id={`meta-cat-${c.key}`} className="chip-meta">
                    {api.helpers.formatBytes(c.size)}
                  </span>
                </div>
              </div>
            ))}
          </div>
        ) : (
          <p className="breakdown-empty-note">No documents stored yet. Upload your first file to see format distribution.</p>
        )}
      </motion.div>

      {/* Two-Column Feed Section */}
      <div className="dashboard-sections">
        {/* Recent Documents */}
        <section className="famdoc-card">
          <div className="famdoc-card-header" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
            <h2 className="famdoc-card-title">Recent documents</h2>
            <Link to="/vault" className="breakdown-subtitle" onClick={() => playSound('nav')}>
              View all &rarr;
            </Link>
          </div>

          <div id="recent-uploads-list" className="scrollable-dashboard-list">
            {recentUploads.length === 0 ? (
              <div className="empty-state" style={{ padding: '2.5rem 1rem' }}>
                <i className="fas fa-cloud-upload-alt empty-state-icon" aria-hidden="true" />
                <p className="empty-state-title" style={{ fontSize: '0.98rem' }}>No recent documents</p>
                <p className="empty-state-text" style={{ fontSize: '0.82rem' }}>
                  Click &ldquo;Upload document&rdquo; to add your family files.
                </p>
              </div>
            ) : (
              recentUploads.slice(0, 6).map((file) => {
                const canThumb =
                  file.file_type?.toLowerCase().startsWith('image/') ||
                  /\.(jpg|jpeg|png|webp|gif|svg)$/i.test(file.filename) ||
                  file.file_type === 'application/pdf' ||
                  file.filename.toLowerCase().endsWith('.pdf');

                return (
                  <div
                    key={file.id}
                    role="button"
                    tabIndex={0}
                    className="recent-upload-row"
                    onClick={() => {
                      playSound('preview');
                      navigate(`/vault?preview=${file.id}`);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' || e.key === ' ') {
                        e.preventDefault();
                        playSound('preview');
                        navigate(`/vault?preview=${file.id}`);
                      }
                    }}
                  >
                    <div className="recent-thumb-box">
                      <i
                        className={`item-icon ${api.helpers.getFileIconClass(file.filename, file.file_type)} recent-thumb-fallback`}
                        aria-hidden="true"
                      />
                      {canThumb && (
                        <img
                          className="recent-thumb-img"
                          src={api.files.getPreviewUrl(file.id, file.preview_token, true)}
                          alt=""
                          loading="lazy"
                          onLoad={(e) => {
                            e.currentTarget.classList.add('loaded');
                            const fallback = e.currentTarget.parentElement?.querySelector('.recent-thumb-fallback') as HTMLElement | null;
                            if (fallback) fallback.style.opacity = '0';
                          }}
                          onError={(e) => {
                            e.currentTarget.style.display = 'none';
                            const fallback = e.currentTarget.parentElement?.querySelector('.recent-thumb-fallback') as HTMLElement | null;
                            if (fallback) fallback.style.opacity = '1';
                          }}
                        />
                      )}
                    </div>
                    <div className="recent-row-content">
                      <div className="recent-row-title-line">
                        <span className="recent-row-name" title={file.filename}>
                          {file.filename}
                        </span>
                        <span className="file-format-pill">
                          {api.helpers.getFileFormatLabel(file.filename, file.file_type)}
                        </span>
                      </div>
                      <div className="recent-row-meta">
                        {api.helpers.formatBytes(file.file_size ?? file.size_bytes ?? 0)} &bull; {api.helpers.getRelativeTime(file.created_at ?? file.upload_date)}
                      </div>
                    </div>
                    <i className="fas fa-chevron-right" style={{ fontSize: '0.7rem', color: 'var(--text-ink-tertiary)' }} aria-hidden="true" />
                  </div>
                );
              })
            )}
          </div>
        </section>

        {/* Vault Activity */}
        <section className="famdoc-card">
          <div className="famdoc-card-header" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
            <h2 className="famdoc-card-title">Recent activity</h2>
            <span className="live-indicator-pill">
              <span className="live-indicator-dot" aria-hidden="true" />
              Live
            </span>
          </div>

          <div id="activity-feed-list" className="activity-feed scrollable-dashboard-list">
            {recentActivity.length === 0 ? (
              <div className="empty-state" style={{ padding: '2.5rem 1rem' }}>
                <i className="fas fa-shield-alt empty-state-icon" aria-hidden="true" />
                <p className="empty-state-title" style={{ fontSize: '0.98rem' }}>Vault is secure</p>
                <p className="empty-state-text" style={{ fontSize: '0.82rem' }}>
                  File uploads, downloads, and shares appear here.
                </p>
              </div>
            ) : (
              recentActivity.slice(0, 7).map((act) => (
                <div key={act.id} className="activity-item">
                  <div className="activity-icon">
                    <i className={getActivityIcon(act.action)} aria-hidden="true" />
                  </div>
                  <div className="activity-details">
                    <div className="activity-title">{getActionLabel(act.action)}</div>
                    <div className="activity-meta">
                      {act.username || act.actor_username ? `By ${act.username || act.actor_username} • ` : ''}
                      {api.helpers.getRelativeTime(act.timestamp)}
                    </div>
                  </div>
                </div>
              ))
            )}
          </div>
        </section>
      </div>
    </div>
  );
}
