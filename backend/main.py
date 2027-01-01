import os
import sys
import socket
import threading
import time
import asyncio
from contextlib import asynccontextmanager

# Ensure backend root is in sys.path
backend_dir = os.path.dirname(os.path.abspath(__file__))
if backend_dir not in sys.path:
    sys.path.insert(0, backend_dir)

# Set default global socket timeout of 20 seconds to prevent connection hangs 
# to Google Drive or Neon PostgreSQL DB from blocking FastAPI request threads indefinitely.
socket.setdefaulttimeout(20.0)

if not hasattr(asyncio, "coroutine"):
    asyncio.coroutine = lambda f: f

from fastapi import FastAPI, Request, HTTPException, Depends
from fastapi.responses import JSONResponse
from fastapi.middleware.cors import CORSMiddleware
from fastapi.staticfiles import StaticFiles
from fastapi.middleware.gzip import GZipMiddleware
from sqlalchemy.orm import Session
from database import (
    engine,
    migration_engine,
    Base,
    run_migrations,
    get_session,
    get_db,
    ha_coordinator,
    init_ha_on_startup,
)
from db_ha import FailbackDrainError
from routers import auth, family, storage_config, folders, files, recycle_bin, search, dashboard, share, views
from config import CORS_ORIGINS, IS_DEFAULT_JWT_SECRET, SERVE_FRONTEND
from utils.cleanup import purge_old_recycle_bin_items
from logging_config import logger

# JWT Secret Key Security Validation
APP_ENV = os.getenv("APP_ENV", "production")
if IS_DEFAULT_JWT_SECRET:
    if APP_ENV != "development":
        raise RuntimeError("SECURITY CRITICAL: Default JWT_SECRET is used in a production environment! Server startup aborted.")
    else:
        logger.warning("WARNING: Using default JWT secret key. This is unsafe for production deployment.")

# Storage Config Encryption Key Security Validation
STORAGE_CONFIG_ENCRYPTION_KEY = os.getenv("STORAGE_CONFIG_ENCRYPTION_KEY")
if not STORAGE_CONFIG_ENCRYPTION_KEY:
    logger.warning("WARNING: STORAGE_CONFIG_ENCRYPTION_KEY is not set. Falling back to key derived from JWT_SECRET. This is unsafe for production deployment.")

@asynccontextmanager
async def lifespan(app: FastAPI):
    # Initialize schema & migrations (HA-aware: never crashes startup if one DB is down)
    if ha_coordinator.ha_enabled:
        init_ha_on_startup()
        ha_coordinator.start_background_workers()
    else:
        Base.metadata.create_all(bind=migration_engine)
        run_migrations()
    if migration_engine is not engine:
        migration_engine.dispose()
    
    # Run sync recovery
    try:
        db = get_session()
        try:
            from storage.storage_manager import StorageManager
            StorageManager().recover_interrupted_syncs(db)
        finally:
            db.close()
    except Exception as recovery_err:
        logger.error(f"Startup Recovery Error: {recovery_err}")

    # Start workers
    start_cleanup_worker()
    start_sync_worker()
    try:
        yield
    finally:
        ha_coordinator.stop_background_workers()

app = FastAPI(
    title="Family Document Management System",
    description="Full-stack family vault powered by Google Drive",
    version="1.0.0",
    lifespan=lifespan
)

def start_cleanup_worker():
    def worker():
        try:
            time.sleep(10)
            while True:
                logger.info("Background retention cleanup worker running...")
                db = get_session()
                try:
                    purge_old_recycle_bin_items(db, retention_days=30)
                except Exception as e:
                    logger.error(f"Error running background retention cleanup: {e}")
                finally:
                    db.close()
                time.sleep(24 * 3600)
        except Exception as startup_err:
            logger.critical(f"CRITICAL: Cleanup worker thread crashed on startup: {startup_err}", exc_info=True)
            
    thread = threading.Thread(target=worker, daemon=True, name="retention-cleanup-worker")
    thread.start()


_sync_manager = None

def start_sync_worker():
    global _sync_manager
    def worker():
        try:
            global _sync_manager
            time.sleep(15)
            from storage.storage_manager import StorageManager
            _sync_manager = StorageManager()
            logger.info("Sync worker started")
            while True:
                from config import SYNC_POLL_INTERVAL_SECONDS, SYNC_BATCH_SIZE
                try:
                    db = get_session()
                    try:
                        from models import File, Family
                        from sqlalchemy import distinct, or_
                        from datetime import datetime, timezone, timedelta
                        
                        now_utc = datetime.now(timezone.utc)
                        timeout_limit = now_utc - timedelta(minutes=10)
                        
                        pending_family_ids = [
                            row[0] for row in db.query(distinct(File.family_id)).filter(
                                File.pending_sync == True,
                                File.deleted_at == None,
                                File.sync_retry_count < 5,
                                or_(
                                    File.lock_acquired_at == None,
                                    File.lock_acquired_at < timeout_limit
                                )
                            ).all()
                        ]
                        if pending_family_ids:
                            families = db.query(Family).filter(Family.id.in_(pending_family_ids)).all()
                            family_configs = {f.id: _sync_manager.get_family_config(f, db) for f in families}
                            result = _sync_manager.sync_pending_files(db, family_configs, batch_size=SYNC_BATCH_SIZE)
                            if result["total"] > 0:
                                logger.info(f"Sync worker completed: {result}")
                    finally:
                        db.close()
                except Exception as e:
                    logger.error(f"Sync worker unhandled loop error: {e}", exc_info=True)
                time.sleep(SYNC_POLL_INTERVAL_SECONDS)
        except Exception as startup_err:
            logger.critical(f"CRITICAL: Sync worker thread crashed on startup: {startup_err}", exc_info=True)
            
    thread = threading.Thread(target=worker, daemon=True, name="storage-sync-worker")
    thread.start()
    logger.info("Sync worker thread launched")

