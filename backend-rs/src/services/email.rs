use crate::config::AppConfig;
use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

/// Send styled HTML OTP email via Resend REST API -> SMTP (`lettre`) -> dev console fallback.
/// Security fix: NEVER logs plaintext OTP at INFO after Resend/SMTP delivery succeeds.
pub async fn send_otp_email(
    cfg: &AppConfig,
    http: &reqwest::Client,
    to_email: &str,
    otp: &str,
) -> bool {
    let subject = "Your FamDoc Verification Code";
    let body = build_otp_html(
        otp,
        "Password Reset Request",
        "We received a request to reset the password for your family vault account. Use the 6-digit one-time code below to verify your identity:",
        "If you did not initiate this request, you can safely ignore this email. Your vault password will remain unchanged.",
    );
    send_email_with_fallback(cfg, http, to_email, subject, &body, otp, "password_reset").await
}

/// Send styled HTML OTP email for passwordless family-join verification of an existing account.
pub async fn send_join_family_otp_email(
    cfg: &AppConfig,
    http: &reqwest::Client,
    to_email: &str,
    otp: &str,
    family_name: &str,
) -> bool {
    let escaped_family = html_escape(family_name);
    let subject = format!("Verify your email to join {family_name} on FamDoc");
    let intro = format!(
        "Someone entered your email address with a valid invite code to join the <strong>{escaped_family}</strong> family vault on FamDoc. Enter this 6-digit code to confirm it's you — no password needed:"
    );
    let body = build_otp_html(
        otp,
        "Join Family Vault",
        &intro,
        "If you did not try to join this family vault, you can safely ignore this email. Your account and existing families will remain untouched.",
    );
    send_email_with_fallback(cfg, http, to_email, &subject, &body, otp, "family_join").await
}

fn html_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

async fn send_email_with_fallback(
    cfg: &AppConfig,
    http: &reqwest::Client,
    to_email: &str,
    subject: &str,
    body: &str,
    otp: &str,
    purpose: &str,
) -> bool {

    // 1. Try Resend REST API if configured
    if !cfg.resend_api_key.is_empty() {
        let from_email = if cfg.smtp_from_email.is_empty() {
            "onboarding@resend.dev"
        } else {
            cfg.smtp_from_email.as_str()
        };

        tracing::info!("Attempting to send OTP email to {to_email} via Resend API...");
        let payload = serde_json::json!({
            "from": from_email,
            "to": [to_email],
            "subject": subject,
            "html": body,
        });

        match http
            .post("https://api.resend.com/emails")
            .bearer_auth(&cfg.resend_api_key)
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(json) = resp.json::<serde_json::Value>().await {
                    if let Some(id) = json.get("id").and_then(|v| v.as_str()) {
                        tracing::info!(
                            "Successfully sent OTP email to {to_email} via Resend (ID: {id})"
                        );
                        return true;
                    }
                }
                tracing::info!("Successfully sent OTP email to {to_email} via Resend");
                return true;
            }
            Ok(resp) => {
                let status = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                tracing::error!(
                    "Resend API error ({status}): {txt}. Falling back to SMTP/console..."
                );
            }
            Err(e) => {
                tracing::error!("Resend request failed: {e}. Falling back to SMTP/console...");
            }
        }
    }

    // 2. Try SMTP fallback if configured
    if !cfg.smtp_host.is_empty() {
        let from = if !cfg.smtp_from_email.is_empty() {
            cfg.smtp_from_email.as_str()
        } else {
            cfg.smtp_username.as_str()
        };

        let email_msg = match Message::builder()
            .from(match from.parse() {
                Ok(a) => a,
                Err(e) => {
                    tracing::error!("Invalid SMTP_FROM_EMAIL: {e}");
                    return false;
                }
            })
            .to(match to_email.parse() {
                Ok(a) => a,
                Err(e) => {
                    tracing::error!("Invalid recipient email: {e}");
                    return false;
                }
            })
            .subject(subject)
            .header(ContentType::TEXT_HTML)
            .body(body.to_string())
        {
            Ok(m) => m,
            Err(e) => {
                tracing::error!("Failed to build SMTP message: {e}");
                return false;
            }
        };

        let builder = if cfg.smtp_ssl {
            AsyncSmtpTransport::<Tokio1Executor>::relay(&cfg.smtp_host)
        } else if cfg.smtp_tls {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&cfg.smtp_host)
        } else {
            Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(
                &cfg.smtp_host,
            ))
        };

        match builder {
            Ok(mut b) => {
                b = b.port(cfg.smtp_port);
                if !cfg.smtp_username.is_empty() && !cfg.smtp_password.is_empty() {
                    b = b.credentials(Credentials::new(
                        cfg.smtp_username.clone(),
                        cfg.smtp_password.clone(),
                    ));
                }
                let mailer = b.build();
                match mailer.send(email_msg).await {
                    Ok(_) => {
                        tracing::info!("Successfully sent OTP email to {to_email} via SMTP");
                        return true;
                    }
                    Err(e) => {
                        tracing::error!("SMTP delivery exception: {e}. Falling back to console...");
                    }
                }
            }
            Err(e) => {
                tracing::error!("SMTP transport init error: {e}. Falling back to console...");
            }
        }
    }

    // 3. Developer fallback when no email transport is configured
    if cfg.is_development() {
        tracing::warn!(
            "NO EMAIL DELIVERY CONFIGURED (DEV ONLY). {purpose} OTP for {to_email}: {otp}"
        );
    } else {
        tracing::error!(
            "NO EMAIL DELIVERY CONFIGURED in production; cannot deliver {purpose} OTP to {to_email}."
        );
    }
    true
}

