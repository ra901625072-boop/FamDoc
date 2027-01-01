//! Pure-Rust Cloudflare R2 (S3-compatible) client using AWS SigV4.
//! Avoids heavy `aws-sdk-s3` compile/binary bloat while supporting:
//! - Presigned PUT/GET URLs (S3v4 query auth)
//! - `HEAD`, `PUT`, `GET` (with HTTP 206 `Range` streaming), and `DELETE`
//! - Per-family credential scoping (fixes Python's cached `_s3_client` bug)

use crate::config::AppConfig;
use crate::error::AppError;
use bytes::Bytes;
use chrono::Utc;
use futures_util::Stream;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use url::Url;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone)]
pub struct R2Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub bucket_name: String,
    pub endpoint_url: String,
    pub public_domain: String,
}

impl R2Credentials {
    pub fn from_config(
        app_cfg: &AppConfig,
        override_cfg: Option<&serde_json::Value>,
    ) -> Option<Self> {
        let get = |k: &str| -> Option<String> {
            override_cfg
                .and_then(|v| v.get(k))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
        };

        let access_key_id = get("access_key_id").or_else(|| {
            (!app_cfg.r2_access_key_id.is_empty()).then(|| app_cfg.r2_access_key_id.clone())
        })?;
        let secret_access_key = get("secret_access_key").or_else(|| {
            (!app_cfg.r2_secret_access_key.is_empty()).then(|| app_cfg.r2_secret_access_key.clone())
        })?;
        let endpoint_url = get("endpoint_url")
            .or_else(|| {
                (!app_cfg.r2_endpoint_url.is_empty()).then(|| app_cfg.r2_endpoint_url.clone())
            })
            .or_else(|| {
                (!app_cfg.r2_account_id.is_empty())
                    .then(|| format!("https://{}.r2.cloudflarestorage.com", app_cfg.r2_account_id))
            })?;
        let bucket_name = get("bucket_name").unwrap_or_else(|| {
            if app_cfg.r2_bucket_name.is_empty() {
                "famdoc-vault".to_string()
            } else {
                app_cfg.r2_bucket_name.clone()
            }
        });

        Some(Self {
            access_key_id,
            secret_access_key,
            bucket_name,
            endpoint_url: endpoint_url.trim_end_matches('/').to_string(),
            public_domain: app_cfg.r2_public_domain.clone(),
        })
    }

    /// Virtual-hosted-style URL matching Python `s3={"addressing_style": "virtual"}`.
    /// Falls back to path-style for local HTTP mocks (127.0.0.1 / localhost).
    fn object_url(&self, key: Option<&str>) -> Result<(String, String, String), AppError> {
        let base = Url::parse(&self.endpoint_url)
            .map_err(|e| AppError::internal(format!("Invalid R2 endpoint URL: {e}")))?;
        let scheme = base.scheme();
        let host_raw = base
            .host_str()
            .ok_or_else(|| AppError::internal("R2 endpoint missing host"))?;
        let port_part = base.port().map(|p| format!(":{p}")).unwrap_or_default();
        let is_local = host_raw == "127.0.0.1" || host_raw == "localhost";

        let encoded_key = key.map(encode_s3_path).unwrap_or_default();

        if is_local {
            let host_header = format!("{host_raw}{port_part}");
            let path = if encoded_key.is_empty() {
                format!("/{}", self.bucket_name)
            } else {
                format!("/{}/{encoded_key}", self.bucket_name)
            };
            let url = format!("{scheme}://{host_header}{path}");
            Ok((url, host_header, path))
        } else {
            let host_header = format!("{}.{host_raw}{port_part}", self.bucket_name);
            let path = if encoded_key.is_empty() {
                "/".to_string()
            } else {
                format!("/{encoded_key}")
            };
            let url = format!("{scheme}://{host_header}{path}");
            Ok((url, host_header, path))
        }
    }
}

#[derive(Clone)]
pub struct R2Client {
    http: reqwest::Client,
}

pub struct PresignedUpload {
    pub upload_url: String,
    pub object_key: String,
    pub bucket: String,
    pub expires_in: u64,
}

impl R2Client {
    pub fn new(http: reqwest::Client) -> Self {
        Self { http }
    }

