import { useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { motion, AnimatePresence } from 'motion/react';
import { api } from '../../api/client';
import { useAuthStore } from '../../stores/useAuthStore';
import { ThemeToggle } from '../../components/common/ThemeToggle';
import { SoundToggle } from '../../components/common/SoundToggle';
import { GoogleSignInButton } from '../../components/auth/GoogleSignInButton';
import { playSound } from '../../lib/sound';
import { AlertCircle, Eye, EyeOff } from 'lucide-react';
import { scaleInVariants, easings } from '../../lib/motion';

export function JoinPage() {
  const [secretCode, setSecretCode] = useState('');
  const [username, setUsername] = useState('');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPasswordField, setShowPasswordField] = useState(false);
  const [showPassword, setShowPassword] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const setAuth = useAuthStore((s) => s.setAuth);
  const navigate = useNavigate();

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setLoading(true);

    try {
      const res = await api.auth.joinFamily(
        username.trim(),
        email.trim(),
        secretCode.trim(),
        showPasswordField && password ? password : undefined
      );
      playSound('success');
      setAuth(res.access_token, res.user, res.session_id);
      navigate('/dashboard');
    } catch (err: unknown) {
      playSound('error');
      const msg = err instanceof Error ? err.message : 'Failed to join family vault.';
      setError(msg);
      if (msg.toLowerCase().includes('existing account password')) {
        setShowPasswordField(true);
      }
    } finally {
      setLoading(false);
    }
  };

  const trimmedCode = secretCode.trim();
  const isExistingAccountError = Boolean(
    error &&
      (error.toLowerCase().includes('already has a famdoc account') ||
        error.toLowerCase().includes('already joined a family vault') ||
        error.toLowerCase().includes('already belongs to an active family vault') ||
        error.toLowerCase().includes('uses google sign-in'))
  );

  return (
    <div className="guest-wrapper">
      <div className="landing-ambient-glow" aria-hidden="true" />
      <div className="guest-theme-toggle" style={{ display: 'flex', gap: '0.45rem' }}>
        <SoundToggle />
        <ThemeToggle />
      </div>

      <motion.div
        id="auth-card"
        variants={scaleInVariants}
        initial="initial"
        animate="animate"
        className="famdoc-card auth-card"
      >
        <div className="auth-header">
          <Link to="/" className="auth-crest-container" title="Back to home" onClick={() => playSound('nav')}>
            <img src="/img/logo.svg" alt="FamDoc Crest" className="auth-crest-img" />
          </Link>
          <h1 className="auth-title">Join Family Vault</h1>
          <p className="auth-subtitle">
            Enter the 5-minute invite code from your organizer — no password needed for new members.
          </p>
        </div>

        <AnimatePresence>
          {error && (
            <motion.div
              id="error-alert"
              role="alert"
              className="famdoc-alert warning"
              initial={{ opacity: 0, y: -6 }}
              animate={{ opacity: 1, y: 0, x: [0, -4, 4, -3, 3, 0] }}
              exit={{ opacity: 0, y: -6 }}
              transition={{ duration: 0.32, ease: easings.easeInOut }}
            >
              <AlertCircle style={{ width: '1rem', height: '1rem', flexShrink: 0, marginTop: '0.15rem' }} />
              <div style={{ display: 'flex', flexDirection: 'column', gap: '0.45rem' }}>
                <div id="error-message">{error}</div>
                {isExistingAccountError && (
                  <div style={{ display: 'flex', gap: '0.85rem', flexWrap: 'wrap', fontSize: '0.82rem', fontWeight: 700 }}>
                    <Link to="/login" style={{ color: 'var(--color-primary)' }}>Go to Sign In &rarr;</Link>
                    <Link to="/forgot-password" style={{ color: 'var(--color-primary)' }}>Forgot / Set Password &rarr;</Link>
                  </div>
                )}
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        <form id="join-form" onSubmit={handleSubmit} autoComplete="off">
          <div className="form-group">
            <label htmlFor="secret-code" className="form-label">Family Secret Invite Code</label>
            <input
              id="secret-code"
              type="text"
              value={secretCode}
              onChange={(e) => setSecretCode(e.target.value.toUpperCase())}
              placeholder="e.g. FA10-H07N"
              autoComplete="one-time-code"
              required
              className="form-control tabular-nums"
              style={{ fontFamily: 'var(--font-mono)', letterSpacing: '0.16em', textTransform: 'uppercase', fontWeight: 700 }}
            />
          </div>

          <div className="form-group">
            <label htmlFor="username" className="form-label">Your Name / Display Name</label>
            <input
              id="username"
              type="text"
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder="e.g. Grandma Meera"
              autoComplete="off"
              required
              className="form-control"
            />
          </div>

          <div className="form-group" style={{ marginBottom: showPasswordField ? '1.1rem' : '1.25rem' }}>
            <label htmlFor="email" className="form-label">Email Address</label>
            <input
              id="email"
              type="email"
              value={email}
              onChange={(e) => {
                setEmail(e.target.value);
                if (showPasswordField) setShowPasswordField(false);
              }}
              placeholder="you@example.com"
              autoComplete="off"
              required
              className="form-control"
            />
          </div>

          <AnimatePresence>
            {showPasswordField && (
              <motion.div
                className="form-group"
                initial={{ opacity: 0, y: -6 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                style={{ marginBottom: '1.25rem' }}
              >
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '0.4rem' }}>
                  <label htmlFor="password" className="form-label" style={{ marginBottom: 0 }}>Existing Account Password</label>
                  <Link to="/forgot-password" style={{ fontSize: '0.78rem', color: 'var(--color-primary)', fontWeight: 600 }}>
                    Forgot Password?
                  </Link>
                </div>
                <div className="password-input-wrapper">
                  <input
                    id="password"
                    type={showPassword ? 'text' : 'password'}
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder="Enter your existing FamDoc password"
                    autoComplete="current-password"
                    required
                    className="form-control"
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
                <span style={{ fontSize: '0.74rem', color: 'var(--text-ink-muted)', marginTop: '0.3rem', display: 'block' }}>
                  Required only to verify ownership of an existing password-protected account.
                </span>
              </motion.div>
            )}
          </AnimatePresence>

          <motion.button
            type="submit"
            id="btn-submit"
            disabled={loading}
            className="btn btn-primary"
            whileHover={{ y: -1 }}
            whileTap={{ scale: 0.97 }}
            style={{ width: '100%' }}
          >
            <i className={loading ? 'fas fa-spinner fa-spin' : 'fas fa-key'} aria-hidden="true" />
            <span>{loading ? 'Joining Vault...' : showPasswordField ? 'Verify Password & Join' : 'Join Family Vault'}</span>
          </motion.button>
        </form>

        <div className="auth-divider">
          <span>or join with Google</span>
        </div>

        <GoogleSignInButton
          label="Join with Google"
          inviteCode={trimmedCode || undefined}
          disabled={!trimmedCode}
          onError={(msg) => {
            playSound('error');
            setError(msg);
          }}
        />
        {!trimmedCode && (
          <p style={{ fontSize: '0.74rem', color: 'var(--text-ink-muted)', textAlign: 'center', margin: '0.45rem 0 0' }}>
            Enter your family invite code above first to enable Join with Google.
          </p>
        )}

        <div className="auth-footer">
          <div>
            Already registered?{' '}
            <Link to="/login" onClick={() => playSound('nav')}>Sign In</Link>
          </div>
          <div>
            Need to create your own family vault?{' '}
            <Link to="/register" onClick={() => playSound('nav')}>Create a Vault</Link>
          </div>
        </div>
      </motion.div>
    </div>
  );
}
