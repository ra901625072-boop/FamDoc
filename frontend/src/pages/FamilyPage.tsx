import { useState, useEffect } from 'react';
import { Link } from 'react-router-dom';
import { motion, AnimatePresence } from 'motion/react';
import {
  useFamilyDetails,
  useFamilyMembers,
  useJoinAnotherFamily,
  useLeaveFamily,
  useRemoveFamilyMember,
  useRegenerateSecretCode,
  useSwitchFamily,
  useUserFamilies,
  useCurrentUser,
} from '../api/hooks';
import { api } from '../api/client';
import { useAuthStore } from '../stores/useAuthStore';
import { confirmDialog } from '../stores/useConfirmStore';
import { toast } from '../stores/useToastStore';
import { playSound } from '../lib/sound';
import { modalBackdropVariants, modalDialogVariants } from '../lib/motion';

export function FamilyPage() {
  const { data: user } = useCurrentUser();
  const authUser = useAuthStore((s) => s.user);
  const effectiveUser = user || authUser;
  const { data: familyListData } = useUserFamilies();
  const { data: family, isLoading: familyLoading, refetch: refetchFamily } = useFamilyDetails();
  const { data: members = [], isLoading: membersLoading, refetch: refetchMembers } = useFamilyMembers();
  const removeMemberMut = useRemoveFamilyMember();
  const regenCodeMut = useRegenerateSecretCode();
  const joinFamilyMut = useJoinAnotherFamily();
  const switchFamilyMut = useSwitchFamily();
  const leaveFamilyMut = useLeaveFamily();

  const [copied, setCopied] = useState(false);
  const [showInviteModal, setShowInviteModal] = useState(false);
  const [showJoinModal, setShowJoinModal] = useState(false);
  const [joinCode, setJoinCode] = useState('');
  const [localSecretCode, setLocalSecretCode] = useState<string | null>(null);
  const [expiresAt, setExpiresAt] = useState<string | null>(null);
  const [timeLeft, setTimeLeft] = useState<number | null>(null);

  const isAdmin = effectiveUser?.role === 'admin';
  const joinedFamilies = familyListData?.families ?? effectiveUser?.families ?? [];
  const maxFamilies = familyListData?.max_families ?? effectiveUser?.max_families ?? 3;
  const activeFamilyId = familyListData?.active_family_id ?? (effectiveUser?.family_id ? String(effectiveUser.family_id) : null);
  const canJoinMore = joinedFamilies.length < maxFamilies;

  useEffect(() => {
    const fid = family?.id ? String(family.id) : activeFamilyId;
    if (!fid) {
      setLocalSecretCode(null);
      setExpiresAt(null);
      return;
    }
    const storedCode = localStorage.getItem(`famdoc_family_secret_code_${fid}`);
    const storedExp = localStorage.getItem(`famdoc_family_code_expires_at_${fid}`);
    setLocalSecretCode(storedCode);
    if (family?.expires_at) {
      setExpiresAt(family.expires_at);
      localStorage.setItem(`famdoc_family_code_expires_at_${fid}`, family.expires_at);
    } else {
      setExpiresAt(storedExp);
    }
  }, [family, activeFamilyId]);

  useEffect(() => {
    if (!expiresAt) {
      setTimeLeft(null);
      return;
    }

    const calcRemaining = () => {
      const expTime = new Date(expiresAt).getTime();
      const diff = Math.floor((expTime - Date.now()) / 1000);
      setTimeLeft(diff > 0 ? diff : 0);
    };

    calcRemaining();
    const timer = setInterval(calcRemaining, 1000);
    return () => clearInterval(timer);
  }, [expiresAt]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (showInviteModal) {
          playSound('modalClose');
          setShowInviteModal(false);
        }
        if (showJoinModal) {
          playSound('modalClose');
          setShowJoinModal(false);
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [showInviteModal, showJoinModal]);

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

  const effectiveCode = family?.secret_code || localSecretCode || 'FAMD-0000-0000';

  const handleCopyCode = () => {
    if (!effectiveCode || effectiveCode === 'FAMD-0000-0000') {
      toast.warning('Please generate a family invitation code first.');
      return;
    }
    if (timeLeft === 0) {
      toast.warning('This code has expired. Regenerate a fresh 5-minute code.');
      return;
    }
    navigator.clipboard.writeText(effectiveCode);
    setCopied(true);
    toast.success('Family invite code copied.', { sound: 'copy' });
    setTimeout(() => setCopied(false), 2000);
  };

  const handleRegenerateCode = async () => {
    const hasCode = effectiveCode && effectiveCode !== 'FAMD-0000-0000';
    const ok = await confirmDialog({
      title: hasCode ? 'Regenerate invite code?' : 'Generate invite code?',
      description: hasCode
        ? 'The previous code will immediately stop working for new invitations.'
        : 'Create a fresh 5-minute invitation code for your family members.',
      confirmLabel: hasCode ? 'Regenerate Code' : 'Generate Code',
      tone: 'primary',
    });
    if (!ok) return;

    try {
      const res = await regenCodeMut.mutateAsync({
        name: family?.name || 'Family Vault',
        maxMembers: family?.max_members || 10,
      });
      if (res && res.secret_code) {
        const fid = res.family_id || activeFamilyId;
        const exp = res.expires_at || new Date(Date.now() + 5 * 60 * 1000).toISOString();
        if (fid) {
          localStorage.setItem(`famdoc_family_secret_code_${fid}`, res.secret_code);
          localStorage.setItem(`famdoc_family_code_expires_at_${fid}`, exp);
        }
        setLocalSecretCode(res.secret_code);
        setExpiresAt(exp);
        toast.success(`New code ready: ${res.secret_code} (valid for 5 minutes).`);
        refetchFamily();
      }
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to regenerate code.');
    }
  };

  const handleJoinAnother = async (e: React.FormEvent) => {
    e.preventDefault();
    const code = joinCode.trim();
    if (!code) return;
    try {
      const res = await joinFamilyMut.mutateAsync(code);
      toast.success(`Joined "${res.name}"!`);
      setJoinCode('');
      setShowJoinModal(false);
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to join family vault.');
    }
  };

  const handleSwitchFamily = async (familyId: string, name: string) => {
    if (familyId === activeFamilyId) return;
    try {
      await switchFamilyMut.mutateAsync(familyId);
      toast.success(`Switched to "${name}".`);
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to switch family vault.');
    }
  };

  const handleLeaveFamily = async (familyId: string, name: string) => {
    const ok = await confirmDialog({
      title: `Leave "${name}"?`,
      description: 'You will lose access to this family vault and free up 1 of your 3 family slots.',
      confirmLabel: 'Leave Family',
      tone: 'danger',
    });
    if (!ok) return;

    try {
      await leaveFamilyMut.mutateAsync(familyId);
      toast.info(`Left "${name}".`);
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Could not leave family vault.');
    }
  };

  const handleRemove = async (userId: number, memberName: string) => {
    const ok = await confirmDialog({
      title: `Remove "${memberName}"?`,
      description: 'They will immediately lose access to the family vault and active session keys.',
      confirmLabel: 'Remove Member',
      tone: 'danger',
    });
    if (!ok) return;

    try {
      await removeMemberMut.mutateAsync(userId);
      toast.info(`Removed "${memberName}" from the family vault.`, { sound: false });
      refetchMembers();
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Failed to remove member.');
    }
  };

  const renderExpiryBadge = () => {
    if (!effectiveCode || effectiveCode === 'FAMD-0000-0000' || timeLeft === null) return null;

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
        <span className="status-badge-active">
          <i className="fas fa-shield-alt" aria-hidden="true" />
          Standard Access Code
        </span>
      );
    }

    const label =
      timeLeft <= 30
        ? `Expiring in ${timeLeft}s`
        : `Valid for ${timeLeft >= 60 ? `${Math.floor(timeLeft / 60)}:${String(timeLeft % 60).padStart(2, '0')}` : `${timeLeft}s`}`;

    return (
      <span className={`${timeLeft <= 30 ? 'status-badge-warning' : 'status-badge-active'} tabular-nums`}>
        <i className="fas fa-stopwatch" aria-hidden="true" />
        {label}
      </span>
    );
  };

  const connectedCount = members.filter((m) => m.storage_connected).length;
  const totalPooledBytes = members.reduce((sum, m) => sum + (m.storage_contributed_bytes || 0), 0);
  const totalAvailableBytes = members.reduce((sum, m) => sum + (m.storage_available_bytes || 0), 0);
  const hasUnlimitedMember = members.some((m) => m.storage_is_unlimited);

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '1.25rem' }}>
      {/* Content Header */}
      <div className="content-header" style={{ marginBottom: 0 }}>
        <div>
          <h1 className="page-title">Family Group &amp; Settings</h1>
          <p className="page-subtitle">Manage household members, roles, and temporary invite passes.</p>
        </div>
        <div className="toolbar-actions" id="family-toolbar-actions">
          <button
            type="button"
            className="btn btn-secondary"
            disabled={!canJoinMore}
            title={canJoinMore ? 'Join another family with an invite code' : `Limit reached (${joinedFamilies.length}/${maxFamilies} families)`}
            onClick={() => {
              playSound('modalOpen');
              setShowJoinModal(true);
            }}
          >
            <i className="fas fa-key" aria-hidden="true" />
            <span>Join Another Family</span>
          </button>
          {activeFamilyId && (
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => {
                playSound('modalOpen');
                setShowInviteModal(true);
              }}
            >
              <i className="fas fa-user-plus" aria-hidden="true" />
              <span>Invite Members</span>
            </button>
          )}
        </div>
      </div>

      {/* Your Families (Max 3) */}
      <div className="famdoc-card">
        <div className="famdoc-card-header" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: '0.5rem' }}>
          <h2 className="famdoc-card-title" style={{ fontSize: '1.08rem', display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
            <i className="fas fa-layer-group" style={{ color: 'var(--color-primary)' }} aria-hidden="true" />
            <span>Your Families</span>
          </h2>
          <span className="badge badge-primary tabular-nums">
            {joinedFamilies.length} / {maxFamilies} Used
          </span>
        </div>

        {joinedFamilies.length === 0 ? (
          <div style={{ textAlign: 'center', padding: '1.5rem 1rem', color: 'var(--text-ink-muted)' }}>
            <p style={{ marginBottom: '0.9rem' }}>You are not part of any family vault yet.</p>
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => {
                playSound('modalOpen');
                setShowJoinModal(true);
              }}
            >
              <i className="fas fa-key" aria-hidden="true" />
              <span>Join a Family Vault</span>
            </button>
          </div>
        ) : (
          <div className="family-membership-grid">
            {joinedFamilies.map((fam) => {
              const isActive = fam.family_id === activeFamilyId;
              return (
                <div
                  key={fam.family_id}
                  className={`family-membership-card ${isActive ? 'is-active' : ''}`}
                >
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: '0.45rem', flexWrap: 'wrap', marginBottom: '0.2rem' }}>
                      <strong style={{ fontSize: '0.95rem', color: 'var(--text-ink)' }}>{fam.name}</strong>
                      {isActive && <span className="badge badge-primary">Active</span>}
                      <span className={`badge ${fam.role === 'admin' ? 'badge-secondary' : 'badge-success'}`}>
                        {fam.role === 'admin' ? 'Admin' : 'Member'}
                      </span>
                    </div>
                    <div style={{ fontSize: '0.78rem', color: 'var(--text-ink-muted)' }} className="tabular-nums">
                      {fam.member_count} / {fam.max_members} members
                    </div>
                  </div>

                  <div style={{ display: 'flex', gap: '0.4rem', flexShrink: 0, alignItems: 'center' }}>
                    {!isActive && (
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={switchFamilyMut.isPending}
                        onClick={() => handleSwitchFamily(fam.family_id, fam.name)}
                      >
                        Switch
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn btn-danger-ghost btn-sm"
                      disabled={leaveFamilyMut.isPending}
                      onClick={() => handleLeaveFamily(fam.family_id, fam.name)}
                    >
                      Leave
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}

        {!canJoinMore && (
          <p style={{ marginTop: '0.75rem', marginBottom: 0, fontSize: '0.78rem', color: 'var(--text-ink-muted)' }}>
            You&apos;ve reached the limit of {maxFamilies} different families. Leave one above to free a slot before joining another vault.
          </p>
        )}
      </div>

      {activeFamilyId && (
      <>
      {/* Royal Blue Secret Invite Code Card */}
      <div className="famdoc-card family-invite-hero">
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: '1.25rem' }}>
          <div>
            <div
              style={{
                fontSize: '0.74rem',
                textTransform: 'uppercase',
                letterSpacing: '0.07em',
                color: 'var(--color-primary)',
                fontWeight: 700,
                marginBottom: '0.3rem',
                display: 'flex',
                alignItems: 'center',
                gap: '0.4rem',
              }}
            >
              <i className="fas fa-key" aria-hidden="true" />
              <span>Family Secret Invite Code</span>
            </div>
            <p style={{ fontSize: '0.86rem', color: 'var(--text-ink-muted)', margin: 0, maxWidth: '460px' }}>
              Share this code so family members can join your cloud vault from web or Android.
            </p>
          </div>

          <div style={{ display: 'flex', alignItems: 'flex-start', gap: '0.65rem', flexWrap: 'wrap' }}>
            <div style={{ display: 'flex', flexDirection: 'column', alignItems: 'flex-start', gap: '0.35rem' }}>
              <span className={`family-invite-code-box ${timeLeft === 0 ? 'is-expired' : ''}`}>
                {familyLoading ? 'LOADING...' : effectiveCode}
              </span>
              {renderExpiryBadge()}
            </div>

            <div style={{ display: 'flex', gap: '0.45rem', alignItems: 'center', paddingTop: '0.2rem' }}>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={handleCopyCode}
                disabled={timeLeft === 0}
              >
                <i className={`fas ${copied ? 'fa-check' : 'fa-copy'}`} aria-hidden="true" />
                <span>{copied ? 'Copied' : timeLeft === 0 ? 'Expired' : 'Copy Code'}</span>
              </button>

              {isAdmin && (
                <button
                  type="button"
                  className="icon-control-btn"
                  onClick={handleRegenerateCode}
                  title="Regenerate 5-minute secret invite code"
                  aria-label="Regenerate invite code"
                  disabled={regenCodeMut.isPending}
                >
                  <i className={`fas fa-sync-alt ${regenCodeMut.isPending ? 'fa-spin' : ''}`} style={{ fontSize: '0.82rem' }} aria-hidden="true" />
                </button>
              )}
            </div>
          </div>
        </div>
      </div>

      {/* Main Card: Family Roster */}
      <div className="famdoc-card">
        <div className="famdoc-card-header" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: '0.5rem' }}>
          <h2 className="famdoc-card-title" style={{ fontSize: '1.15rem', display: 'flex', alignItems: 'center', gap: '0.5rem' }}>
            <i className="fas fa-users-cog" style={{ color: 'var(--color-primary)' }} aria-hidden="true" />
            <span>Family Roster</span>
          </h2>
          <span className="badge badge-secondary tabular-nums">{members.length} member{members.length !== 1 ? 's' : ''}</span>
        </div>

        {/* Storage Contribution Overview Banner */}
        <div className="family-storage-summary-banner" id="family-storage-banner">
          <div style={{ display: 'flex', alignItems: 'center', gap: '0.75rem' }}>
            <div className="account-google-badge">
              <i className="fab fa-google" style={{ color: '#4285F4', fontSize: '1rem' }} aria-hidden="true" />
            </div>
            <div>
              <strong style={{ fontSize: '0.9rem', color: 'var(--text-ink)' }}>
                Cloud Pool:{' '}
                {connectedCount > 0 ? `${connectedCount} Connected Drive${connectedCount !== 1 ? 's' : ''}` : 'Shared Pool Active'}{' '}
                {hasUnlimitedMember
                  ? '(Unlimited)'
                  : totalPooledBytes > 0
                  ? `(${api.helpers.formatBytes(totalAvailableBytes)} free of ${api.helpers.formatBytes(totalPooledBytes)})`
                  : ''}
              </strong>
              <div style={{ fontSize: '0.79rem', color: 'var(--text-ink-muted)' }}>
                {members.length} household member{members.length !== 1 ? 's' : ''} enrolled in the family keepsake vault.
              </div>
            </div>
          </div>

          <Link to="/storage" className="btn btn-secondary btn-sm" onClick={() => playSound('nav')}>
            <i className="fas fa-cloud" aria-hidden="true" />
            <span>Manage Storage</span>
          </Link>
        </div>

        {/* Roster Table */}
        <div className="famdoc-table-wrapper">
          <table className="famdoc-table">
            <thead>
              <tr>
                <th>Member</th>
                <th>Email</th>
                <th>Role</th>
                <th>Cloud Storage</th>
                <th>Joined</th>
                <th style={{ textAlign: 'right' }}>Actions</th>
              </tr>
            </thead>
            <tbody>
              {membersLoading ? (
                <tr>
                  <td colSpan={6} style={{ textAlign: 'center', padding: '2rem' }}>
                    <i className="fas fa-spinner fa-spin" style={{ color: 'var(--color-primary)', marginRight: '0.5rem' }} aria-hidden="true" />
                    <span style={{ color: 'var(--text-ink-muted)' }}>Loading member roster...</span>
                  </td>
                </tr>
              ) : members.length === 0 ? (
                <tr>
                  <td colSpan={6} style={{ textAlign: 'center', padding: '2rem', color: 'var(--text-ink-muted)' }}>
                    No members have joined yet.
                  </td>
                </tr>
              ) : (
                members.map((m) => {
                  const isCurrent = m.id === user?.id || m.username === user?.username;
                  const joinedDate = m.joined_at ? api.helpers.formatDate(m.joined_at).split(',')[0] : 'Active';

                  return (
                    <tr key={m.id}>
                      <td data-label="Member">
                        <div style={{ fontWeight: 600, display: 'flex', alignItems: 'center', gap: '0.55rem' }}>
                          <div
                            style={{
                              width: '30px',
                              height: '30px',
                              borderRadius: '50%',
                              backgroundColor: 'var(--color-primary-container)',
                              color: 'var(--color-primary)',
                              display: 'flex',
                              alignItems: 'center',
                              justifyContent: 'center',
                              fontWeight: 700,
                              fontSize: '0.74rem',
                              flexShrink: 0,
                            }}
                          >
                            {m.username.substring(0, 2).toUpperCase()}
                          </div>
                          <span>{m.username}</span>
                          {m.role === 'admin' && (
                            <i
                              className="fas fa-crown"
                              style={{ color: 'var(--brand-accent)', fontSize: '0.72rem' }}
                              title="Vault Administrator"
                              aria-hidden="true"
                            />
                          )}
                        </div>
                      </td>

                      <td data-label="Email" style={{ color: 'var(--text-ink-muted)', fontSize: '0.84rem' }}>
                        {m.email || '—'}
                      </td>

                      <td data-label="Role">
                        {m.role === 'admin' ? (
                          <span className="badge badge-primary">Admin</span>
                        ) : (
                          <span className="badge badge-success">Member</span>
                        )}
                      </td>

                      <td data-label="Cloud Storage">
                        {m.storage_connected ? (
                          <span className="cloud-member-badge active">
                            <i className="fab fa-google" style={{ color: '#4285F4' }} aria-hidden="true" />
                            {m.storage_is_unlimited
                              ? 'Google Drive (Unlimited)'
                              : `${api.helpers.formatBytes(m.storage_available_bytes || 0)} free / ${api.helpers.formatBytes(m.storage_contributed_bytes || 0)}`}
                          </span>
                        ) : (
                          <span className="cloud-member-badge none">
                            <i className="fas fa-layer-group" aria-hidden="true" />
                            Shared Pool
                          </span>
                        )}
                      </td>

                      <td data-label="Joined" className="tabular-nums" style={{ color: 'var(--text-ink-muted)' }}>
                        {joinedDate}
                      </td>

                      <td data-label="Actions" style={{ textAlign: 'right' }}>
                        {isCurrent ? (
                          <span style={{ fontSize: '0.8rem', color: 'var(--text-ink-muted)', fontWeight: 500 }}>You</span>
                        ) : isAdmin ? (
                          <button
                            type="button"
                            className="btn btn-danger-ghost btn-sm"
                            onClick={() => handleRemove(m.user_id, m.username)}
                          >
                            <i className="fas fa-user-minus" aria-hidden="true" />
                            <span>Remove</span>
                          </button>
                        ) : (
                          <span style={{ fontSize: '0.8rem', color: 'var(--text-ink-muted)' }}>—</span>
                        )}
                      </td>
                    </tr>
                  );
                })
              )}
            </tbody>
          </table>
        </div>
      </div>
      </>
      )}

      {/* Join Another Family Modal */}
      <AnimatePresence>
        {showJoinModal && (
          <motion.div
            id="modal-join-family"
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setShowJoinModal(false);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              aria-labelledby="join-modal-title"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{ maxWidth: '440px' }}
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 id="join-modal-title" className="modal-title">Join Another Family</h3>
                <button
                  type="button"
                  className="modal-close"
                  aria-label="Close modal"
                  onClick={() => {
                    playSound('modalClose');
                    setShowJoinModal(false);
                  }}
                >
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <form className="modal-body" onSubmit={handleJoinAnother}>
                <p style={{ fontSize: '0.86rem', color: 'var(--text-ink-muted)', marginTop: 0, marginBottom: '1rem' }}>
                  Enter a 5-minute invite code to join another vault — no password needed. You&apos;re currently using{' '}
                  <strong className="tabular-nums">{joinedFamilies.length} / {maxFamilies}</strong> family slots.
                </p>
                <div className="form-group">
                  <label htmlFor="modal-join-code" className="form-label">Family Secret Invite Code</label>
                  <input
                    id="modal-join-code"
                    type="text"
                    value={joinCode}
                    onChange={(e) => setJoinCode(e.target.value.toUpperCase())}
                    placeholder="e.g. FA10-H07N"
                    required
                    autoFocus
                    className="form-control tabular-nums"
                    style={{ fontFamily: 'var(--font-mono)', letterSpacing: '0.16em', textTransform: 'uppercase', fontWeight: 700 }}
                  />
                </div>
                <button
                  type="submit"
                  className="btn btn-primary"
                  style={{ width: '100%' }}
                  disabled={joinFamilyMut.isPending || !joinCode.trim()}
                >
                  <i className={joinFamilyMut.isPending ? 'fas fa-spinner fa-spin' : 'fas fa-key'} aria-hidden="true" />
                  <span>{joinFamilyMut.isPending ? 'Joining...' : 'Join Family Vault'}</span>
                </button>
              </form>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Invite Member Modal */}
      <AnimatePresence>
        {showInviteModal && (
          <motion.div
            id="modal-invite"
            className="modal-overlay"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setShowInviteModal(false);
            }}
          >
            <motion.div
              className="famdoc-modal"
              role="dialog"
              aria-modal="true"
              aria-labelledby="invite-modal-title"
              variants={modalDialogVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              style={{ maxWidth: '460px' }}
              onClick={(e) => e.stopPropagation()}
            >
              <div className="modal-header">
                <h3 id="invite-modal-title" className="modal-title">Invite Family Member</h3>
                <button
                  type="button"
                  className="modal-close"
                  aria-label="Close modal"
                  onClick={() => {
                    playSound('modalClose');
                    setShowInviteModal(false);
                  }}
                >
                  <i className="fas fa-times" aria-hidden="true" />
                </button>
              </div>
              <div className="modal-body" style={{ textAlign: 'center', padding: '1.75rem 1.5rem' }}>
                <div
                  className="icon-chip lg"
                  style={{ margin: '0 auto 1rem' }}
                  aria-hidden="true"
                >
                  <i className="fas fa-envelope-open-text" />
                </div>
                <h4 style={{ fontFamily: 'var(--font-display)', fontWeight: 700, fontSize: '1.1rem', marginBottom: '0.45rem' }}>
                  Share Your Secret Invite Code
                </h4>
                <p style={{ fontSize: '0.85rem', color: 'var(--text-ink-muted)', marginBottom: '1.25rem' }}>
                  Family members can open FamDoc on web or Android, select &ldquo;Join Family Vault&rdquo;, and enter this code:
                </p>

                <div
                  className={`family-invite-code-box ${timeLeft === 0 ? 'is-expired' : ''}`}
                  style={{
                    fontSize: '1.45rem',
                    letterSpacing: '0.18em',
                    padding: '0.9rem 1rem',
                    borderStyle: 'dashed',
                    marginBottom: '0.85rem',
                    background: 'var(--surface-paper-tint)',
                  }}
                >
                  {effectiveCode}
                </div>

                <div style={{ marginBottom: '1.25rem', display: 'flex', justifyContent: 'center' }}>
                  {renderExpiryBadge()}
                </div>

                <button
                  type="button"
                  className="btn btn-primary"
                  style={{ width: '100%' }}
                  disabled={timeLeft === 0}
                  onClick={() => {
                    handleCopyCode();
                    setShowInviteModal(false);
                  }}
                >
                  <i className="fas fa-copy" aria-hidden="true" />
                  <span>{timeLeft === 0 ? 'Code Expired (Regenerate First)' : 'Copy Code & Close'}</span>
                </button>
              </div>
            </motion.div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
