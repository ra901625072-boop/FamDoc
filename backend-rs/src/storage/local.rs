//! Local failover vault storage with strict path-traversal containment
//! and bounded-memory 128 KB chunked RFC 7233 Range streaming.

use crate::error::AppError;
use bytes::Bytes;
use futures_util::Stream;
use std::path::{Component, Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};

pub const STREAM_CHUNK_SIZE: usize = 128 * 1024;

#[derive(Clone)]
pub struct LocalVault {
    base_dir: PathBuf,
}

impl LocalVault {
    pub fn new(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
        }
    }

    pub fn family_dir(&self, family_id: &str) -> Result<PathBuf, AppError> {
        validate_path_segment(family_id)?;
        Ok(self.base_dir.join(family_id))
    }

    pub async fn ensure_family_dir(&self, family_id: &str) -> Result<PathBuf, AppError> {
        let dir = self.family_dir(family_id)?;
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| AppError::internal(format!("Failed to create vault dir: {e}")))?;
        Ok(dir)
    }

    /// Resolve a `cloud_file_id` safely inside `family_id`'s vault directory (rejects `..`, `/`, `\`, absolute paths).
    pub fn resolve_safe_path(&self, family_id: &str, file_id: &str) -> Result<PathBuf, AppError> {
        validate_path_segment(family_id)?;
        validate_path_segment(file_id)?;
        let dir = self.base_dir.join(family_id);
        let full = dir.join(file_id);
        Ok(full)
    }

    /// Copy/persist a spooled temp file directly to local vault without loading into RAM.
    pub async fn write_from_spool(
        &self,
        family_id: &str,
        filename: &str,
        spool_path: &Path,
    ) -> Result<String, AppError> {
        let dir = self.ensure_family_dir(family_id).await?;
        let clean_name = sanitize_disk_filename(filename);
        let unique_id = format!("{}_{}", uuid::Uuid::new_v4(), clean_name);
        let dest = dir.join(&unique_id);

        if tokio::fs::rename(spool_path, &dest).await.is_err() {
            tokio::fs::copy(spool_path, &dest)
                .await
                .map_err(|e| AppError::internal(format!("Failed to persist local file: {e}")))?;
        }
        Ok(unique_id)
    }

    pub async fn write_bytes(
        &self,
        family_id: &str,
        filename: &str,
        content: &[u8],
    ) -> Result<String, AppError> {
        let dir = self.ensure_family_dir(family_id).await?;
        let clean_name = sanitize_disk_filename(filename);
        let unique_id = format!("{}_{}", uuid::Uuid::new_v4(), clean_name);
        let dest = dir.join(&unique_id);
        tokio::fs::write(&dest, content)
            .await
            .map_err(|e| AppError::internal(format!("Failed to write local file: {e}")))?;
        Ok(unique_id)
    }

    pub async fn read_bytes(&self, family_id: &str, file_id: &str) -> Result<Vec<u8>, AppError> {
        let path = self.resolve_safe_path(family_id, file_id)?;
        if !path.exists() {
            return Err(AppError::not_found(format!(
                "Local file not found: {file_id}"
            )));
        }
        tokio::fs::read(&path)
            .await
            .map_err(|e| AppError::internal(format!("Failed to read local file: {e}")))
    }

    pub async fn delete_file(&self, family_id: &str, file_id: &str) -> Result<(), AppError> {
        let path = self.resolve_safe_path(family_id, file_id)?;
        if path.exists() {
            let _ = tokio::fs::remove_file(&path).await;
        }
        Ok(())
    }

    /// Stream file in 128 KB chunks with optional RFC 7233 single byte range.
    pub async fn open_stream(
        &self,
        family_id: &str,
        file_id: &str,
        range_header: Option<&str>,
    ) -> Result<
        (
            impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
            Option<u64>,
            Option<u64>,
            u64,
        ),
        AppError,
    > {
        let path = self.resolve_safe_path(family_id, file_id)?;
        let meta = tokio::fs::metadata(&path)
            .await
            .map_err(|_| AppError::not_found(format!("Local file not found: {file_id}")))?;
        let file_size = meta.len();

        let (start, end, is_range) =
            match range_header.and_then(|h| parse_range_header(h, file_size)) {
                Some((s, e)) => (s, e, true),
                None => (0, file_size.saturating_sub(1), false),
            };

        let mut file = tokio::fs::File::open(&path)
            .await
            .map_err(|e| AppError::internal(format!("Failed to open local file: {e}")))?;

        let remaining = if file_size == 0 {
            0
        } else if is_range {
            file.seek(SeekFrom::Start(start))
                .await
                .map_err(|e| AppError::internal(format!("Seek failed: {e}")))?;
            end - start + 1
        } else {
            file_size
        };

        let stream =
            futures_util::stream::unfold((file, remaining), move |(mut f, mut rem)| async move {
                if rem == 0 {
                    return None;
                }
                let to_read = (rem as usize).min(STREAM_CHUNK_SIZE);
                let mut buf = vec![0u8; to_read];
                match f.read(&mut buf).await {
                    Ok(0) => None,
                    Ok(n) => {
                        buf.truncate(n);
                        rem -= n as u64;
                        Some((Ok(Bytes::from(buf)), (f, rem)))
                    }
                    Err(e) => Some((Err(e), (f, 0))),
                }
            });

        let _ = remaining;
        if is_range {
            Ok((stream, Some(start), Some(end), file_size))
        } else {
            Ok((stream, None, None, file_size))
        }
    }
}

/// Parse single byte range header (e.g., `bytes=0-1023`, `bytes=500-`, `bytes=-500`).
pub fn parse_range_header(header: &str, file_size: u64) -> Option<(u64, u64)> {
    if file_size == 0 {
        return None;
    }
    let val = header.trim().strip_prefix("bytes=")?.trim();
    if val.contains(',') {
        return None;
    }
    let (start_s, end_s) = val.split_once('-')?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = file_size.saturating_sub(suffix);
        return Some((start, file_size - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    let end = if end_s.is_empty() {
        file_size - 1
    } else {
        end_s.parse::<u64>().ok()?.min(file_size - 1)
    };
    if start <= end && start < file_size {
        Some((start, end))
    } else {
        None
    }
}

fn validate_path_segment(seg: &str) -> Result<(), AppError> {
    if seg.is_empty() || seg.contains('/') || seg.contains('\\') || seg.contains('\0') {
        return Err(AppError::bad_request("Invalid file path identifier"));
    }
    let mut comps = Path::new(seg).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(AppError::bad_request("Invalid file path identifier")),
    }
}

fn sanitize_disk_filename(filename: &str) -> String {
    let base = Path::new(filename)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    base.chars()
        .filter(|c| !matches!(c, '/' | '\\' | '\0' | ':'))
        .collect()
}
