use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{PgPool, SqlitePool};
use std::str::FromStr;
use std::time::Duration;

pub mod ha;
pub mod migrations;
pub mod models;
pub mod repo;

/// Unified database handle abstracting SQLite WAL (dev/test) and PostgreSQL (Neon/Supabase HA).
#[derive(Clone)]
pub enum DbPool {
    Sqlite(SqlitePool),
    Postgres(PgPool),
}

impl DbPool {
    pub fn is_sqlite(&self) -> bool {
        matches!(self, Self::Sqlite(_))
    }

    pub fn is_postgres(&self) -> bool {
        matches!(self, Self::Postgres(_))
    }

    /// Connect to SQLite with WAL, foreign keys, 5s busy timeout, and 64 MB cache matching `database.py`.
    pub async fn connect_sqlite(url: &str) -> Result<Self, sqlx::Error> {
        let mut opts = SqliteConnectOptions::from_str(url)?
            .create_if_missing(true)
            .foreign_keys(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_millis(5000))
            .pragma("cache_size", "-64000");

        // In-memory SQLite needs single connection or shared cache so tables persist across queries
        let max_conns = if url.contains(":memory:") {
            opts = opts.shared_cache(true);
            1
        } else {
            8
        };

        let pool = SqlitePoolOptions::new()
            .max_connections(max_conns)
            .connect_with(opts)
            .await?;
        Ok(Self::Sqlite(pool))
    }

    /// Connect to PostgreSQL (Neon PgBouncer safe: disables statement cache on pooled connections).
    pub async fn connect_postgres(url: &str, is_migration: bool) -> Result<Self, sqlx::Error> {
        let mut opts = PgConnectOptions::from_str(url)?;
        if !is_migration {
            opts = opts.statement_cache_capacity(0);
        }
        let max_conns = if is_migration { 2 } else { 10 };
        let pool = PgPoolOptions::new()
            .max_connections(max_conns)
            .acquire_timeout(Duration::from_secs(30))
            .idle_timeout(Duration::from_secs(270))
            .max_lifetime(Duration::from_secs(270))
            .test_before_acquire(true)
            .connect_with(opts)
            .await?;
        Ok(Self::Postgres(pool))
    }

    pub async fn ping(&self) -> bool {
        match self {
            Self::Sqlite(p) => sqlx::query("SELECT 1").execute(p).await.is_ok(),
            Self::Postgres(p) => sqlx::query("SELECT 1").execute(p).await.is_ok(),
        }
    }

    pub async fn close(&self) {
        match self {
            Self::Sqlite(p) => p.close().await,
            Self::Postgres(p) => p.close().await,
        }
    }
}

/// Convert `?` placeholders to `$1, $2, ...` for PostgreSQL (SQLite uses `?` directly).
pub fn bind_sql(pool: &DbPool, sqlite_sql: &str) -> String {
    if pool.is_sqlite() {
        return sqlite_sql.to_string();
    }
    let mut out = String::with_capacity(sqlite_sql.len() + 16);
    let mut idx = 1usize;
    let mut in_single_quote = false;
    for ch in sqlite_sql.chars() {
        if ch == '\'' {
            in_single_quote = !in_single_quote;
            out.push(ch);
        } else if ch == '?' && !in_single_quote {
            out.push('$');
            out.push_str(&idx.to_string());
            idx += 1;
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pg_connect_options_parses_neon_url_with_channel_binding() {
        let opts = PgConnectOptions::from_str(
            "postgresql://u:p@ep-pooler.us-east-1.aws.neon.tech/neondb?sslmode=require&channel_binding=require",
        )
        .expect("should parse Neon URL with channel_binding");
        let _opts = opts.statement_cache_capacity(0);
    }
}
