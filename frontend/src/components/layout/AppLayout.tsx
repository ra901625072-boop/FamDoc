import { useState, useEffect } from 'react';
import { NavLink, Outlet, useNavigate, useLocation } from 'react-router-dom';
import { motion, AnimatePresence } from 'motion/react';
import { PanelLeft, PanelLeftClose, Volume2, VolumeX } from 'lucide-react';
import { useAuthStore } from '../../stores/useAuthStore';
import { api } from '../../api/client';
import { useCurrentUser, useSwitchFamily } from '../../api/hooks';
import { useThemeStore } from '../../stores/useThemeStore';
import { useSoundStore } from '../../stores/useSoundStore';
import { toast } from '../../stores/useToastStore';
import { playSound } from '../../lib/sound';
import { SegmentedThemeSelector } from '../common/SegmentedThemeSelector';
import { ConnectionPill } from '../common/ConnectionPill';
import { SoundToggle } from '../common/SoundToggle';
import { ThemeToggle } from '../common/ThemeToggle';
import { UploadCard } from '../common/UploadCard';
import { pageTransitionVariants, modalBackdropVariants, springs, durations, easings } from '../../lib/motion';

const NAV_ITEMS = [
  { label: 'Dashboard', to: '/dashboard', iconClass: 'fas fa-th-large', subtitle: 'Overview & activity' },
  { label: 'Shared Vault', to: '/vault', iconClass: 'fas fa-folder', subtitle: 'Family documents' },
  { label: 'Family Group', to: '/family', iconClass: 'fas fa-users', subtitle: 'Members & invite code' },
  { label: 'Cloud Storage', to: '/storage', iconClass: 'fas fa-cloud', id: 'sidebar-storage-link', subtitle: 'Pooled Drive quotas' },
  { label: 'Recycle Bin', to: '/trash', iconClass: 'fas fa-trash-alt', subtitle: 'Recover deleted items' },
  { label: 'Profile & Security', to: '/profile', iconClass: 'fas fa-user-shield', subtitle: 'Account & vault pass' },
];

const BOTTOM_NAV_ITEMS = [
  { label: 'Home', to: '/dashboard', iconClass: 'fas fa-th-large' },
  { label: 'Vault', to: '/vault', iconClass: 'fas fa-folder' },
  { label: 'Family', to: '/family', iconClass: 'fas fa-users' },
  { label: 'Trash', to: '/trash', iconClass: 'fas fa-trash-alt' },
  { label: 'Profile', to: '/profile', iconClass: 'fas fa-user' },
];

