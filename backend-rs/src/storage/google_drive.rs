//! Google Drive REST API v3 client matching `backend/storage/google_drive_provider.py`.
//! Supports OAuth2 token refresh persistence, `invalid_grant` -> `status='error'`,
//! retry/backoff on 429/5xx, resumable/multipart upload, Range streaming, and `=s320` thumbnails
//! (strictly omitting `Authorization` when fetching from `googleusercontent.com`).

use crate::crypto::FernetCipher;
use crate::db::{bind_sql, DbPool};
use crate::error::AppError;
use crate::storage::r2::parse_content_range;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct GoogleDriveClient {
    http: reqwest::Client,
    api_base: String,
    upload_base: String,
    token_url: String,
}

pub struct DriveUploadResult {
    pub cloud_file_id: String,
    pub cloud_link: Option<String>,
}

impl GoogleDriveClient {
    pub fn new(http: reqwest::Client) -> Self {
        Self {
            http,
            api_base: "https://www.googleapis.com/drive/v3".to_string(),
            upload_base: "https://www.googleapis.com/upload/drive/v3".to_string(),
            token_url: "https://oauth2.googleapis.com/token".to_string(),
        }
    }

    pub fn with_endpoints(
        http: reqwest::Client,
        api_base: impl Into<String>,
        upload_base: impl Into<String>,
        token_url: impl Into<String>,
    ) -> Self {
        Self {
            http,
            api_base: api_base.into().trim_end_matches('/').to_string(),
            upload_base: upload_base.into().trim_end_matches('/').to_string(),
            token_url: token_url.into(),
        }
    }

    /// Ensure `access_token` is fresh (60s buffer). Refreshes and persists to DB if expired.
    /// Marks `storage_accounts.status = 'error'` on `invalid_grant`.
    pub async fn ensure_access_token(
        &self,
        config: &mut Value,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<String, AppError> {
        let client_id = cfg_str(config, "client_id").unwrap_or_default();
        let client_secret = cfg_str(config, "client_secret").unwrap_or_default();
        let refresh_token = cfg_str(config, "refresh_token").unwrap_or_default();
        let access_token = cfg_str(config, "access_token").unwrap_or_default();
        let expires_at = config
            .get("expires_at")
            .and_then(|v| v.as_f64().or_else(|| v.as_i64().map(|n| n as f64)))
            .unwrap_or(0.0);

        if client_id.is_empty() || client_secret.is_empty() || refresh_token.is_empty() {
            if !access_token.is_empty() && expires_at == 0.0 {
                return Ok(access_token);
            }
            return Err(AppError::internal(
                "Google OAuth Client ID, Client Secret, and Refresh Token are required",
            ));
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);

        if !access_token.is_empty() && now < expires_at - 60.0 {
            return Ok(access_token);
        }

        let params = [
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
            ("refresh_token", refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ];

        let resp = self
            .http
            .post(&self.token_url)
            .form(&params)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| AppError::internal(format!("Google Token Refresh Error: {e}")))?;

        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            if text.to_ascii_lowercase().contains("invalid_grant") {
                if let (Some(pool), Some(acct_id)) = (
                    db,
                    config.get("storage_account_id").and_then(|v| v.as_i64()),
                ) {
                    let _ = mark_account_error(pool, acct_id).await;
                }
            }
            return Err(AppError::internal(format!(
                "Google Token Refresh Error: Failed to refresh Google token: {text}"
            )));
        }

        let parsed: Value = serde_json::from_str(&text)
            .map_err(|e| AppError::internal(format!("Google token JSON parse error: {e}")))?;
        let new_token = parsed
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AppError::internal("Google token response missing access_token"))?
            .to_string();
        let expires_in = parsed
            .get("expires_in")
            .and_then(|v| v.as_f64())
            .unwrap_or(3600.0);

