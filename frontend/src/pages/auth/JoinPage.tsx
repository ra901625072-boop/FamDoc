import { useEffect, useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { motion, AnimatePresence } from 'motion/react';
import { useQueryClient } from '@tanstack/react-query';
import { api, ApiError } from '../../api/client';
import { useAuthStore } from '../../stores/useAuthStore';
import { ThemeToggle } from '../../components/common/ThemeToggle';
import { SoundToggle } from '../../components/common/SoundToggle';
import { GoogleSignInButton } from '../../components/auth/GoogleSignInButton';
import { playSound } from '../../lib/sound';
import { AlertCircle, CheckCircle2, Eye, EyeOff, MailCheck, RefreshCw } from 'lucide-react';
import { scaleInVariants, easings } from '../../lib/motion';

interface OtpChallenge {
  email: string;
  familyName: string;
  alreadyMember: boolean;
  hasPassword: boolean;
  hasGoogle: boolean;
  message: string;
}

export function JoinPage() {
  const [secretCode, setSecretCode] = useState('');
  const [username, setUsername] = useState('');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [showPasswordField, setShowPasswordField] = useState(false);
  const [showPassword, setShowPassword] = useState(false);
  const [otpChallenge, setOtpChallenge] = useState<OtpChallenge | null>(null);
  const [otpCode, setOtpCode] = useState('');
  const [infoMsg, setInfoMsg] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [resending, setResending] = useState(false);
  const [resendCooldown, setResendCooldown] = useState(0);

  const isAuthenticated = useAuthStore((s) => s.isAuthenticated);
  const authUser = useAuthStore((s) => s.user);
  const setAuth = useAuthStore((s) => s.setAuth);
  const setUser = useAuthStore((s) => s.setUser);
  const qc = useQueryClient();
  const navigate = useNavigate();

  useEffect(() => {
    if (resendCooldown <= 0) return;
    const t = setInterval(() => setResendCooldown((prev) => (prev > 1 ? prev - 1 : 0)), 1000);
    return () => clearInterval(t);
  }, [resendCooldown]);

  const handleAuthenticatedJoin = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setInfoMsg(null);
    setLoading(true);
    try {
      const res = await api.family.join(secretCode.trim());
      playSound('success');
      if (res.user) setUser(res.user);
      qc.clear();
      navigate('/dashboard');
    } catch (err: unknown) {
      playSound('error');
      setError(err instanceof Error ? err.message : 'Failed to join family vault.');
    } finally {
      setLoading(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setInfoMsg(null);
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
      qc.clear();
      navigate('/dashboard');
    } catch (err: unknown) {
      if (err instanceof ApiError && err.data && err.data.otp_required === true) {
        playSound('tap');
        setOtpChallenge({
          email: String(err.data.email || email.trim().toLowerCase()),
          familyName: String(err.data.family_name || 'the family vault'),
          alreadyMember: Boolean(err.data.already_member),
          hasPassword: Boolean(err.data.has_password),
          hasGoogle: Boolean(err.data.has_google),
          message: err.message,
        });
        setOtpCode('');
        setResendCooldown(30);
        setInfoMsg(err.message);
        setError(null);
        return;
      }
      playSound('error');
      const msg = err instanceof Error ? err.message : 'Failed to join family vault.';
      setError(msg);
    } finally {
      setLoading(false);
    }
  };

  const handleVerifyOtp = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!otpChallenge) return;
    setError(null);
    setInfoMsg(null);
    setLoading(true);

    try {
      const res = await api.auth.verifyJoinOtp(
        otpChallenge.email,
        secretCode.trim(),
        otpCode.trim()
      );
      playSound('success');
      setAuth(res.access_token, res.user, res.session_id);
      qc.clear();
      navigate('/dashboard');
    } catch (err: unknown) {
      playSound('error');
      setError(err instanceof Error ? err.message : 'Invalid or expired verification code.');
    } finally {
      setLoading(false);
    }
  };

  const handleResendOtp = async () => {
    if (!otpChallenge || resending || resendCooldown > 0) return;
    setError(null);
    setResending(true);
    try {
      const res = await api.auth.resendJoinOtp(otpChallenge.email, secretCode.trim());
      playSound('tap');
      setInfoMsg(res.message);
      setResendCooldown(30);
    } catch (err: unknown) {
      playSound('error');
      setError(err instanceof Error ? err.message : 'Could not resend verification code.');
    } finally {
      setResending(false);
    }
  };

  const trimmedCode = secretCode.trim();
  const isFamilyLimitError = Boolean(error && error.toLowerCase().includes('3 different families'));
  const familyCount = authUser?.families?.length ?? (authUser?.family_id ? 1 : 0);
  const maxFamilies = authUser?.max_families ?? 3;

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
          <h1 className="auth-title">
            {otpChallenge ? 'Verify Your Email' : isAuthenticated ? 'Join Another Family' : 'Join Family Vault'}
          </h1>
          <p className="auth-subtitle">
            {otpChallenge
              ? `Enter the 6-digit code sent to ${otpChallenge.email} — no password needed.`
              : isAuthenticated
              ? `Signed in as ${authUser?.email || 'your account'} (${familyCount}/${maxFamilies} families). Enter an invite code to join.`
              : 'Enter the 5-minute invite code from your organizer — no password needed.'}
          </p>
        </div>

        <AnimatePresence>
          {infoMsg && !error && (
            <motion.div
              role="status"
              className="famdoc-alert"
              initial={{ opacity: 0, y: -6 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -6 }}
            >
              <MailCheck style={{ width: '1rem', height: '1rem', flexShrink: 0, marginTop: '0.15rem', color: 'var(--color-primary)' }} />
              <div>{infoMsg}</div>
            </motion.div>
          )}
        </AnimatePresence>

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
                {isFamilyLimitError && (
                  <div style={{ display: 'flex', gap: '0.85rem', flexWrap: 'wrap', fontSize: '0.82rem', fontWeight: 700 }}>
                    <Link to={isAuthenticated ? '/family' : '/login'} style={{ color: 'var(--color-primary)' }}>
                      {isAuthenticated ? 'Manage Your Families →' : 'Sign In to Manage Families →'}
                    </Link>
                  </div>
                )}
              </div>
            </motion.div>
          )}
        </AnimatePresence>

        {isAuthenticated && !otpChallenge ? (
          <form id="join-auth-form" onSubmit={handleAuthenticatedJoin} autoComplete="off">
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

            <motion.button
              type="submit"
              id="btn-submit"
              disabled={loading || !trimmedCode}
              className="btn btn-primary"
              whileHover={{ y: -1 }}
              whileTap={{ scale: 0.97 }}
              style={{ width: '100%' }}
            >
              <i className={loading ? 'fas fa-spinner fa-spin' : 'fas fa-key'} aria-hidden="true" />
              <span>{loading ? 'Joining Family...' : 'Join Family Vault'}</span>
            </motion.button>

            <div className="auth-footer">
              <div>
                <Link to="/family" onClick={() => playSound('nav')}>Back to Family Group</Link>
                {' · '}
                <Link to="/dashboard" onClick={() => playSound('nav')}>Dashboard</Link>
              </div>
            </div>
          </form>
        ) : otpChallenge ? (
          <form id="join-otp-form" onSubmit={handleVerifyOtp} autoComplete="off">
            <div
              style={{
                padding: '0.75rem 0.95rem',
                borderRadius: 'var(--radius-md)',
                background: 'var(--surface-paper-tint)',
                border: '1px solid var(--border-paper)',
                fontSize: '0.84rem',
                color: 'var(--text-ink-muted)',
                marginBottom: '1rem',
                display: 'flex',
                alignItems: 'center',
                gap: '0.55rem',
              }}
            >
              <CheckCircle2 style={{ width: '1rem', height: '1rem', color: 'var(--color-primary)', flexShrink: 0 }} />
              <span>
                Joining <strong style={{ color: 'var(--text-ink)' }}>{otpChallenge.familyName}</strong> as{' '}
                <strong style={{ color: 'var(--text-ink)' }}>{otpChallenge.email}</strong>
              </span>
            </div>

            <div className="form-group">
              <label htmlFor="otp-code" className="form-label">6-Digit Verification Code</label>
              <input
                id="otp-code"
                type="text"
                inputMode="numeric"
                maxLength={6}
                pattern="\d{6}"
                value={otpCode}
                onChange={(e) => setOtpCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
                placeholder="000000"
                autoComplete="one-time-code"
                autoFocus
                required
                className="form-control tabular-nums"
                style={{
                  fontFamily: 'var(--font-mono)',
                  letterSpacing: '0.45em',
                  textAlign: 'center',
                  fontSize: '1.35rem',
                  fontWeight: 700,
                }}
              />
            </div>

            <motion.button
              type="submit"
              id="btn-verify-join-otp"
              disabled={loading || otpCode.length !== 6}
              className="btn btn-primary"
              whileHover={{ y: -1 }}
              whileTap={{ scale: 0.97 }}
              style={{ width: '100%' }}
            >
              <i className={loading ? 'fas fa-spinner fa-spin' : 'fas fa-check'} aria-hidden="true" />
              <span>
                {loading
                  ? 'Verifying...'
                  : otpChallenge.alreadyMember
                  ? `Verify & Open ${otpChallenge.familyName}`
                  : `Verify & Join ${otpChallenge.familyName}`}
              </span>
            </motion.button>

            <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginTop: '0.9rem', fontSize: '0.82rem', gap: '0.5rem', flexWrap: 'wrap' }}>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={handleResendOtp}
                disabled={resending || resendCooldown > 0}
              >
                <RefreshCw style={{ width: '0.8rem', height: '0.8rem' }} className={resending ? 'fa-spin' : ''} />
                <span>{resendCooldown > 0 ? `Resend in ${resendCooldown}s` : 'Resend Code'}</span>
              </button>

              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => {
                  setOtpChallenge(null);
                  setOtpCode('');
                  setInfoMsg(null);
                  setError(null);
                }}
              >
                Change Email / Code
              </button>
            </div>

            {otpChallenge.hasPassword && (
              <div style={{ textAlign: 'center', marginTop: '0.95rem', fontSize: '0.8rem' }}>
                <button
                  type="button"
                  style={{
                    background: 'none',
                    border: 'none',
                    color: 'var(--color-primary)',
                    fontWeight: 600,
                    cursor: 'pointer',
                    textDecoration: 'underline',
                  }}
                  onClick={() => {
                    setOtpChallenge(null);
                    setOtpCode('');
                    setInfoMsg(null);
                    setError(null);
                    setShowPasswordField(true);
                  }}
                >
                  Use my existing password instead
                </button>
              </div>
            )}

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
          </form>
        ) : (
          <>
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
                <span style={{ fontSize: '0.73rem', color: 'var(--text-ink-muted)', marginTop: '0.28rem', display: 'block' }}>
                  Existing accounts join with a quick 6-digit email code — no password needed. Limit: 3 families per account.
                </span>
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
                      <label htmlFor="password" className="form-label" style={{ marginBottom: 0 }}>Existing Account Password (Optional)</label>
                      <button
                        type="button"
                        style={{ background: 'none', border: 'none', fontSize: '0.76rem', color: 'var(--color-primary)', fontWeight: 600, cursor: 'pointer' }}
                        onClick={() => {
                          setShowPasswordField(false);
                          setPassword('');
                        }}
                      >
                        Use Email Code Instead
                      </button>
                    </div>
                    <div className="password-input-wrapper">
                      <input
                        id="password"
                        type={showPassword ? 'text' : 'password'}
                        value={password}
                        onChange={(e) => setPassword(e.target.value)}
                        placeholder="Enter your existing FamDoc password"
                        autoComplete="current-password"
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
                <span>{loading ? 'Checking Invite...' : showPasswordField && password ? 'Verify Password & Join' : 'Join Family Vault'}</span>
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
          </>
        )}
      </motion.div>
    </div>
  );
}
