import { useConnectionStore } from '../../services/connectionManager';

interface ConnectionPillProps {
  compact?: boolean;
}

export function ConnectionPill({ compact = false }: ConnectionPillProps) {
  const { status, latencyMs } = useConnectionStore();

  const config = {
    CONNECTED: {
      dotClass: 'status-dot--connected',
      text: 'FamDoc Cloud: Connected',
      shortText: 'Connected',
      title: latencyMs ? `Connected to FamDoc Cloud Vault (${latencyMs}ms)` : 'Connected to FamDoc Cloud Vault',
    },
    CONNECTING: {
      dotClass: 'status-dot--connecting',
      text: 'Connecting...',
      shortText: 'Syncing',
      title: 'Establishing connection to FamDoc Cloud Vault...',
    },
    OFFLINE: {
      dotClass: 'status-dot--offline',
      text: 'Offline',
      shortText: 'Offline',
      title: 'Offline mode active — changes will sync when reconnected',
    },
    ERROR: {
      dotClass: 'status-dot--error',
      text: 'Connection Issue',
      shortText: 'Error',
      title: 'Unable to reach FamDoc backend server',
    },
  }[status];

  return (
    <div
      className={`fd-connection-pill ${compact ? 'is-compact' : ''}`}
      title={config.title}
      role="status"
      aria-live="polite"
    >
      <span className={`fd-connection-dot ${config.dotClass}`} aria-hidden="true" />
      {!compact && <span className="fd-connection-label">{config.text}</span>}
    </div>
  );
}
