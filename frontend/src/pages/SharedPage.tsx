import { useState, useEffect } from 'react';
import { useParams, Link } from 'react-router-dom';
import { motion, AnimatePresence } from 'motion/react';
import { api } from '../api/client';
import type { PublicShareInfo } from '../api/types';
import { ThemeToggle } from '../components/common/ThemeToggle';
import { SoundToggle } from '../components/common/SoundToggle';
import { toast } from '../stores/useToastStore';
import { playSound } from '../lib/sound';
import { Download, Lock, AlertTriangle, FileText, Clock, Eye, EyeOff } from 'lucide-react';
import { scaleInVariants, fadeInVariants } from '../lib/motion';

export function SharedPage() {
  const { token } = useParams<{ token: string }>();
  const [info, setInfo] = useState<PublicShareInfo | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [downloading, setDownloading] = useState(false);

  useEffect(() => {
    if (!token) {
      setError('Invalid link: No share token provided.');
      setLoading(false);
      return;
    }

    api.sharing
      .getPublicInfo(token)
      .then((data) => {
        setInfo(data);
        setLoading(false);
      })
      .catch((err) => {
        setError(err instanceof Error ? err.message : 'This link is expired or invalid.');
        setLoading(false);
      });
  }, [token]);

  const handleDownload = async () => {
    if (!token) return;
    setDownloading(true);
    try {
      const blob = await api.sharing.downloadPublic(token, password || null);
      const url = window.URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = info?.file_name || 'download';
      document.body.appendChild(a);
      a.click();
      window.URL.revokeObjectURL(url);
      document.body.removeChild(a);
      toast.success(`Downloading "${info?.file_name || 'file'}".`);
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Download failed. Please verify the password.');
    } finally {
      setDownloading(false);
    }
  };

  return (
    <div className="guest-wrapper">
      <div className="guest-theme-toggle" style={{ display: 'flex', gap: '0.45rem' }}>
        <SoundToggle />
        <ThemeToggle />
      </div>

      <motion.div
        variants={scaleInVariants}
        initial="initial"
        animate="animate"
        className="famdoc-card shared-layout"
      >
        {/* Header */}
        <div className="text-center mb-6 pb-4" style={{ borderBottom: '1px solid var(--border-subtle)' }}>
          <Link to="/" className="inline-flex items-center justify-center gap-2 mb-1 no-underline" onClick={() => playSound('nav')}>
            <img src="/img/logo.svg" alt="FamDoc Logo" style={{ width: '32px', height: '32px' }} />
            <span className="brand-wordmark" style={{ fontSize: '1.3rem' }}>
              Fam<span className="brand-wordmark-accent">Doc</span>
            </span>
          </Link>
          <p style={{ fontSize: '0.72rem', textTransform: 'uppercase', letterSpacing: '0.09em', color: 'var(--text-ink-muted)', marginTop: '0.15rem', fontWeight: 600 }}>
            Family Keepsake Vault
          </p>
        </div>

        <AnimatePresence mode="wait">
          {loading && (
            <motion.div key="loading" variants={fadeInVariants} initial="initial" animate="animate" exit="exit" className="empty-state" style={{ padding: '2rem 0' }}>
              <i className="fas fa-spinner fa-spin" style={{ fontSize: '1.6rem', color: 'var(--color-primary)' }} aria-hidden="true" />
              <p className="empty-state-text">Retrieving shared document details...</p>
            </motion.div>
          )}

          {!loading && error && (
            <motion.div key="error" variants={fadeInVariants} initial="initial" animate="animate" exit="exit" className="empty-state" style={{ padding: '1.5rem 0' }}>
              <AlertTriangle style={{ width: '2.5rem', height: '2.5rem', color: 'var(--warning-red)' }} aria-hidden="true" />
              <h3 className="empty-state-title">Shared Link Invalid</h3>
              <p className="empty-state-text">{error}</p>
              <Link to="/" className="btn btn-secondary btn-sm" style={{ marginTop: '0.5rem' }}>
                Go to FamDoc Homepage
              </Link>
            </motion.div>
          )}

          {!loading && !error && info && (
            <motion.div key="content" variants={fadeInVariants} initial="initial" animate="animate" exit="exit" style={{ display: 'flex', flexDirection: 'column', gap: '1rem' }}>
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: '0.85rem',
                  padding: '1rem',
                  borderRadius: 'var(--radius-lg)',
                  background: 'var(--surface-paper-tint)',
                  border: '1px solid var(--border-paper)',
                }}
              >
                <div className="icon-chip lg" aria-hidden="true">
                  <FileText className="w-5 h-5" />
                </div>
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ fontSize: '0.92rem', fontWeight: 700, color: 'var(--text-ink)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} title={info.file_name}>
                    {info.file_name}
                  </div>
                  <div style={{ fontSize: '0.76rem', color: 'var(--text-ink-muted)', marginTop: '0.18rem' }} className="tabular-nums">
                    {api.helpers.formatBytes(info.file_size)}
                  </div>
                </div>
              </div>

              {info.expires_at && (
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'center', gap: '0.4rem', fontSize: '0.78rem', color: 'var(--text-ink-muted)' }} className="tabular-nums">
                  <Clock className="w-3.5 h-3.5" aria-hidden="true" />
                  <span>Link expires on {api.helpers.formatDate(info.expires_at)}</span>
                </div>
              )}

              {info.has_password && (
                <div
                  style={{
                    padding: '1rem',
                    borderRadius: 'var(--radius-md)',
                    background: 'var(--warning-amber-light)',
                    border: '1px solid var(--warning-amber-border)',
                    display: 'flex',
                    flexDirection: 'column',
                    gap: '0.5rem',
                  }}
                >
                  <div style={{ display: 'flex', alignItems: 'center', gap: '0.45rem', fontSize: '0.82rem', fontWeight: 700, color: 'var(--warning-amber)' }}>
                    <Lock className="w-4 h-4" aria-hidden="true" />
                    <span>Password Protected</span>
                  </div>
                  <p style={{ fontSize: '0.78rem', color: 'var(--text-ink-muted)', margin: 0 }}>
                    Enter the password provided by the sender to unlock download.
                  </p>
                  <div className="password-input-wrapper">
                    <input
                      type={showPassword ? 'text' : 'password'}
                      value={password}
                      onChange={(e) => setPassword(e.target.value)}
                      placeholder="Enter access password"
                      aria-label="Share access password"
                      className="form-control"
                      style={{ background: 'var(--surface-card)' }}
                    />
                    <button
                      type="button"
                      className="password-toggle-btn"
                      aria-label="Toggle password visibility"
                      onClick={() => {
                        playSound('tap');
                        setShowPassword(!showPassword);
                      }}
                    >
                      {showPassword ? <EyeOff className="w-4 h-4" /> : <Eye className="w-4 h-4" />}
                    </button>
                  </div>
                </div>
              )}

              <motion.button
                type="button"
                whileTap={{ scale: 0.97 }}
                whileHover={{ y: -1 }}
                disabled={downloading || (info.has_password && !password)}
                onClick={handleDownload}
                className="btn btn-primary"
                style={{ width: '100%' }}
              >
                <Download className="w-4 h-4" aria-hidden="true" />
                <span>{downloading ? 'Preparing download...' : 'Download File'}</span>
              </motion.button>
            </motion.div>
          )}
        </AnimatePresence>
      </motion.div>
    </div>
  );
}
