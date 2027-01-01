import { useState, useEffect } from 'react';
import { useSearchParams } from 'react-router-dom';
import { useCurrentUser, useFamilyDetails, useRegenerateSecretCode, useUpdateFamilyDetails } from '../api/hooks';
import { api } from '../api/client';
import { useAuthStore } from '../stores/useAuthStore';
import { toast } from '../stores/useToastStore';
import { playSound } from '../lib/sound';

function evaluatePasswordStrength(pw: string) {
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

export function ProfilePage() {
  const [searchParams] = useSearchParams();
  const { data: user } = useCurrentUser();
  const { data: family } = useFamilyDetails();
  const regenCodeMut = useRegenerateSecretCode();
  const updateFamilyMut = useUpdateFamilyDetails();
  const setUser = useAuthStore((s) => s.setUser);

  const [username, setUsername] = useState('');
  const [currentPassword, setCurrentPassword] = useState('');
  const [newPassword, setNewPassword] = useState('');
  const [confirmPassword, setConfirmPassword] = useState('');
  const [showCurrentPw, setShowCurrentPw] = useState(false);
  const [showNewPw, setShowNewPw] = useState(false);

  const [familyName, setFamilyName] = useState('');
  const [maxMembers, setMaxMembers] = useState(10);
  const [savingFamily, setSavingFamily] = useState(false);

  const [localSecretCode, setLocalSecretCode] = useState<string | null>(null);
  const [expiresAt, setExpiresAt] = useState<string | null>(null);
  const [timeLeft, setTimeLeft] = useState<number | null>(null);

  const [savingProfile, setSavingProfile] = useState(false);
  const [copiedCode, setCopiedCode] = useState(false);

  const authUser = useAuthStore((s) => s.user);
  const effectiveUser = user || authUser;
  const isAdmin = effectiveUser?.role === 'admin';
  const activeFamilyId = family?.id ? String(family.id) : (effectiveUser?.family_id ? String(effectiveUser.family_id) : null);
  const effectiveCode = localSecretCode || family?.secret_code || '';
  const pwStrength = evaluatePasswordStrength(newPassword);

  useEffect(() => {
    if (effectiveUser?.username) setUsername(effectiveUser.username);
  }, [effectiveUser]);

  useEffect(() => {
    if (!activeFamilyId) {
      setLocalSecretCode(null);
      setExpiresAt(null);
      return;
    }
    setLocalSecretCode(localStorage.getItem(`famdoc_family_secret_code_${activeFamilyId}`));
    if (family) {
      setFamilyName(family.name);
      setMaxMembers(family.max_members);
      if (family.expires_at) {
        setExpiresAt(family.expires_at);
        localStorage.setItem(`famdoc_family_code_expires_at_${activeFamilyId}`, family.expires_at);
      } else {
        setExpiresAt(localStorage.getItem(`famdoc_family_code_expires_at_${activeFamilyId}`));
      }
    } else {
      setExpiresAt(localStorage.getItem(`famdoc_family_code_expires_at_${activeFamilyId}`));
    }
  }, [family, activeFamilyId]);

  useEffect(() => {
    if (!expiresAt) {
      setTimeLeft(null);
      return;
    }

    const calcRemaining = () => {
      const diff = Math.floor((new Date(expiresAt).getTime() - Date.now()) / 1000);
      setTimeLeft(diff > 0 ? diff : 0);
    };

    calcRemaining();
    const timer = setInterval(calcRemaining, 1000);
    return () => clearInterval(timer);
  }, [expiresAt]);

  useEffect(() => {
    const handleCodeUpdate = (e: Event) => {
      const custom = e as CustomEvent<{ family_id?: string; secret_code: string; expires_at?: string } | string>;
      if (custom.detail && typeof custom.detail === 'object') {
        if (custom.detail.family_id && activeFamilyId && custom.detail.family_id !== activeFamilyId) {
          return;
        }
        setLocalSecretCode(custom.detail.secret_code);
        if (custom.detail.expires_at) {
          setExpiresAt(custom.detail.expires_at);
          if (activeFamilyId) {
            localStorage.setItem(`famdoc_family_code_expires_at_${activeFamilyId}`, custom.detail.expires_at);
          }
        }
      }
    };
    window.addEventListener('famdoc:secret-code-updated', handleCodeUpdate);
    return () => window.removeEventListener('famdoc:secret-code-updated', handleCodeUpdate);
  }, [activeFamilyId]);

  useEffect(() => {
    if (searchParams.get('invite') === 'true') {
      document.getElementById('ticket-reveal-container')?.scrollIntoView({ behavior: 'smooth' });
    }
  }, [searchParams]);

  const handleUpdateProfile = async (e: React.FormEvent) => {
    e.preventDefault();
    if (newPassword && newPassword !== confirmPassword) {
      toast.error('New passwords do not match.');
      return;
    }

    setSavingProfile(true);
    try {
      const payload: { username?: string; password?: string; current_password?: string } = {};
      if (username !== user?.username) payload.username = username;
      if (newPassword) {
        payload.password = newPassword;
        if (effectiveUser?.has_password !== false && currentPassword) {
          payload.current_password = currentPassword;
        }
      }

      const updated = await api.auth.updateProfile(payload);
      setUser(updated);
      setCurrentPassword('');
      setNewPassword('');
      setConfirmPassword('');
      toast.success('Profile updated successfully.');
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to update profile.');
    } finally {
      setSavingProfile(false);
    }
  };

  const handleSaveFamilyDetails = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmedName = familyName.trim();
    if (!trimmedName || trimmedName.length < 2) {
      toast.error('Family name must be at least 2 characters long.');
      return;
    }
    if (maxMembers < 2 || maxMembers > 20) {
      toast.error('Members capacity must be between 2 and 20.');
      return;
    }

    setSavingFamily(true);
    try {
      await updateFamilyMut.mutateAsync({ name: trimmedName, maxMembers });
      toast.success('Family vault settings saved.');
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to save family settings.');
    } finally {
      setSavingFamily(false);
    }
  };

  const handleCopyCode = () => {
    if (!effectiveCode) {
      toast.warning('Please generate an invitation code first.');
      return;
    }
    if (timeLeft === 0) {
      toast.warning('This invitation code has expired. Generate a fresh 5-minute code.');
      return;
    }
    navigator.clipboard.writeText(effectiveCode);
    setCopiedCode(true);
    toast.success('Invitation code copied.', { sound: 'copy' });
    setTimeout(() => setCopiedCode(false), 2000);
  };

  const handleRegenerateCode = async () => {
    const trimmedName = familyName.trim() || family?.name || 'Family Vault';
    const effectiveMax = maxMembers || family?.max_members || 10;

    try {
      const res = await regenCodeMut.mutateAsync({ name: trimmedName, maxMembers: effectiveMax });
      if (res && res.secret_code) {
        const fid = res.family_id || activeFamilyId;
        const exp = res.expires_at || new Date(Date.now() + 5 * 60 * 1000).toISOString();
        if (fid) {
          localStorage.setItem(`famdoc_family_secret_code_${fid}`, res.secret_code);
          localStorage.setItem(`famdoc_family_code_expires_at_${fid}`, exp);
        }
        setLocalSecretCode(res.secret_code);
        setExpiresAt(exp);
        toast.success(`New 5-minute code generated: ${res.secret_code}`);
      }
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to generate code.');
    }
  };

  const cleanLetters = (familyName.replace(/[^a-zA-Z]/g, '').slice(0, 2) || 'FD').toUpperCase();
  const namePrefix = cleanLetters.length === 1 ? `${cleanLetters}X` : cleanLetters;
  const numPrefix = String(maxMembers).padStart(2, '0').slice(-2);
  const codePreviewPrefix = `${namePrefix}${numPrefix}`;

  const renderCodeStatusBadge = () => {
    if (!effectiveCode || timeLeft === null) return null;
    if (timeLeft === 0) {
      return (
        <span className="status-badge-error">
          <i className="fas fa-exclamation-circle" aria-hidden="true" />
          Expired (5-min limit)
        </span>
      );
    }
    if (timeLeft > 305) {
      return (
        <span className="status-badge-active" title="Active standard code. Regenerate for a disposable 5-minute pass.">
          <i className="fas fa-shield-alt" aria-hidden="true" />
          Standard Access Code
        </span>
      );
    }
    const formattedCountdown =
      timeLeft >= 60
        ? `${Math.floor(timeLeft / 60)}:${String(timeLeft % 60).padStart(2, '0')}`
        : `${timeLeft}s`;
    return (
      <span className={`${timeLeft <= 30 ? 'status-badge-warning' : 'status-badge-active'} tabular-nums`}>
        <i className="fas fa-stopwatch" aria-hidden="true" />
        {timeLeft <= 30 ? `Expiring in ${timeLeft}s` : `Valid for ${formattedCountdown}`}
      </span>
    );
  };

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '1.25rem' }}>
      <div className="content-header" style={{ marginBottom: 0 }}>
        <div>
          <h1 className="page-title">Profile &amp; Security</h1>
          <p className="page-subtitle">Manage your account credentials and family vault invitation pass.</p>
        </div>
      </div>

      <div className="profile-grid">
        {/* Card 1: Account Details */}
        <section className="famdoc-card">
          <div className="famdoc-card-header">
            <h2 className="famdoc-card-title" style={{ fontSize: '1.15rem', display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
              <i className="fas fa-user-circle" style={{ color: 'var(--color-primary)' }} aria-hidden="true" />
              <span>Account Details</span>
            </h2>
          </div>

          <form id="profile-form" onSubmit={handleUpdateProfile}>
            <div className="form-group">
              <label htmlFor="profile-email" className="form-label">Email Address</label>
              <input
                type="email"
                id="profile-email"
                className="form-control"
                value={user?.email || ''}
                disabled
                style={{ opacity: 0.7, cursor: 'not-allowed' }}
              />
            </div>

            <div className="form-group">
              <label htmlFor="profile-username" className="form-label">Username</label>
              <input
                type="text"
                id="profile-username"
                className="form-control"
                placeholder="Choose a username"
                required
                minLength={3}
                maxLength={20}
                value={username}
                onChange={(e) => setUsername(e.target.value)}
              />
            </div>

            {effectiveUser?.has_password === false ? (
              <div className="famdoc-alert" style={{ fontSize: '0.82rem', padding: '0.75rem 0.95rem' }}>
                <i className="fas fa-info-circle" style={{ color: 'var(--color-primary)', marginTop: '0.15rem' }} aria-hidden="true" />
                <span>
                  No password is set yet. Setting one is optional — it lets you sign in with email &amp; password alongside Google Sign-In.
                </span>
              </div>
            ) : (
              <div className="form-group">
                <label htmlFor="profile-password" className="form-label">Current Password (Optional)</label>
                <div className="password-input-wrapper">
                  <input
                    type={showCurrentPw ? 'text' : 'password'}
                    id="profile-password"
                    className="form-control"
                    placeholder="Enter current password"
                    value={currentPassword}
                    onChange={(e) => setCurrentPassword(e.target.value)}
                  />
                  <button
                    type="button"
                    className="password-toggle-btn"
                    aria-label="Toggle current password visibility"
                    onClick={() => {
                      playSound('tap');
                      setShowCurrentPw(!showCurrentPw);
                    }}
                  >
                    <i className={`fas ${showCurrentPw ? 'fa-eye-slash' : 'fa-eye'}`} aria-hidden="true" />
                  </button>
                </div>
              </div>
            )}

            <div className="form-group">
              <label htmlFor="profile-new-password" className="form-label">
                {effectiveUser?.has_password === false ? 'Set Password (Optional)' : 'New Password'}
              </label>
              <div className="password-input-wrapper">
                <input
                  type={showNewPw ? 'text' : 'password'}
                  id="profile-new-password"
                  className="form-control"
                  placeholder="Min. 8 chars, 1 uppercase, 1 number"
                  minLength={8}
                  value={newPassword}
                  onChange={(e) => setNewPassword(e.target.value)}
                />
                <button
                  type="button"
                  className="password-toggle-btn"
                  aria-label="Toggle new password visibility"
                  onClick={() => {
                    playSound('tap');
                    setShowNewPw(!showNewPw);
                  }}
                >
                  <i className={`fas ${showNewPw ? 'fa-eye-slash' : 'fa-eye'}`} aria-hidden="true" />
                </button>
              </div>
              {newPassword && (
                <div className="password-strength-meter" aria-live="polite">
                  <div className="password-strength-bars">
                    {[1, 2, 3, 4].map((step) => (
                      <span
                        key={step}
                        className="password-strength-bar"
                        style={{
                          backgroundColor: pwStrength.score >= step ? pwStrength.color : undefined,
                        }}
                      />
                    ))}
                  </div>
                  <div className="password-strength-meta">
                    <span>Strength: <strong style={{ color: pwStrength.color }}>{pwStrength.label}</strong></span>
                    <span>8+ chars &bull; A–Z &bull; 0–9</span>
                  </div>
                </div>
              )}
            </div>

            {newPassword && (
              <div className="form-group">
                <label htmlFor="profile-confirm-password" className="form-label">Confirm New Password</label>
                <input
                  type={showNewPw ? 'text' : 'password'}
                  id="profile-confirm-password"
                  className="form-control"
                  placeholder="Re-enter your new password"
                  minLength={8}
                  required
                  value={confirmPassword}
                  onChange={(e) => setConfirmPassword(e.target.value)}
                />
              </div>
            )}

            <button
              type="submit"
              id="btn-save-profile"
              className="btn btn-primary"
              disabled={savingProfile}
              style={{ width: '100%' }}
            >
              <i className={`fas ${savingProfile ? 'fa-spinner fa-spin' : 'fa-save'}`} aria-hidden="true" />
              <span>{savingProfile ? 'Saving...' : 'Save Profile Details'}</span>
            </button>
          </form>
        </section>

        {/* Card 2: Family Vault Details */}
        <section className="famdoc-card">
          <div className="famdoc-card-header">
            <h2 className="famdoc-card-title" style={{ fontSize: '1.15rem', display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
              <i className="fas fa-home" style={{ color: 'var(--color-primary)' }} aria-hidden="true" />
              <span>Family Vault Details</span>
            </h2>
            <p style={{ margin: '0.25rem 0 0', fontSize: '0.82rem', color: 'var(--text-ink-muted)' }}>
              Configure vault identity and manage 5-minute ephemeral invite passes.
            </p>
          </div>

          {isAdmin ? (
            <div>
              <form onSubmit={handleSaveFamilyDetails}>
                <div className="form-group">
                  <label htmlFor="family-name" className="form-label" style={{ display: 'flex', justifyContent: 'space-between', gap: '0.5rem', flexWrap: 'wrap' }}>
                    <span>Vault Name</span>
                    <span style={{ fontSize: '0.73rem', color: 'var(--text-ink-muted)', fontWeight: 500 }}>First 2 letters form prefix</span>
                  </label>
                  <input
                    type="text"
                    id="family-name"
                    className="form-control"
                    value={familyName}
                    onChange={(e) => setFamilyName(e.target.value)}
                    placeholder="e.g. Rajput Kanuji"
                    required
                    minLength={2}
                    maxLength={40}
                  />
                </div>

                <div className="form-group">
                  <label htmlFor="family-max-members" className="form-label" style={{ display: 'flex', justifyContent: 'space-between', gap: '0.5rem', flexWrap: 'wrap' }}>
                    <span>Member Capacity</span>
                    <span style={{ fontSize: '0.73rem', color: 'var(--text-ink-muted)', fontWeight: 500 }}>2–20 household members</span>
                  </label>
                  <input
                    type="number"
                    id="family-max-members"
                    className="form-control tabular-nums"
                    value={maxMembers}
                    onChange={(e) => setMaxMembers(Math.max(2, Math.min(20, parseInt(e.target.value, 10) || 2)))}
                    min={2}
                    max={20}
                    required
                  />
                  <div style={{ fontSize: '0.78rem', color: 'var(--text-ink-muted)', marginTop: '0.4rem', display: 'flex', alignItems: 'center', gap: '0.4rem' }}>
                    <i className="fas fa-info-circle" style={{ color: 'var(--color-primary)' }} aria-hidden="true" />
                    <span>
                      Prefix preview:{' '}
                      <strong style={{ color: 'var(--color-primary)', fontFamily: 'var(--font-mono)' }}>{codePreviewPrefix}-XXXX</strong>
                    </span>
                  </div>
                </div>

                <button
                  type="submit"
                  id="btn-save-family"
                  className="btn btn-primary"
                  disabled={savingFamily}
                  style={{ width: '100%' }}
                >
                  <i className={`fas ${savingFamily ? 'fa-spinner fa-spin' : 'fa-save'}`} aria-hidden="true" />
                  <span>{savingFamily ? 'Saving...' : 'Save Vault Details'}</span>
                </button>
              </form>

              <div className="auth-divider" style={{ margin: '1.5rem 0' }}>
                <span>Invitation Access Pass</span>
              </div>

              <div id="ticket-reveal-container">
                <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '0.4rem', flexWrap: 'wrap', gap: '0.5rem' }}>
                  <span style={{ fontSize: '0.74rem', textTransform: 'uppercase', letterSpacing: '0.06em', color: 'var(--text-ink-muted)', fontWeight: 700 }}>
                    Share invitation code
                  </span>
                  {renderCodeStatusBadge()}
                </div>

                <div
                  className="ticket-stub"
                  style={{ borderColor: timeLeft === 0 ? 'var(--warning-red-border)' : undefined }}
                >
                  <div>
                    <div className="ticket-label">Family Invitation Pass</div>
                    <div
                      className="ticket-code"
                      id="revealed-code"
                      style={{
                        textDecoration: timeLeft === 0 ? 'line-through' : 'none',
                        opacity: timeLeft === 0 ? 0.45 : 1,
                      }}
                    >
                      {effectiveCode || 'GENERATE BELOW'}
                    </div>
                  </div>

                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    id="btn-copy-code"
                    onClick={handleCopyCode}
                    disabled={!effectiveCode || timeLeft === 0}
                  >
                    <i className={`far ${copiedCode ? 'fa-check-circle' : 'fa-copy'}`} aria-hidden="true" />
                    <span>{copiedCode ? 'Copied' : timeLeft === 0 ? 'Expired' : 'Copy'}</span>
                  </button>
                </div>

                <button
                  type="button"
                  className="btn btn-secondary"
                  id="btn-regen-family-code"
                  onClick={handleRegenerateCode}
                  disabled={regenCodeMut.isPending}
                  style={{ width: '100%' }}
                >
                  <i className={`fas fa-sync-alt ${regenCodeMut.isPending ? 'fa-spin' : ''}`} aria-hidden="true" />
                  <span>
                    {regenCodeMut.isPending
                      ? 'Generating 5-Min Code...'
                      : effectiveCode
                      ? 'Regenerate 5-Min Code'
                      : 'Generate 5-Min Code'}
                  </span>
                </button>

                <p style={{ marginTop: '0.75rem', fontSize: '0.78rem', color: 'var(--text-ink-muted)', display: 'flex', alignItems: 'flex-start', gap: '0.45rem', lineHeight: 1.45 }}>
                  <i className="fas fa-shield-alt" style={{ color: 'var(--color-primary)', marginTop: '0.18rem' }} aria-hidden="true" />
                  <span>
                    Generated codes automatically expire after <strong>5 minutes</strong>. Family members must submit it before the timer runs out.
                  </span>
                </p>
              </div>
            </div>
          ) : (
            <div>
              <div style={{ marginBottom: '1.15rem' }}>
                <div style={{ fontSize: '0.72rem', textTransform: 'uppercase', letterSpacing: '0.06em', color: 'var(--text-ink-muted)', fontWeight: 700, marginBottom: '0.2rem' }}>
                  Vault Name
                </div>
                <div style={{ fontWeight: 700, fontSize: '1.08rem', color: 'var(--text-ink)' }}>
                  {family?.name || 'Family Vault'}
                </div>
              </div>

              <div style={{ marginBottom: '1.15rem' }}>
                <div style={{ fontSize: '0.72rem', textTransform: 'uppercase', letterSpacing: '0.06em', color: 'var(--text-ink-muted)', fontWeight: 700, marginBottom: '0.2rem' }}>
                  Member Capacity
                </div>
                <div style={{ fontWeight: 700, fontSize: '1.08rem', color: 'var(--text-ink)' }} className="tabular-nums">
                  {family?.max_members || 10} Members Maximum
                </div>
              </div>

              <div className="ticket-stub">
                <div>
                  <div className="ticket-label">Family Vault Code</div>
                  <div className="ticket-code">{effectiveCode || 'FAMD-0000-0000'}</div>
                </div>
                <button type="button" className="btn btn-secondary btn-sm" onClick={handleCopyCode} disabled={!effectiveCode}>
                  <i className={`far ${copiedCode ? 'fa-check-circle' : 'fa-copy'}`} aria-hidden="true" />
                  <span>{copiedCode ? 'Copied' : 'Copy'}</span>
                </button>
              </div>
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
