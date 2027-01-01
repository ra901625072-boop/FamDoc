import os
from dotenv import load_dotenv

# Load env variables from backend directory or current working directory
_backend_env = os.path.join(os.path.dirname(os.path.abspath(__file__)), ".env")
if os.path.exists(_backend_env):
    load_dotenv(_backend_env)
else:
    load_dotenv()

# App Settings
BACKEND_URL = os.getenv("BACKEND_URL", "http://localhost:8000")
FRONTEND_URL = os.getenv("FRONTEND_URL", "http://localhost:8000")

# Serve Frontend settings (frontend is decoupled on Vercel, backend API runs on Railway)
SERVE_FRONTEND = os.getenv("SERVE_FRONTEND", "false" if (os.getenv("RAILWAY_ENVIRONMENT") or os.getenv("RAILWAY_STATIC_URL") or os.getenv("PORT")) else "true").lower() == "true"

# CORS Origins Setup
cors_origins_raw = os.getenv("CORS_ORIGINS", "")
if cors_origins_raw:
    CORS_ORIGINS = [origin.strip() for origin in cors_origins_raw.split(",") if origin.strip()]
else:
    CORS_ORIGINS = [
        FRONTEND_URL,
        "http://localhost:8000",
        "http://127.0.0.1:8000",
        "http://localhost:5173",
        "http://127.0.0.1:5173",
        "http://localhost:3000",
        "http://127.0.0.1:3000"
    ]

# Database Settings
def _normalize_database_url(url: str) -> str:
    # Fix legacy PostgreSQL URL prefix (SQLAlchemy requires postgresql:// instead of postgres://)
    if url.startswith("postgres://"):
        url = url.replace("postgres://", "postgresql://", 1)

    if url.startswith("postgresql://"):
        try:
            import psycopg  # noqa
        except ImportError:
            try:
                import psycopg2  # noqa
                url = url.replace("postgresql://", "postgresql+psycopg2://", 1)
            except ImportError:
                pass
    return url


DATABASE_URL = _normalize_database_url(os.getenv("DATABASE_URL", "sqlite:///./family_documents.db"))
# Direct (unpooled) connection for schema migrations / DDL on Neon PgBouncer
DATABASE_URL_UNPOOLED = _normalize_database_url(os.getenv("DATABASE_URL_UNPOOLED") or DATABASE_URL)

# Backup / Failover Database Settings (Supabase PostgreSQL)
BACKUP_DATABASE_URL = _normalize_database_url(os.getenv("BACKUP_DATABASE_URL", ""))
BACKUP_DATABASE_URL_UNPOOLED = _normalize_database_url(
    os.getenv("BACKUP_DATABASE_URL_UNPOOLED") or BACKUP_DATABASE_URL
)
HA_ENABLED = os.getenv("HA_ENABLED", "false").lower() == "true"
HA_FAILOVER_THRESHOLD = int(os.getenv("HA_FAILOVER_THRESHOLD", "3"))
HA_FAILBACK_THRESHOLD = int(os.getenv("HA_FAILBACK_THRESHOLD", "3"))
HA_RECOVERY_PROBE_SECONDS = int(os.getenv("HA_RECOVERY_PROBE_SECONDS", "30"))
BACKUP_INTERVAL_MINUTES = int(os.getenv("BACKUP_INTERVAL_MINUTES", "30"))
CHECKSUM_INTERVAL_HOURS = int(os.getenv("CHECKSUM_INTERVAL_HOURS", "24"))

# JWT Authentication Settings
JWT_SECRET = os.getenv("JWT_SECRET", "super-secret-family-document-vault-key-1234567890")
IS_DEFAULT_JWT_SECRET = JWT_SECRET == "super-secret-family-document-vault-key-1234567890"
JWT_ALGORITHM = os.getenv("JWT_ALGORITHM", "HS256")
ACCESS_TOKEN_EXPIRE_MINUTES = int(os.getenv("ACCESS_TOKEN_EXPIRE_MINUTES", "1440")) # Default 24 hours

# Google Storage Settings
GOOGLE_SERVICE_ACCOUNT_FILE = os.getenv("GOOGLE_SERVICE_ACCOUNT_FILE", "service-account.json")
GOOGLE_FOLDER_ID = os.getenv("GOOGLE_FOLDER_ID", "")
GOOGLE_CLIENT_ID = os.getenv("GOOGLE_CLIENT_ID", "")
GOOGLE_CLIENT_SECRET = os.getenv("GOOGLE_CLIENT_SECRET", "")

# Cloudflare R2 Storage Settings
R2_ACCOUNT_ID = os.getenv("R2_ACCOUNT_ID", "")
R2_ACCESS_KEY_ID = os.getenv("R2_ACCESS_KEY_ID", "")
R2_SECRET_ACCESS_KEY = os.getenv("R2_SECRET_ACCESS_KEY", "")
R2_BUCKET_NAME = os.getenv("R2_BUCKET_NAME", "famdoc-vault")
R2_ENDPOINT_URL = os.getenv("R2_ENDPOINT_URL", f"https://{R2_ACCOUNT_ID}.r2.cloudflarestorage.com" if R2_ACCOUNT_ID else "")
R2_PUBLIC_DOMAIN = os.getenv("R2_PUBLIC_DOMAIN", "")
DEFAULT_STORAGE_TIER = os.getenv("DEFAULT_STORAGE_TIER", "google" if os.getenv("GOOGLE_SERVICE_ACCOUNT_FILE") else "local")

# VirusTotal Scanner Settings
VIRUSTOTAL_API_KEY = os.getenv("VIRUSTOTAL_API_KEY", "")

# Storage Sync Worker Settings
SYNC_POLL_INTERVAL_SECONDS = int(os.getenv("SYNC_POLL_INTERVAL_SECONDS", "60"))
SYNC_BATCH_SIZE = int(os.getenv("SYNC_BATCH_SIZE", "50"))
HEALTH_CHECK_CACHE_TTL = int(os.getenv("HEALTH_CHECK_CACHE_TTL", "30"))

# Cache Settings (configurable via environment variables)
DASHBOARD_CACHE_TTL = int(os.getenv("DASHBOARD_CACHE_TTL", "30"))
FOLDER_LISTING_CACHE_TTL = int(os.getenv("FOLDER_LISTING_CACHE_TTL", "15"))
SEARCH_CACHE_TTL = int(os.getenv("SEARCH_CACHE_TTL", "10"))

# SMTP Email Configuration for OTP Verification
SMTP_HOST = os.getenv("SMTP_HOST", "")
SMTP_PORT = int(os.getenv("SMTP_PORT", "587"))
SMTP_USERNAME = os.getenv("SMTP_USERNAME", "")
SMTP_PASSWORD = os.getenv("SMTP_PASSWORD", "")
SMTP_FROM_EMAIL = os.getenv("SMTP_FROM_EMAIL", "")
SMTP_TLS = os.getenv("SMTP_TLS", "true").lower() == "true"
SMTP_SSL = os.getenv("SMTP_SSL", "false").lower() == "true"

# Resend Email Configuration for OTP Verification
RESEND_API_KEY = os.getenv("RESEND_API_KEY", "")

# File Upload Settings
MAX_FILE_SIZE_MB = int(os.getenv("MAX_FILE_SIZE_MB", "500"))