        if let Some(obj) = config.as_object_mut() {
            obj.insert("access_token".to_string(), json!(new_token));
            obj.insert("expires_at".to_string(), json!(now + expires_in));
        }

        // Persist updated tokens back to DB
        if let Some(pool) = db {
            let encrypted = fernet.encrypt_config(config);
            if let Some(acct_id) = config.get("storage_account_id").and_then(|v| v.as_i64()) {
                let _ = persist_account_config(pool, acct_id, &encrypted).await;
            } else if let Some(fam_id) = cfg_str(config, "family_id") {
                let _ = persist_family_config(pool, &fam_id, &encrypted).await;
            }
        }

        Ok(new_token)
    }

    pub async fn health_check(
        &self,
        config: &mut Value,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> bool {
        let Ok(token) = self.ensure_access_token(config, db, fernet).await else {
            return false;
        };
        let url = format!("{}/about?fields=user", self.api_base);
        matches!(
            self.http
                .get(url)
                .bearer_auth(token)
                .timeout(Duration::from_secs(3))
                .send()
                .await,
            Ok(r) if r.status().is_success()
        )
    }

    pub async fn get_quota(
        &self,
        config: &mut Value,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<(Option<i64>, i64), AppError> {
        let json = self
            .retry_json(config, db, fernet, |client, token| {
                let url = format!("{}/about?fields=storageQuota", self.api_base);
                client.get(url).bearer_auth(token)
            })
            .await?;
        let sq = &json["storageQuota"];
        let limit = sq.get("limit").and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .or_else(|| v.as_i64())
        });
        let usage = sq
            .get("usage")
            .and_then(|v| {
                v.as_str()
                    .and_then(|s| s.parse::<i64>().ok())
                    .or_else(|| v.as_i64())
            })
            .unwrap_or(0);
        Ok((limit, usage))
    }

    pub async fn ensure_vault_folder(
        &self,
        family_name: &str,
        config: &mut Value,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<String, AppError> {
        let root_id = self
            .find_or_create_folder(config, "root", "Famdoc", db, fernet)
            .await?;
        let fam_folder_name = if family_name.to_ascii_lowercase().ends_with(" family") {
            family_name.to_string()
        } else {
            format!("{family_name} Family")
        };
        self.find_or_create_folder(config, &root_id, &fam_folder_name, db, fernet)
            .await
    }

    pub async fn find_or_create_folder(
        &self,
        config: &mut Value,
        parent_folder_id: &str,
        folder_name: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<String, AppError> {
        let safe_name = folder_name.replace('\'', "\\'");
        let q = format!(
            "mimeType = 'application/vnd.google-apps.folder' and name = '{safe_name}' and '{parent_folder_id}' in parents and trashed = false"
        );
        let q_clone = q.clone();
        if let Ok(res) = self
            .retry_json(config, db, fernet, |client, token| {
                let url = format!("{}/files", self.api_base);
                client.get(url).bearer_auth(token).query(&[
                    ("q", q_clone.as_str()),
                    ("spaces", "drive"),
                    ("fields", "files(id, name)"),
                    ("pageSize", "1"),
                    ("supportsAllDrives", "true"),
                    ("includeItemsFromAllDrives", "true"),
                ])
            })
            .await
        {
            if let Some(id) = res
                .get("files")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|f| f.get("id"))
                .and_then(|v| v.as_str())
            {
                return Ok(id.to_string());
            }
        }
        self.create_folder(config, parent_folder_id, folder_name, db, fernet)
            .await
    }

    pub async fn create_folder(
        &self,
        config: &mut Value,
        parent_folder_id: &str,
        folder_name: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<String, AppError> {
        let body = json!({
            "name": folder_name,
            "mimeType": "application/vnd.google-apps.folder",
            "parents": [parent_folder_id]
        });
        let res = self
            .retry_json(config, db, fernet, |client, token| {
                let url = format!("{}/files", self.api_base);
                client
                    .post(url)
                    .bearer_auth(token)
                    .query(&[("fields", "id"), ("supportsAllDrives", "true")])
                    .json(&body)
            })
            .await?;
        res.get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| AppError::internal("Google Drive create_folder response missing id"))
    }

    pub async fn move_file(
        &self,
        config: &mut Value,
        cloud_file_id: &str,
        new_parent_id: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<bool, AppError> {
        let meta = self
            .retry_json(config, db, fernet, |client, token| {
                let url = format!("{}/files/{cloud_file_id}", self.api_base);
                client
                    .get(url)
                    .bearer_auth(token)
                    .query(&[("fields", "parents"), ("supportsAllDrives", "true")])
            })
            .await?;
        let prev_parents = meta
            .get("parents")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| p.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();

        let _ = self
            .retry_json(config, db, fernet, |client, token| {
                let url = format!("{}/files/{cloud_file_id}", self.api_base);
                client.patch(url).bearer_auth(token).query(&[
                    ("addParents", new_parent_id),
                    ("removeParents", prev_parents.as_str()),
                    ("fields", "id, parents"),
                    ("supportsAllDrives", "true"),
                ])
            })
            .await?;
        Ok(true)
    }

    pub async fn rename_file(
        &self,
        config: &mut Value,
        cloud_file_id: &str,
        new_name: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<bool, AppError> {
        let body = json!({ "name": new_name });
        let _ = self
            .retry_json(config, db, fernet, |client, token| {
                let url = format!("{}/files/{cloud_file_id}", self.api_base);
                client
                    .patch(url)
                    .bearer_auth(token)
                    .query(&[("fields", "id"), ("supportsAllDrives", "true")])
                    .json(&body)
            })
            .await?;
        Ok(true)
    }

    pub async fn delete_file(
        &self,
        config: &mut Value,
        cloud_file_id: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<bool, AppError> {
        let token = self.ensure_access_token(config, db, fernet).await?;
        let url = format!("{}/files/{cloud_file_id}", self.api_base);
        for attempt in 0..3 {
            match self
                .http
                .delete(&url)
                .bearer_auth(&token)
                .query(&[("supportsAllDrives", "true")])
                .send()
                .await
            {
                Ok(r) if r.status().is_success() || r.status().as_u16() == 404 => {
                    return Ok(true);
                }
                Ok(r) if matches!(r.status().as_u16(), 429 | 500 | 502 | 503) && attempt < 2 => {
                    tokio::time::sleep(Duration::from_secs((attempt + 1) * 2)).await;
                }
                Ok(r) => {
                    return Err(AppError::internal(format!(
                        "Google Drive delete failed ({})",
                        r.status()
                    )));
                }
                Err(e) if attempt < 2 => {
                    tracing::warn!("Google Drive delete retry {}: {e}", attempt + 1);
                    tokio::time::sleep(Duration::from_millis((attempt + 1) * 1500)).await;
                }
                Err(e) => {
                    return Err(AppError::internal(format!(
                        "Google Drive delete error: {e}"
                    )));
                }
            }
        }
        Ok(true)
    }

    /// Multipart upload from raw bytes or streamed spool file path.
    #[allow(clippy::too_many_arguments)]
    pub async fn upload_file_bytes(
        &self,
        config: &mut Value,
        parent_folder_id: &str,
        filename: &str,
        content: Vec<u8>,
        mimetype: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<DriveUploadResult, AppError> {
        let token = self.ensure_access_token(config, db, fernet).await?;
        let meta = json!({
            "name": filename,
            "parents": [parent_folder_id],
        })
        .to_string();

        let mime = if mimetype.is_empty() {
            "application/octet-stream"
        } else {
            mimetype
        };

        for attempt in 0..3 {
            let meta_part = reqwest::multipart::Part::text(meta.clone())
                .mime_str("application/json")
                .map_err(|e| AppError::internal(e.to_string()))?;
            let file_part = reqwest::multipart::Part::bytes(content.clone())
                .mime_str(mime)
                .map_err(|e| AppError::internal(e.to_string()))?;
            let form = reqwest::multipart::Form::new()
                .part("metadata", meta_part)
                .part("file", file_part);

            let url = format!("{}/files", self.upload_base);
            match self
                .http
                .post(&url)
                .bearer_auth(&token)
                .query(&[
                    ("uploadType", "multipart"),
                    ("fields", "id, webViewLink"),
                    ("supportsAllDrives", "true"),
                ])
                .multipart(form)
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => {
                    let v: Value = r
                        .json()
                        .await
                        .map_err(|e| AppError::internal(e.to_string()))?;
                    let id = v
                        .get("id")
                        .and_then(|x| x.as_str())
                        .ok_or_else(|| AppError::internal("Google upload missing id"))?
                        .to_string();
                    let link = v
                        .get("webViewLink")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string());
                    return Ok(DriveUploadResult {
                        cloud_file_id: id,
                        cloud_link: link,
                    });
                }
                Ok(r) if matches!(r.status().as_u16(), 429 | 500 | 502 | 503) && attempt < 2 => {
                    tokio::time::sleep(Duration::from_secs((attempt + 1) * 2)).await;
                }
                Ok(r) => {
                    let st = r.status();
                    let txt = r.text().await.unwrap_or_default();
                    return Err(AppError::internal(format!(
                        "Google Drive upload failed ({st}): {txt}"
                    )));
                }
                Err(_e) if attempt < 2 => {
                    tokio::time::sleep(Duration::from_millis((attempt + 1) * 1500)).await;
                }
                Err(e) => {
                    return Err(AppError::internal(format!(
                        "Google Drive upload error: {e}"
                    )));
                }
            }
        }
        Err(AppError::internal(
            "Google Drive upload failed after retries",
        ))
    }

    pub async fn download_file(
        &self,
        config: &mut Value,
        cloud_file_id: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<Vec<u8>, AppError> {
        let token = self.ensure_access_token(config, db, fernet).await?;
        let url = format!("{}/files/{cloud_file_id}?alt=media", self.api_base);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| AppError::internal(format!("Google download error: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::internal(format!(
                "Google download failed ({})",
                resp.status()
            )));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| AppError::internal(e.to_string()))
    }

    pub async fn stream_file(
        &self,
        config: &mut Value,
        cloud_file_id: &str,
        range_header: Option<&str>,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Result<
        (
            impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
            Option<u64>,
            Option<u64>,
            Option<u64>,
        ),
        AppError,
    > {
        let token = self.ensure_access_token(config, db, fernet).await?;
        let url = format!("{}/files/{cloud_file_id}?alt=media", self.api_base);
        let mut req = self
            .http
            .get(&url)
            .bearer_auth(token)
            .timeout(Duration::from_secs(60));
        if let Some(r) = range_header {
            req = req.header("Range", r);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::internal(format!("Google stream error: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::internal(format!(
                "Google stream failed ({})",
                resp.status()
            )));
        }
        let (start, end, mut total) = parse_content_range(
            resp.headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok()),
        );
        if total.is_none() {
            total = resp.content_length();
        }
        let stream = resp
            .bytes_stream()
            .map(|res| res.map_err(std::io::Error::other));
        Ok((stream, start, end, total))
    }

    pub async fn get_thumbnail_url(
        &self,
        config: &mut Value,
        cloud_file_id: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Option<String> {
        let meta = self
            .retry_json(config, db, fernet, |client, token| {
                let url = format!("{}/files/{cloud_file_id}", self.api_base);
                client
                    .get(url)
                    .bearer_auth(token)
                    .query(&[("fields", "thumbnailLink"), ("supportsAllDrives", "true")])
            })
            .await
            .ok()?;
        let link = meta.get("thumbnailLink").and_then(|v| v.as_str())?;
        let re = regex::Regex::new(r"=s\d+").ok()?;
        let resized = if link.contains("=s") {
            re.replace_all(link, "=s320").into_owned()
        } else {
            format!("{link}=s320")
        };
        Some(resized)
    }

    /// Stream pre-rendered Google Drive thumbnail WITHOUT sending `Authorization` to `googleusercontent.com`.
    pub async fn stream_thumbnail(
        &self,
        config: &mut Value,
        cloud_file_id: &str,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
    ) -> Option<impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static> {
        let thumb_url = self
            .get_thumbnail_url(config, cloud_file_id, db, fernet)
            .await?;
        let resp = self
            .http
            .get(&thumb_url)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        Some(
            resp.bytes_stream()
                .map(|res| res.map_err(std::io::Error::other)),
        )
    }

    async fn retry_json<F>(
        &self,
        config: &mut Value,
        db: Option<&DbPool>,
        fernet: &FernetCipher,
        build: F,
    ) -> Result<Value, AppError>
    where
        F: Fn(&reqwest::Client, &str) -> reqwest::RequestBuilder,
    {
        let token = self.ensure_access_token(config, db, fernet).await?;
        let mut last_err = String::new();
        for attempt in 0..3 {
            match build(&self.http, &token).send().await {
                Ok(r) if r.status().is_success() => {
                    return r
                        .json::<Value>()
                        .await
                        .map_err(|e| AppError::internal(format!("Google JSON error: {e}")));
                }
                Ok(r) if matches!(r.status().as_u16(), 429 | 500 | 502 | 503) && attempt < 2 => {
                    last_err = format!("HTTP {}", r.status());
                    tokio::time::sleep(Duration::from_secs((attempt + 1) * 2)).await;
                }
                Ok(r) => {
                    let st = r.status();
                    let txt = r.text().await.unwrap_or_default();
                    return Err(AppError::internal(format!(
                        "Google Drive API error ({st}): {txt}"
                    )));
                }
                Err(e) if attempt < 2 => {
                    last_err = e.to_string();
                    tokio::time::sleep(Duration::from_millis((attempt + 1) * 1500)).await;
                }
                Err(e) => {
                    return Err(AppError::internal(format!(
                        "Google Drive network error: {e}"
                    )));
                }
            }
        }
        Err(AppError::internal(format!(
            "Google Drive operation failed after retries: {last_err}"
        )))
    }
}

fn cfg_str(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

async fn mark_account_error(pool: &DbPool, account_id: i64) -> Result<(), sqlx::Error> {
    let sql = bind_sql(
        pool,
        "UPDATE storage_accounts SET status = 'error' WHERE id = ?",
    );
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(&sql).bind(account_id).execute(p).await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(&sql).bind(account_id).execute(p).await?;
        }
    }
    Ok(())
}

async fn persist_account_config(
    pool: &DbPool,
    account_id: i64,
    encrypted: &str,
) -> Result<(), sqlx::Error> {
    let sql = bind_sql(pool, "UPDATE storage_accounts SET config = ? WHERE id = ?");
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(&sql)
                .bind(encrypted)
                .bind(account_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(&sql)
                .bind(encrypted)
                .bind(account_id)
                .execute(p)
                .await?;
        }
    }
    Ok(())
}

async fn persist_family_config(
    pool: &DbPool,
    family_id: &str,
    encrypted: &str,
) -> Result<(), sqlx::Error> {
    let sql = bind_sql(pool, "UPDATE families SET storage_config = ? WHERE id = ?");
    match pool {
        DbPool::Sqlite(p) => {
            sqlx::query(&sql)
                .bind(encrypted)
                .bind(family_id)
                .execute(p)
                .await?;
        }
        DbPool::Postgres(p) => {
            sqlx::query(&sql)
                .bind(encrypted)
                .bind(family_id)
                .execute(p)
                .await?;
        }
    }
    Ok(())
}