# Startup operations are handled by the lifespan context manager

# GZip Compression — reduces JSON response sizes by ~60-80%
app.add_middleware(GZipMiddleware, minimum_size=500)


# Brief write-drain gate during FAILBACK_SYNCING (prevents split-brain during outbox replay)
@app.middleware("http")
async def ha_write_drain_middleware(request: Request, call_next):
    path = request.url.path
    is_mutation = request.method in ("POST", "PUT", "PATCH", "DELETE")
    is_exempt = path == "/api/health" or path.startswith("/api/internal/")
    if ha_coordinator.ha_enabled and is_mutation and not is_exempt:
        try:
            with ha_coordinator.track_write():
                return await call_next(request)
        except FailbackDrainError:
            return JSONResponse(
                status_code=503,
                headers={"Retry-After": "5"},
                content={"detail": "Database failback sync in progress. Please retry in a few seconds."},
            )
    return await call_next(request)

# CORS Configuration
# Restricted to CORS_ORIGINS configured in config.py, with regex for Vercel, Railway, and local origins
app.add_middleware(
    CORSMiddleware,
    allow_origins=CORS_ORIGINS,
    allow_origin_regex=r"https://.*\.vercel\.app|https://.*\.railway\.app|https://.*\.northflank\.app|https://.*\.famdoc\.com|http://localhost:\d+|http://127\.0\.0\.1:\d+",
    allow_credentials=True,
    allow_methods=["*"],
    allow_headers=["*"],
)

# Register REST API routers
app.include_router(auth.router)
app.include_router(family.router)
app.include_router(storage_config.router)
app.include_router(folders.router)
app.include_router(files.router)
app.include_router(recycle_bin.router)
app.include_router(search.router)
app.include_router(dashboard.router)
app.include_router(share.router)

@app.get("/api/health")
def health_check():
    return {"status": "ok", "db_mode": ha_coordinator.mode.value}


def _verify_internal_secret(request: Request):
    internal_secret = os.getenv("INTERNAL_API_SECRET")
    if not internal_secret:
        raise HTTPException(status_code=403, detail="INTERNAL_API_SECRET is not configured")
    auth_header = request.headers.get("authorization", "")
    token = auth_header.replace("Bearer ", "").strip()
    if token != internal_secret:
        raise HTTPException(status_code=403, detail="Unauthorized internal call")


@app.get("/api/internal/db-ha-status")
def get_db_ha_status(request: Request):
    _verify_internal_secret(request)
    return ha_coordinator.status_snapshot()


@app.post("/api/internal/db-backup")
def trigger_db_backup(request: Request):
    _verify_internal_secret(request)
    return ha_coordinator.run_backup_cycle(force_checksum=True)


@app.post("/api/internal/db-failback")
def trigger_db_failback(request: Request):
    _verify_internal_secret(request)
    return ha_coordinator.attempt_failback()

@app.post("/api/internal/cleanup-retention")
def trigger_retention_cleanup(request: Request, db: Session = Depends(get_db)):
    internal_secret = os.getenv("INTERNAL_API_SECRET")
    if internal_secret:
        auth_header = request.headers.get("authorization", "")
        token = auth_header.replace("Bearer ", "").strip()
        if token != internal_secret:
            raise HTTPException(status_code=403, detail="Unauthorized internal call")
    purge_old_recycle_bin_items(db, retention_days=30)
    return {"status": "ok", "message": "Retention cleanup completed successfully"}

if SERVE_FRONTEND:
    app.include_router(views.router)
else:
    # A simple health check response for the root domain on Railway
    @app.get("/")
    def read_root():
        return {
            "status": "online",
            "message": "FamDoc API Backend is running. Frontend is hosted separately on Vercel."
        }

if SERVE_FRONTEND:
    # Mount Frontend Static Files
    BASE_DIR = os.path.dirname(os.path.abspath(__file__))
    dist_path = os.path.abspath(os.path.join(BASE_DIR, "..", "frontend", "dist"))
    frontend_path = os.path.abspath(os.path.join(BASE_DIR, "..", "frontend"))
    target_path = dist_path if os.path.exists(dist_path) else frontend_path

    # Mount Vite build assets if present
    assets_dir = os.path.join(target_path, "assets")
    if os.path.exists(assets_dir):
        app.mount("/assets", StaticFiles(directory=assets_dir), name="assets")

    # Mount legacy /css and /js folders if present
    css_dir = os.path.join(target_path, "css")
    if os.path.exists(css_dir):
        app.mount("/css", StaticFiles(directory=css_dir), name="css")

    js_dir = os.path.join(target_path, "js")
    if os.path.exists(js_dir):
        app.mount("/js", StaticFiles(directory=js_dir), name="js")

    # Mount the target frontend directory at the root to serve HTML
    if os.path.exists(target_path):
        app.mount("/", StaticFiles(directory=target_path, html=True), name="frontend")


if __name__ == "__main__":
    import uvicorn
    uvicorn.run("main:app", host="127.0.0.1", port=8000, reload=True)

