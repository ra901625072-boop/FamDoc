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

function getStrength(pw: string) {
  if (!pw) return { score: 0, label: '', color: 'var(--surface-paper-hover)' };
  let score = 0;
  if (pw.length >= 8) score++;
  if (/[A-Z]/.test(pw)) score++;
  if (/\d/.test(pw)) score++;
  if (/[^A-Za-z0-9]/.test(pw) || pw.length >= 12) score++;
  if (score <= 1) return { score: 1, label: 'Weak', color: 'var(--warning-red)' };
  if (score === 2) return { score: 2, label: 'Fair', color: 'var(--warning-amber-fill)' };
  if (score === 3) return { score: 3, label: 'Good', color: 'var(--info-sky)' };
  return { score: 4, label: 'Strong', color: 'var(--success-sage)' };
}

export function RegisterPage() {
  const [username, setUsername] = useState('');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const setAuth = useAuthStore((s) => s.setAuth);
  const navigate = useNavigate();

  const strength = getStrength(password);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setLoading(true);

    try {
      const res = await api.auth.register(username, email, password);
      if (res.access_token) {
        setAuth(res.access_token, res.user, res.session_id);
      } else {
        const loginRes = await api.auth.login(email, password);
        setAuth(loginRes.access_token, loginRes.user, loginRes.session_id);
      }
      playSound('success');
      navigate('/dashboard');
    } catch (err: unknown) {
      playSound('error');
      const msg = err instanceof Error ? err.message : 'Registration failed.';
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
          <h1 className="auth-title">Create Family Vault</h1>
          <p className="auth-subtitle">Set up a secure shared cloud space for your household</p>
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

        <form id="register-form" onSubmit={handleSubmit}>
          <div className="form-group">
            <label htmlFor="username" className="form-label">Your Name / Username</label>
            <input
              id="username"
              type="text"
              autoComplete="username"
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder="e.g. rajput_admin"
              required
              className="form-control"
            />
          </div>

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
            <label htmlFor="password" className="form-label">Master Vault Password</label>
            <div className="password-input-wrapper">
              <input
                id="password"
                type={showPassword ? 'text' : 'password'}
                autoComplete="new-password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="Min. 8 chars with 1 uppercase & 1 number"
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
            {password ? (
              <div className="password-strength-meter" aria-live="polite">
                <div className="password-strength-bars">
                  {[1, 2, 3, 4].map((step) => (
                    <span
                      key={step}
                      className="password-strength-bar"
                      style={{ backgroundColor: strength.score >= step ? strength.color : undefined }}
                    />
                  ))}
                </div>
                <div className="password-strength-meta">
                  <span>Strength: <strong style={{ color: strength.color }}>{strength.label}</strong></span>
                  <span>8+ chars &bull; A–Z &bull; 0–9</span>
                </div>
              </div>
            ) : (
              <span style={{ fontSize: '0.75rem', color: 'var(--text-ink-muted)', marginTop: '0.35rem', display: 'block' }}>
                Minimum 8 characters with an uppercase letter and a number.
              </span>
            )}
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
            <i className={loading ? 'fas fa-spinner fa-spin' : 'fas fa-plus-circle'} aria-hidden="true" />
            <span>{loading ? 'Initializing Vault...' : 'Create Family Vault'}</span>
          </motion.button>
        </form>

        <div className="auth-footer">
          <div>
            Already have a vault?{' '}
            <Link to="/login" onClick={() => playSound('nav')}>Sign In</Link>
          </div>
          <div>
            Joining an existing family?{' '}
            <Link to="/join" style={{ color: 'var(--brand-accent)' }} onClick={() => playSound('nav')}>
              Enter Invite Code
            </Link>
          </div>
        </div>

        <div className="auth-divider">
          <span>or register with</span>
        </div>

        <GoogleSignInButton
          label="Sign up with Google"
          onError={(msg) => {
            playSound('error');
            setError(msg);
          }}
        />
      </motion.div>
    </div>
  );
}
