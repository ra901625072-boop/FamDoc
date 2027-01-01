use reqwest::multipart::{Form, Part};
use std::path::PathBuf;
use std::time::Duration;

/// Check SHA-256 hash against VirusTotal v3 API (fail-open if unconfigured or unreachable).
/// On HTTP 404 (unknown hash), spawns a detached async upload from the spool file path
/// so request memory stays bounded and upload latency stays low.
pub async fn scan_sha256_for_viruses(
    http: &reqwest::Client,
    api_key: &str,
    sha256_hex: &str,
    filename: &str,
    spool_path: Option<PathBuf>,
) -> bool {
    if api_key.is_empty() {
        tracing::warn!("VirusTotal API key not configured. Skipping virus scan.");
        return true;
    }

    let url = format!("https://www.virustotal.com/api/v3/files/{sha256_hex}");
    let resp = http
        .get(&url)
        .header("x-apikey", api_key)
        .timeout(Duration::from_secs(5))
        .send()
        .await;

    match resp {
        Ok(r) if r.status().as_u16() == 200 => {
            if let Ok(json) = r.json::<serde_json::Value>().await {
                let stats = &json["data"]["attributes"]["last_analysis_stats"];
                let malicious = stats["malicious"].as_u64().unwrap_or(0);
                let suspicious = stats["suspicious"].as_u64().unwrap_or(0);
                if malicious > 0 || suspicious > 1 {
                    tracing::warn!(
                        "SECURITY ALERT: File '{filename}' flagged by VirusTotal (malicious={malicious}, suspicious={suspicious})"
                    );
                    return false;
                }
            }
            true
        }
        Ok(r) if r.status().as_u16() == 404 => {
            if let Some(path) = spool_path {
                let client = http.clone();
                let key = api_key.to_string();
                let fname = filename.to_string();
                tokio::spawn(async move {
                    if let Ok(bytes) = tokio::fs::read(&path).await {
                        let part = Part::bytes(bytes).file_name(fname.clone());
                        let form = Form::new().part("file", part);
                        match client
                            .post("https://www.virustotal.com/api/v3/files")
                            .header("x-apikey", key)
                            .multipart(form)
                            .timeout(Duration::from_secs(30))
                            .send()
                            .await
                        {
                            Ok(_) => tracing::info!(
                                "Submitted unknown file '{fname}' to VirusTotal in background."
                            ),
                            Err(e) => tracing::warn!(
                                "Failed background VirusTotal upload for '{fname}': {e}"
                            ),
                        }
                    }
                    let _ = tokio::fs::remove_file(&path).await;
                });
            }
            true
        }
        Ok(r) => {
            tracing::warn!("VirusTotal API error ({}); failing open.", r.status());
            true
        }
        Err(e) => {
            tracing::error!("VirusTotal check failed: {e}; failing open.");
            true
        }
    }
}