fn build_otp_html(otp: &str, heading: &str, intro_html: &str, footer_note: &str) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
  <head>
    <meta charset="UTF-8">
    <title>FamDoc Security Code</title>
  </head>
  <body style="font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, Helvetica, Arial, sans-serif; background-color: #F8FAFC; padding: 28px 12px; color: #0F172A; margin: 0; line-height: 1.6;">
    <div style="max-width: 520px; margin: 0 auto; background-color: #FFFFFF; padding: 36px 32px; border-radius: 16px; box-shadow: 0 8px 24px rgba(15, 23, 42, 0.08); border: 1px solid #E2E8F0;">
      <div style="text-align: center; margin-bottom: 24px;">
        <div style="display: inline-block; padding: 8px 16px; background-color: #EFF6FF; border-radius: 9999px; margin-bottom: 12px;">
          <span style="font-size: 13px; font-weight: 700; letter-spacing: 1px; color: #1D4ED8; text-transform: uppercase;">FamDoc Keepsake Vault</span>
        </div>
        <h2 style="color: #1E3A8A; margin: 0; font-size: 22px; font-weight: 800;">{heading}</h2>
      </div>
      <p style="font-size: 15px; color: #334155; margin-bottom: 16px;">Hello,</p>
      <p style="font-size: 15px; color: #334155; margin-bottom: 24px;">{intro_html}</p>
      <div style="text-align: center; margin: 28px 0;">
        <div style="display: inline-block; font-family: 'JetBrains Mono', 'Courier New', monospace; font-size: 34px; font-weight: 800; letter-spacing: 8px; color: #1D4ED8; background: #EFF6FF; padding: 16px 32px; border-radius: 12px; border: 2px dashed #3B82F6;">
          {otp}
        </div>
      </div>
      <div style="background-color: #FEF3C7; border-left: 4px solid #F59E0B; padding: 12px 16px; border-radius: 6px; margin: 24px 0;">
        <p style="color: #92400E; font-size: 13px; font-weight: 600; margin: 0;">This verification code expires in 10 minutes. Never share this code with anyone.</p>
      </div>
      <p style="font-size: 13px; color: #6B7280; margin-top: 20px;">{footer_note}</p>
      <hr style="border: 0; border-top: 1px solid #E5E7EB; margin: 28px 0 20px 0;" />
      <p style="font-size: 12px; color: #9CA3AF; text-align: center; margin: 0;">FamDoc — Private &amp; Encrypted Family Keepsake Vault</p>
    </div>
  </body>
</html>"#
    )
}
