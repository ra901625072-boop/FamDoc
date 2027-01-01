use crate::db::DbPool;

/// Insert an entry into `audit_logs` without failing the caller's request on audit write errors.
pub async fn log_action(
    pool: &DbPool,
    action: &str,
    user_id: Option<i64>,
    family_id: Option<&str>,
    ip_address: &str,
    details: Option<&str>,
) {
    let details_trimmed = details.map(|s| {
        if s.len() > 1024 {
            let mut end = 1024;
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            &s[..end]
        } else {
            s
        }
    });

    let res = match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(
                "INSERT INTO audit_logs (action, user_id, family_id, ip_address, details) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(action)
            .bind(user_id)
            .bind(family_id)
            .bind(ip_address)
            .bind(details_trimmed)
            .execute(p)
            .await
            .map(|_| ())
        }
        DbPool::Postgres(p) => {
            sqlx::query(
                "INSERT INTO audit_logs (action, user_id, family_id, ip_address, details) VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(action)
            .bind(user_id)
            .bind(family_id)
            .bind(ip_address)
            .bind(details_trimmed)
            .execute(p)
            .await
            .map(|_| ())
        }
    };

    if let Err(e) = res {
        tracing::warn!("Failed to write audit log entry: {e}");
    }
}
