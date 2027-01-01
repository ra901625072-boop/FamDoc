import { useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { motion, AnimatePresence } from 'motion/react';
import { api } from '../../api/client';
import { ThemeToggle } from '../../components/common/ThemeToggle';
import { SoundToggle } from '../../components/common/SoundToggle';
import { playSound } from '../../lib/sound';
import { AlertCircle, CheckCircle, Eye, EyeOff } from 'lucide-react';
import { scaleInVariants, fadeInVariants, tactilePress } from '../../lib/motion';

export function ForgotPasswordPage() {
  const [stage, setStage] = useState<1 | 2 | 3>(1);
  const [email, setEmail] = useState('');
  const [otpCode, setOtpCode] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [showPassword, setShowPassword] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [success, setSuccess] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const navigate = useNavigate();

  const handleStage1 = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setLoading(true);
    try {
      await api.auth.requestPasswordReset(email);
      playSound('success');
      setSuccess('Verification code sent to your email.');
      setStage(2);
    } catch (err: unknown) {
      playSound('error');
      setError(err instanceof Error ? err.message : 'Failed to send verification code.');
    } finally {
      setLoading(false);
    }
  };

  const handleStage2 = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setLoading(true);
    try {
      await api.auth.verifyResetOTP(email, otpCode);
      playSound('success');
      setSuccess('Code verified successfully.');
      setStage(3);
    } catch (err: unknown) {
      playSound('error');
      setError(err instanceof Error ? err.message : 'Invalid verification code.');
    } finally {
      setLoading(false);
    }
  };

  const handleStage3 = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setLoading(true);
    try {
      await api.auth.confirmPasswordReset(email, otpCode, newPassword);
      playSound('success');
      setSuccess('Password updated! Redirecting to sign in...');
      setTimeout(() => navigate('/login'), 1500);
    } catch (err: unknown) {
      playSound('error');
      setError(err instanceof Error ? err.message : 'Failed to reset password.');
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
        className="famdoc-card auth-card"
        variants={scaleInVariants}
        initial="initial"
        animate="animate"
        exit="exit"
      >
        <div className="auth-header">
          <Link to="/" className="auth-crest-container" title="Back to home" onClick={() => playSound('nav')}>
            <img src="/img/logo.svg" alt="FamDoc Crest" className="auth-crest-img" />
          </Link>
          <h1 className="auth-title">Reset Vault Password</h1>
          <p className="auth-subtitle">
            Step {stage} of 3: {stage === 1 ? 'Enter your email' : stage === 2 ? 'Verify reset code' : 'Set a new password'}
          </p>
          <div className="auth-stepper" role="progressbar" aria-valuenow={stage} aria-valuemin={1} aria-valuemax={3}>
            {[1, 2, 3].map((step) => (
              <span
                key={step}
                className={`auth-step-dot ${stage === step ? 'is-active' : stage > step ? 'is-complete' : ''}`}
              />
            ))}
          </div>
        </div>

        <AnimatePresence>
          {error && (
            <motion.div
              id="error-alert"
              role="alert"
              className="famdoc-alert warning"
              initial={{ opacity: 0, y: -6 }}
              animate={{ opacity: 1, y: 0, x: [0, -3, 3, -2, 2, 0] }}
              exit={{ opacity: 0, y: -6 }}
              transition={{ duration: 0.3 }}
            >
              <AlertCircle style={{ width: '1rem', height: '1rem', flexShrink: 0, marginTop: '0.15rem' }} />
              <div id="error-message">{error}</div>
            </motion.div>
          )}

          {success && (
            <motion.div
              role="status"
              className="famdoc-alert success"
              initial={{ opacity: 0, y: -6 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -6 }}
              transition={{ duration: 0.24 }}
            >
              <CheckCircle style={{ width: '1rem', height: '1rem', flexShrink: 0, marginTop: '0.15rem' }} />
              <div>{success}</div>
            </motion.div>
          )}
        </AnimatePresence>

        <AnimatePresence mode="wait">
          {stage === 1 && (
            <motion.form key="stage1" variants={fadeInVariants} initial="initial" animate="animate" exit="exit" onSubmit={handleStage1}>
              <div className="form-group">
                <label htmlFor="reset-email" className="form-label">Email Address</label>
                <input
                  id="reset-email"
                  type="email"
                  autoComplete="email"
                  value={email}
                  onChange={(e) => setEmail(e.target.value)}
                  placeholder="you@example.com"
                  required
                  className="form-control"
                />
              </div>
              <motion.button type="submit" id="btn-submit" disabled={loading} className="btn btn-primary" style={{ width: '100%' }} {...tactilePress}>
                <span>{loading ? 'Sending Code...' : 'Send Verification Code'}</span>
              </motion.button>
            </motion.form>
          )}

          {stage === 2 && (
            <motion.form key="stage2" variants={fadeInVariants} initial="initial" animate="animate" exit="exit" onSubmit={handleStage2}>
              <div className="form-group">
                <label htmlFor="otp" className="form-label">6-Digit Reset Code</label>
                <input
                  id="otp"
                  type="text"
                  inputMode="numeric"
                  autoComplete="one-time-code"
                  value={otpCode}
                  onChange={(e) => setOtpCode(e.target.value)}
                  placeholder="123456"
                  required
                  className="form-control tabular-nums"
                  style={{ fontFamily: 'var(--font-mono)', letterSpacing: '0.28em', textAlign: 'center', fontSize: '1.2rem', fontWeight: 700 }}
                />
              </div>
              <motion.button type="submit" disabled={loading} className="btn btn-primary" style={{ width: '100%' }} {...tactilePress}>
                <span>{loading ? 'Verifying...' : 'Verify Code'}</span>
              </motion.button>
            </motion.form>
          )}

          {stage === 3 && (
            <motion.form key="stage3" variants={fadeInVariants} initial="initial" animate="animate" exit="exit" onSubmit={handleStage3}>
              <div className="form-group">
                <label htmlFor="new-password" className="form-label">New Password</label>
                <div className="password-input-wrapper">
                  <input
                    id="new-password"
                    type={showPassword ? 'text' : 'password'}
                    autoComplete="new-password"
                    value={newPassword}
                    onChange={(e) => setNewPassword(e.target.value)}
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
              </div>
              <motion.button type="submit" disabled={loading} className="btn btn-primary" style={{ width: '100%' }} {...tactilePress}>
                <span>{loading ? 'Updating Password...' : 'Save New Password'}</span>
              </motion.button>
            </motion.form>
          )}
        </AnimatePresence>

        <div className="auth-footer">
          <div>
            Remembered your password?{' '}
            <Link to="/login" onClick={() => playSound('nav')}>Back to Sign In</Link>
          </div>
        </div>
      </motion.div>
    </div>
  );
}
