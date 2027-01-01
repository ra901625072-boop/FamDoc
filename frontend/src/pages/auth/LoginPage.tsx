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

export function LoginPage() {
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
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
      const res = await api.auth.login(email, password);
      playSound('success');
      setAuth(res.access_token, res.user, res.session_id);
      navigate('/dashboard');
    } catch (err: unknown) {
      playSound('error');
      const msg = err instanceof Error ? err.message : 'Invalid login credentials.';
      setError(msg);
    } finally {
      setLoading(false);
    }
  };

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
          <h1 className="auth-title">Welcome Back</h1>
          <p className="auth-subtitle">Sign in to your family keepsake vault</p>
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
              <div id="error-message">{error}</div>
            </motion.div>
          )}
        </AnimatePresence>

        <form id="login-form" onSubmit={handleSubmit}>
          <div className="form-group">
            <label htmlFor="email" className="form-label">Email Address</label>
            <input
              id="email"
              type="email"
              autoComplete="email"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              placeholder="you@example.com"
              required
              className="form-control"
            />
          </div>

          <div className="form-group" style={{ marginBottom: '1.35rem' }}>
            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '0.4rem' }}>
              <label htmlFor="password" className="form-label" style={{ marginBottom: 0 }}>Password</label>
              <Link to="/forgot-password" style={{ fontSize: '0.78rem', color: 'var(--color-primary)', fontWeight: 600 }} onClick={() => playSound('nav')}>
                Forgot Password?
              </Link>
            </div>
            <div className="password-input-wrapper">
              <input
                id="password"
                type={showPassword ? 'text' : 'password'}
                autoComplete="current-password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="Enter your password"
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
          </div>

          <motion.button
            type="submit"
            id="btn-submit"
            disabled={loading}
            className="btn btn-primary"
            whileHover={{ y: -1 }}
            whileTap={{ scale: 0.97 }}
            style={{ width: '100%' }}
          >
            <i className={loading ? 'fas fa-spinner fa-spin' : 'fas fa-sign-in-alt'} aria-hidden="true" />
            <span>{loading ? 'Signing in...' : 'Enter Vault'}</span>
          </motion.button>
        </form>

        <div className="auth-footer">
          <div>
            New to FamDoc?{' '}
            <Link to="/register" onClick={() => playSound('nav')}>Create a Vault</Link>
          </div>
          <div>
            Have an invite code?{' '}
            <Link to="/join" style={{ color: 'var(--brand-accent)' }} onClick={() => playSound('nav')}>
              Join Family Vault
            </Link>
          </div>
        </div>

        <div className="auth-divider">
          <span>or continue with</span>
        </div>

        <GoogleSignInButton
          label="Continue with Google"
          onError={(msg) => {
            playSound('error');
            setError(msg);
          }}
        />
      </motion.div>
    </div>
  );
}