    pub async fn health_check(&self, creds: &R2Credentials) -> bool {
        let Ok((url, host, path)) = creds.object_url(None) else {
            return false;
        };
        let empty_hash = sha256_hex(b"");
        let headers = sign_headers(
            creds,
            "HEAD",
            &host,
            &path,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &empty_hash,
        );
        let mut req = self
            .http
            .head(&url)
            .timeout(std::time::Duration::from_secs(3));
        for (k, v) in headers {
            req = req.header(k, v);
        }
        matches!(req.send().await, Ok(r) if r.status().is_success())
    }

    pub fn generate_presigned_url(
        &self,
        creds: &R2Credentials,
        method: &str,
        object_key: &str,
        content_type: Option<&str>,
        expires_in: u64,
    ) -> Result<String, AppError> {
        let (base_url, host, path) = creds.object_url(Some(object_key))?;
        let now = Utc::now();
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let region = "auto";
        let scope = format!("{date_stamp}/{region}/s3/aws4_request");

        let mut query = BTreeMap::new();
        query.insert(
            "X-Amz-Algorithm".to_string(),
            "AWS4-HMAC-SHA256".to_string(),
        );
        query.insert(
            "X-Amz-Credential".to_string(),
            format!("{}/{scope}", creds.access_key_id),
        );
        query.insert("X-Amz-Date".to_string(), amz_date.clone());
        query.insert("X-Amz-Expires".to_string(), expires_in.to_string());

        let mut signed_headers_map = BTreeMap::new();
        signed_headers_map.insert("host".to_string(), host.clone());
        if let Some(ct) = content_type.filter(|s| !s.is_empty()) {
            signed_headers_map.insert("content-type".to_string(), ct.to_string());
        }
        let signed_headers_str = signed_headers_map
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(";");
        query.insert(
            "X-Amz-SignedHeaders".to_string(),
            signed_headers_str.clone(),
        );

        let canonical_query = query
            .iter()
            .map(|(k, v)| format!("{}={}", aws_encode(k), aws_encode(v)))
            .collect::<Vec<_>>()
            .join("&");

        let canonical_headers = signed_headers_map
            .iter()
            .map(|(k, v)| format!("{k}:{}\n", v.trim()))
            .collect::<String>();

        let canonical_request = format!(
            "{method}\n{path}\n{canonical_query}\n{canonical_headers}\n{signed_headers_str}\nUNSIGNED-PAYLOAD"
        );
        let string_to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            sha256_hex(canonical_request.as_bytes())
        );