export function AppLayout() {
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const [isScrolled, setIsScrolled] = useState(false);
  const [sidebarCollapsed, setSidebarCollapsed] = useState(() => {
    return typeof window !== 'undefined' ? localStorage.getItem('famdoc_sidebar_collapsed') === 'true' : false;
  });
  const { logout } = useAuthStore();
  const { data: user } = useCurrentUser();
  const switchFamilyMut = useSwitchFamily();
  const { theme, toggleTheme } = useThemeStore();
  const { enabled: soundEnabled, volume: soundVolume, setVolume: setSoundVolume, toggleEnabled: toggleSound } = useSoundStore();
  const navigate = useNavigate();
  const location = useLocation();

  const currentNav = NAV_ITEMS.find((item) => location.pathname.startsWith(item.to)) ?? NAV_ITEMS[0];

  useEffect(() => {
    const handleScroll = () => setIsScrolled(window.scrollY > 8);
    window.addEventListener('scroll', handleScroll, { passive: true });
    return () => window.removeEventListener('scroll', handleScroll);
  }, []);

  useEffect(() => {
    document.body.classList.toggle('sidebar-collapsed', sidebarCollapsed);
    if (typeof window !== 'undefined') {
      localStorage.setItem('famdoc_sidebar_collapsed', String(sidebarCollapsed));
    }
    return () => {
      document.body.classList.remove('sidebar-collapsed');
    };
  }, [sidebarCollapsed]);

  useEffect(() => {
    document.body.classList.toggle('drawer-open', mobileMenuOpen);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && mobileMenuOpen) setMobileMenuOpen(false);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => {
      document.body.classList.remove('drawer-open');
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [mobileMenuOpen]);

  const handleLogout = async () => {
    playSound('warning');
    await api.auth.logout();
    logout();
    navigate('/login');
  };

  const userInitials = user?.username ? user.username.substring(0, 2).toUpperCase() : 'FD';
  const roleTitle = user?.role === 'admin' ? 'Vault Administrator' : 'Family Member';
  const userFamilies = user?.families ?? [];
  const maxFamilies = user?.max_families ?? 3;
  const activeFamilyId = user?.family_id ? String(user.family_id) : '';

  const handleSwitchFamily = async (nextFamilyId: string) => {
    if (!nextFamilyId || nextFamilyId === activeFamilyId) return;
    try {
      const res = await switchFamilyMut.mutateAsync(nextFamilyId);
      const target = res.families.find((f) => f.family_id === nextFamilyId);
      toast.success(`Switched to ${target?.name || 'family vault'}.`);
      setMobileMenuOpen(false);
    } catch (err: unknown) {
      toast.error(err instanceof Error ? err.message : 'Could not switch family vault.');
    }
  };

  const openProfile = () => {
    playSound('nav');
    navigate('/profile');
    setMobileMenuOpen(false);
  };

  return (
    <div className={`layout-wrapper ${sidebarCollapsed ? 'sidebar-collapsed' : ''}`}>
      {/* Mobile Top App Bar (Clean Adaptive Surface — High Contrast Light & Dark) */}
      <header className={`mobile-header ${isScrolled ? 'scrolled' : ''}`}>
        <div className="mobile-header-left">
          <button
            type="button"
            className="hamburger"
            id="hamburgerToggle"
            onClick={() => {
              playSound('tap');
              setMobileMenuOpen(!mobileMenuOpen);
            }}
            aria-label="Toggle navigation menu"
            aria-expanded={mobileMenuOpen}
          >
            <i className={mobileMenuOpen ? 'fas fa-times' : 'fas fa-bars'} aria-hidden="true" />
          </button>
          <NavLink
            to="/dashboard"
            className="mobile-brand-title"
            onClick={() => playSound('nav')}
          >
            <img src="/img/logo.svg" alt="FamDoc Logo" className="famdoc-logo-img" />
            <div className="mobile-brand-copy">
              <span className="brand-wordmark">
                Fam<span className="brand-wordmark-accent">Doc</span>
              </span>
              <span className="brand-wordmark-sub">Keepsake Vault</span>
            </div>
          </NavLink>
        </div>
        <div className="mobile-header-right">
          <ConnectionPill compact />
          <SoundToggle />
          <button
            type="button"
            className="icon-control-btn"
            id="mobileThemeToggle"
            onClick={() => {
              playSound(theme === 'dark' ? 'toggleOn' : 'toggleOff');
              toggleTheme();
            }}
            aria-label={`Switch to ${theme === 'dark' ? 'light' : 'dark'} mode`}
          >
            <i className={theme === 'dark' ? 'fas fa-sun' : 'fas fa-moon'} aria-hidden="true" />
          </button>
        </div>
      </header>

      {/* Mobile Drawer Backdrop */}
      <AnimatePresence>
        {mobileMenuOpen && (
          <motion.div
            className="drawer-backdrop show"
            id="drawerBackdrop"
            variants={modalBackdropVariants}
            initial="initial"
            animate="animate"
            exit="exit"
            onClick={() => {
              playSound('modalClose');
              setMobileMenuOpen(false);
            }}
          />
        )}
      </AnimatePresence>

      {/* Sidebar Drawer */}
      <nav
        id="sidebarMenu"
        aria-label="Primary navigation"
        className={`sidebar ${mobileMenuOpen ? 'open translate-x-0' : ''}`}
      >
        {/* Drawer Header: Brand + Collapse + Profile Card */}
        <div className="drawer-header-banner">
          <div
            className="drawer-profile-info"
            id="sidebar-profile-badge"
            role="button"
            tabIndex={0}
            title="View Profile & Security"
            onClick={openProfile}
            onKeyDown={(e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                openProfile();
              }
            }}
          >
            <div className="drawer-avatar-wrapper">
              <div className="user-avatar drawer-avatar">
                {userInitials}
              </div>
            </div>
            <div className="drawer-user-meta">
              <div className="drawer-user-name">{user?.username || 'FamDoc User'}</div>
              <div className="drawer-role-badge">{roleTitle}</div>
              {user?.email && (
                <div className="drawer-user-email" title={user.email}>
                  {user.email}
                </div>
              )}
            </div>
          </div>
          <button
            className="sidebar-toggle-btn"
            id="sidebarCollapseBtn"
            type="button"
            aria-label="Close or collapse menu"
            title="Collapse sidebar"
            onClick={(e) => {
              e.stopPropagation();
              playSound('tap');
              if (window.innerWidth <= 768) {
                setMobileMenuOpen(false);
              } else {
                setSidebarCollapsed(true);
              }
            }}
          >
            <PanelLeftClose className="w-4 h-4 desktop-only-flex" aria-hidden="true" />
            <i className="fas fa-times mobile-only" aria-hidden="true" />
          </button>
        </div>

        {/* Active Family Vault Switcher */}
        {!sidebarCollapsed && userFamilies.length > 0 && (
          <div className="sidebar-family-switcher">
            <div className="sidebar-family-switcher-header">
              <span className="drawer-section-label" style={{ margin: 0 }}>ACTIVE FAMILY</span>
              <span className="sidebar-family-count tabular-nums">
                {userFamilies.length}/{maxFamilies}
              </span>
            </div>
            {userFamilies.length > 1 ? (
              <select
                aria-label="Switch active family vault"
                className="sidebar-family-select"
                value={activeFamilyId}
                disabled={switchFamilyMut.isPending}
                onChange={(e) => handleSwitchFamily(e.target.value)}
              >
                {userFamilies.map((fam) => (
                  <option key={fam.family_id} value={fam.family_id}>
                    {fam.name} ({fam.role === 'admin' ? 'Admin' : 'Member'})
                  </option>
                ))}
              </select>
            ) : (
              <div className="sidebar-family-single" title={userFamilies[0].name}>
                <i className="fas fa-home" aria-hidden="true" />
                <span>{userFamilies[0].name}</span>
              </div>
            )}
          </div>
        )}

        {/* Navigation Links with Gliding Active Indicator */}
        <div className="sidebar-nav">
          <div className="drawer-section-label sidebar-nav-heading">WORKSPACE</div>
          {NAV_ITEMS.map((item) => {
            const isActive = location.pathname === item.to || location.pathname.startsWith(`${item.to}/`);
            return (
              <NavLink
                key={item.to}
                to={item.to}
                id={item.id}
                data-route={item.to}
                onClick={() => {
                  if (!isActive) playSound('nav');
                  setMobileMenuOpen(false);
                }}
                className={`nav-item ${isActive ? 'active' : ''}`}
              >
                {isActive && (
                  <motion.span
                    layoutId="sidebar-active-pill"
                    className="nav-item-active-bg"
                    transition={springs.snappy}
                    aria-hidden="true"
                  />
                )}
                <i className={item.iconClass} aria-hidden="true" />
                <span className="nav-item-label">{item.label}</span>
              </NavLink>
            );
          })}
        </div>

        {/* Sidebar Footer: Appearance + Audio Controls + Secondary Actions */}
        <div className="sidebar-footer">
          <div className="drawer-section-label">APPEARANCE</div>
          <div className="theme-selector-container">
            <SegmentedThemeSelector idPrefix="sidebar" />
          </div>

          <div className="sidebar-sound-row">
            <button
              type="button"
              className="sidebar-sound-toggle"
              onClick={toggleSound}
              aria-pressed={soundEnabled}
            >
              {soundEnabled ? <Volume2 className="w-3.5 h-3.5" aria-hidden="true" /> : <VolumeX className="w-3.5 h-3.5" aria-hidden="true" />}
              <span>UI Sounds</span>
              <span className="sidebar-sound-state">{soundEnabled ? 'On' : 'Off'}</span>
            </button>
            {soundEnabled && (
              <input
                type="range"
                min={0.1}
                max={1}
                step={0.05}
                value={soundVolume}
                onChange={(e) => setSoundVolume(parseFloat(e.target.value))}
                onMouseUp={() => playSound('tap')}
                onTouchEnd={() => playSound('tap')}
                aria-label="Interface sound volume"
                className="sidebar-volume-slider"
              />
            )}
          </div>

          <a
            href="/apk/FamDoc.apk"
            download
            className="btn-apk-download"
            title="Download native Android APK"
            onClick={() => playSound('tap')}
          >
            <i className="fab fa-android" aria-hidden="true" />
            <span>Get Android App</span>
          </a>

          <div className="sidebar-footer-divider" />

          <button
            id="logoutBtn"
            type="button"
            className="btn btn-logout"
            onClick={handleLogout}
          >
            <i className="fas fa-sign-out-alt" aria-hidden="true" />
            <span>Sign Out</span>
          </button>
        </div>
      </nav>

      {/* Mobile Floating Bottom Navigation with Gliding Pill */}
      <nav className="bottom-nav" id="bottomNav" aria-label="Mobile quick navigation">
        {BOTTOM_NAV_ITEMS.map((item) => {
          const isActive = location.pathname === item.to || location.pathname.startsWith(`${item.to}/`);
          return (
            <NavLink
              key={item.to}
              to={item.to}
              onClick={() => {
                if (!isActive) playSound('nav');
              }}
              className={`nav-btn ${isActive ? 'active' : ''}`}
            >
              {isActive && (
                <motion.span
                  layoutId="bottom-nav-pill"
                  className="bottom-nav-active-pill"
                  transition={springs.snappy}
                  aria-hidden="true"
                />
              )}
              <i className={item.iconClass} aria-hidden="true" />
              <span>{item.label}</span>
            </NavLink>
          );
        })}
      </nav>

      {/* Main Content Area */}
      <main className="main-content" id="mainContent">
        {/* Clean Non-Overlapping Desktop Workspace Top Bar */}
        <div className="desktop-topbar">
          <div className="desktop-topbar-left">
            {sidebarCollapsed && (
              <motion.button
                initial={{ opacity: 0, scale: 0.92 }}
                animate={{ opacity: 1, scale: 1 }}
                transition={{ duration: durations.fast, ease: easings.easeOut }}
                whileTap={{ scale: 0.95 }}
                className="desktop-menu-toggle"
                id="desktopMenuToggle"
                type="button"
                onClick={() => {
                  playSound('tap');
                  setSidebarCollapsed(false);
                }}
                title="Expand navigation sidebar"
                aria-label="Open navigation menu"
              >
                <PanelLeft className="w-4 h-4" aria-hidden="true" />
                <span>Menu</span>
              </motion.button>
            )}
            <div className="topbar-context">
              <span className="topbar-context-brand">FamDoc</span>
              <span className="topbar-context-sep" aria-hidden="true">/</span>
              <span className="topbar-context-page">{currentNav.label}</span>
            </div>
          </div>

          <div className="desktop-topbar-right">
            <ConnectionPill />
            <SoundToggle />
            <ThemeToggle />
          </div>
        </div>

        <div id="view-mount-point" className="view-mount-point">
          <AnimatePresence mode="wait">
            <motion.div
              key={location.pathname}
              variants={pageTransitionVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              className="route-stage"
            >
              <Outlet />
            </motion.div>
          </AnimatePresence>
        </div>
      </main>

      {/* Floating Upload Queue Status Card */}
      <UploadCard />
    </div>
  );
}