        let signing_key = derive_signing_key(&creds.secret_access_key, &date_stamp, region, "s3");
        let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));

        Ok(format!(
            "{base_url}?{canonical_query}&X-Amz-Signature={signature}"
        ))
    }

    pub fn generate_presigned_upload_url(
        &self,
        creds: &R2Credentials,
        family_id: &str,
        filename: &str,
        mimetype: &str,
        expires_in: u64,
    ) -> Result<PresignedUpload, AppError> {
        let object_key = format!("{family_id}/{}_{filename}", uuid::Uuid::new_v4());
        let ct = if mimetype.is_empty() {
            "application/octet-stream"
        } else {
            mimetype
        };
        let upload_url =
            self.generate_presigned_url(creds, "PUT", &object_key, Some(ct), expires_in)?;
        Ok(PresignedUpload {
            upload_url,
            object_key,
            bucket: creds.bucket_name.clone(),
            expires_in,
        })
    }

    pub async fn put_object(
        &self,
        creds: &R2Credentials,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
    ) -> Result<Option<String>, AppError> {
        let (url, host, path) = creds.object_url(Some(key))?;
        let payload_hash = sha256_hex(&body);
        let mut extra = BTreeMap::new();
        extra.insert(
            "content-type".to_string(),
            if content_type.is_empty() {
                "application/octet-stream".to_string()
            } else {
                content_type.to_string()
            },
        );
        let headers = sign_headers(
            creds,
            "PUT",
            &host,
            &path,
            &BTreeMap::new(),
            &extra,
            &payload_hash,
        );
        let mut req = self.http.put(&url).body(body);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::internal(format!("R2 PUT error: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::internal(format!(
                "R2 PUT failed ({})",
                resp.status()
            )));
        }
        let cloud_link = (!creds.public_domain.is_empty()).then(|| {
            format!(
                "https://{}/{key}",
                creds.public_domain.trim_end_matches('/')
            )
        });
        Ok(cloud_link)
    }

    pub async fn get_object_bytes(
        &self,
        creds: &R2Credentials,
        key: &str,
    ) -> Result<Vec<u8>, AppError> {
        let (url, host, path) = creds.object_url(Some(key))?;
        let empty_hash = sha256_hex(b"");
        let headers = sign_headers(
            creds,
            "GET",
            &host,
            &path,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &empty_hash,
        );
        let mut req = self.http.get(&url);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::internal(format!("R2 GET error: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::internal(format!(
                "R2 GET failed ({})",
                resp.status()
            )));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| AppError::internal(format!("R2 body read error: {e}")))
    }

    pub async fn stream_object(
        &self,
        creds: &R2Credentials,
        key: &str,
        range_header: Option<&str>,
    ) -> Result<
        (
            impl Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
            Option<u64>,
            Option<u64>,
            Option<u64>,
        ),
        AppError,
    > {
        let (url, host, path) = creds.object_url(Some(key))?;
        let empty_hash = sha256_hex(b"");
        let headers = sign_headers(
            creds,
            "GET",
            &host,
            &path,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &empty_hash,
        );
        let mut req = self.http.get(&url);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        if let Some(r) = range_header {
            req = req.header("Range", r);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::internal(format!("R2 stream error: {e}")))?;
        if !resp.status().is_success() {
            return Err(AppError::internal(format!(
                "R2 stream failed ({})",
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

        use futures_util::StreamExt;
        let stream = resp
            .bytes_stream()
            .map(|res| res.map_err(std::io::Error::other));
        Ok((stream, start, end, total))
    }

    pub async fn delete_object(&self, creds: &R2Credentials, key: &str) -> bool {
        let Ok((url, host, path)) = creds.object_url(Some(key)) else {
            return false;
        };
        let empty_hash = sha256_hex(b"");
        let headers = sign_headers(
            creds,
            "DELETE",
            &host,
            &path,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &empty_hash,
        );
        let mut req = self.http.delete(&url);
        for (k, v) in headers {
            req = req.header(k, v);
        }
        matches!(req.send().await, Ok(r) if r.status().is_success() || r.status().as_u16() == 404)
    }
}

pub fn parse_content_range(header: Option<&str>) -> (Option<u64>, Option<u64>, Option<u64>) {
    let Some(cr) = header.and_then(|s| s.strip_prefix("bytes ")) else {
        return (None, None, None);
    };
    let Some((bounds, total_s)) = cr.split_once('/') else {
        return (None, None, None);
    };
    let total = if total_s == "*" {
        None
    } else {
        total_s.parse::<u64>().ok()
    };
    if let Some((s, e)) = bounds.split_once('-') {
        (s.parse::<u64>().ok(), e.parse::<u64>().ok(), total)
    } else {
        (None, None, total)
    }
}

fn sign_headers(
    creds: &R2Credentials,
    method: &str,
    host: &str,
    path: &str,
    query: &BTreeMap<String, String>,
    extra: &BTreeMap<String, String>,
    payload_hash: &str,
) -> Vec<(String, String)> {
    let now = Utc::now();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let region = "auto";
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");

    let mut hdrs = BTreeMap::new();
    hdrs.insert("host".to_string(), host.to_string());
    hdrs.insert("x-amz-content-sha256".to_string(), payload_hash.to_string());
    hdrs.insert("x-amz-date".to_string(), amz_date.clone());
    for (k, v) in extra {
        hdrs.insert(k.to_ascii_lowercase(), v.clone());
    }

    let signed_headers_str = hdrs.keys().cloned().collect::<Vec<_>>().join(";");
    let canonical_headers = hdrs
        .iter()
        .map(|(k, v)| format!("{k}:{}\n", v.trim()))
        .collect::<String>();
    let canonical_query = query
        .iter()
        .map(|(k, v)| format!("{}={}", aws_encode(k), aws_encode(v)))
        .collect::<Vec<_>>()
        .join("&");

    let canonical_request = format!(
        "{method}\n{path}\n{canonical_query}\n{canonical_headers}\n{signed_headers_str}\n{payload_hash}"
    );
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let signing_key = derive_signing_key(&creds.secret_access_key, &date_stamp, region, "s3");
    let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));
    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers_str}, Signature={signature}",
        creds.access_key_id
    );

    let mut out: Vec<(String, String)> = hdrs.into_iter().filter(|(k, _)| k != "host").collect();
    out.push(("authorization".to_string(), auth));
    out
}

fn derive_signing_key(secret: &str, date: &str, region: &str, service: &str) -> Vec<u8> {
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("hmac key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn encode_s3_path(key: &str) -> String {
    key.split('/').map(aws_encode).collect::<Vec<_>>().join("/")
}

fn aws_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
