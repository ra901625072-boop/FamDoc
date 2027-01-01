//! Wire-compatible cryptography matching Python `backend/utils/crypto.py` and `backend/auth.py`.
//! Pure Rust / RustCrypto implementation (zero OpenSSL dependency).

use aes::Aes128;
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use chrono::{Duration, Utc};
use hmac::{Hmac, Mac};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

type Aes128CbcEnc = cbc::Encryptor<Aes128>;
type Aes128CbcDec = cbc::Decryptor<Aes128>;
type HmacSha256 = Hmac<Sha256>;

/// Fernet symmetric cipher matching Python `cryptography.fernet.Fernet` byte-for-byte.
#[derive(Clone)]
pub struct FernetCipher {
    signing_key: [u8; 16],
    encryption_key: [u8; 16],
}

impl FernetCipher {
    /// Derive key exactly as `backend/utils/crypto.py`:
    /// - If `STORAGE_CONFIG_ENCRYPTION_KEY` is present and decodes (urlsafe-b64) to 32 bytes, use it directly.
    /// - If present but not valid 32-byte urlsafe-b64, take SHA-256 of the raw UTF-8 string.
    /// - Otherwise, take SHA-256 of `JWT_SECRET`.
    pub fn from_env_values(encryption_key: Option<&str>, jwt_secret: &str) -> Self {
        let key_bytes: [u8; 32] = if let Some(raw) = encryption_key.filter(|s| !s.is_empty()) {
            let decoded = URL_SAFE
                .decode(raw.as_bytes())
                .or_else(|_| URL_SAFE_NO_PAD.decode(raw.as_bytes()));
            match decoded {
                Ok(b) if b.len() == 32 => b.try_into().expect("32 bytes"),
                _ => Sha256::digest(raw.as_bytes()).into(),
            }
        } else {
            Sha256::digest(jwt_secret.as_bytes()).into()
        };

        let mut signing_key = [0u8; 16];
        let mut encryption_key = [0u8; 16];
        signing_key.copy_from_slice(&key_bytes[..16]);
        encryption_key.copy_from_slice(&key_bytes[16..]);

        Self {
            signing_key,
            encryption_key,
        }
    }

    /// Encrypt arbitrary bytes into a Fernet token (URL-safe base64 with `=` padding).
    pub fn encrypt_bytes(&self, plaintext: &[u8]) -> String {
        let timestamp = Utc::now().timestamp() as u64;
        let mut iv = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut iv);
        self.encrypt_with_params(plaintext, timestamp, iv)
    }

    pub fn encrypt_with_params(&self, plaintext: &[u8], timestamp: u64, iv: [u8; 16]) -> String {
        let ciphertext = Aes128CbcEnc::new(&self.encryption_key.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(plaintext);

        let mut msg = Vec::with_capacity(1 + 8 + 16 + ciphertext.len() + 32);
        msg.push(0x80);
        msg.extend_from_slice(&timestamp.to_be_bytes());
        msg.extend_from_slice(&iv);
        msg.extend_from_slice(&ciphertext);

        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.signing_key).expect("valid key");
        mac.update(&msg);
        let tag = mac.finalize().into_bytes();
        msg.extend_from_slice(&tag);

        URL_SAFE.encode(&msg)
    }

    /// Decrypt a Python-compatible Fernet token (no TTL enforced, matching Python `Fernet.decrypt()`).
    pub fn decrypt_bytes(&self, token: &str) -> Result<Vec<u8>, String> {
        let raw = URL_SAFE
            .decode(token.trim().as_bytes())
            .map_err(|e| format!("invalid base64: {e}"))?;

        // Minimum size: version(1) + ts(8) + iv(16) + block(16) + hmac(32) = 73 bytes
        if raw.len() < 73 || raw[0] != 0x80 {
            return Err("invalid fernet token format".to_string());
        }

        let payload_end = raw.len() - 32;
        let signed_part = &raw[..payload_end];
        let tag = &raw[payload_end..];

        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.signing_key).expect("valid key");
        mac.update(signed_part);
        let expected = mac.finalize().into_bytes();

        if expected.as_slice().ct_eq(tag).unwrap_u8() != 1 {
            return Err("invalid fernet signature".to_string());
        }

        let iv: [u8; 16] = raw[9..25].try_into().expect("16 bytes");
        let ciphertext = &raw[25..payload_end];
        if ciphertext.is_empty() || ciphertext.len() % 16 != 0 {
            return Err("invalid fernet ciphertext length".to_string());
        }

        Aes128CbcDec::new(&self.encryption_key.into(), &iv.into())
            .decrypt_padded_vec_mut::<Pkcs7>(ciphertext)
            .map_err(|e| format!("fernet padding error: {e}"))
    }

    /// Encrypt JSON config object matching Python `encrypt_config(dict)`.
    pub fn encrypt_config(&self, config: &serde_json::Value) -> String {
        match config {
            serde_json::Value::Null => String::new(),
            serde_json::Value::Object(m) if m.is_empty() => String::new(),
            _ => match serde_json::to_vec(config) {
                Ok(bytes) => self.encrypt_bytes(&bytes),
                Err(e) => {
                    tracing::error!("Error encrypting storage config: {e}");
                    String::new()
                }
            },
        }
    }

    /// Decrypt JSON config matching Python `decrypt_config(token)` with legacy plaintext JSON fallback.
    pub fn decrypt_config(&self, token: &str) -> serde_json::Value {
        if token.is_empty() {
            return serde_json::json!({});
        }
        if let Ok(plain) = self.decrypt_bytes(token) {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&plain) {
                return val;
            }
        } else {
            tracing::warn!(
                "Decryption of storage config failed; falling back to plaintext JSON check."
            );
        }
        serde_json::from_str::<serde_json::Value>(token).unwrap_or_else(|e| {
            tracing::error!("Error parsing storage config as plaintext JSON: {e}");
            serde_json::json!({})
        })
    }
}

/// Hash password using bcrypt (compatible with Python `$2b$` hashes).
pub fn hash_password(password: &str) -> Result<String, String> {
    bcrypt::hash(password, bcrypt::DEFAULT_COST).map_err(|e| format!("bcrypt hash error: {e}"))
}

/// Verify plaintext password against existing `$2b$` / `$2a$` / `$2y$` bcrypt hash.
pub fn verify_password(plain_password: &str, hashed_password: &str) -> bool {
    if hashed_password.is_empty() {
        return false;
    }
    bcrypt::verify(plain_password, hashed_password).unwrap_or(false)
}

/// SHA-256 hex digest of UTF-8 input.
pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

/// Uppercase hyphen-stripped SHA-256 lookup hash for family secret codes.
pub fn hash_family_secret_code_lookup(secret_code: &str) -> String {
    let normalized = secret_code.replace('-', "").to_uppercase();
    sha256_hex(&normalized)
}

/// OTP hash matching Python `SHA-256("{otp.strip()}:{JWT_SECRET}")`.
pub fn hash_otp_code(otp: &str, jwt_secret: &str) -> String {
    sha256_hex(&format!("{}:{}", otp.trim(), jwt_secret))
}

/// Join-family OTP hash scoped to `(email, family_id)` so codes cannot be replayed across families or password reset.
pub fn hash_join_otp_code(otp: &str, email: &str, family_id: &str, jwt_secret: &str) -> String {
    sha256_hex(&format!(
        "join_family:{}:{}:{}:{}",
        otp.trim(),
        email.trim().to_ascii_lowercase(),
        family_id.trim(),
        jwt_secret
    ))
}

/// Verify join-family OTP hash using constant-time comparison.
pub fn verify_join_otp_code(
    input_otp: &str,
    email: &str,
    family_id: &str,
    otp_code_hash: &str,
    jwt_secret: &str,
) -> bool {
    if input_otp.is_empty() || otp_code_hash.is_empty() {
        return false;
    }
    let expected = hash_join_otp_code(input_otp, email, family_id, jwt_secret);
    constant_time_eq(otp_code_hash, &expected)
}

/// Constant-time comparison of two UTF-8 strings.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).unwrap_u8() == 1
}

/// Verify OTP hash (or legacy cleartext `otp_code`) using constant-time comparison.
pub fn verify_otp_code(
    input_otp: &str,
    otp_code_hash: Option<&str>,
    legacy_otp_code: Option<&str>,
    jwt_secret: &str,
) -> bool {
    if input_otp.is_empty() {
        return false;
    }
    let expected = hash_otp_code(input_otp, jwt_secret);
    if let Some(hash) = otp_code_hash.filter(|s| !s.is_empty()) {
        return constant_time_eq(hash, &expected);
    }
    if let Some(legacy) = legacy_otp_code.filter(|s| !s.is_empty()) {
        return constant_time_eq(legacy.trim(), input_otp.trim());
    }
    false
}

/// JWT claims supporting both `session` and `file_preview` scopes (plus legacy tokens).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JwtClaims {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jti: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    pub exp: usize,
}

pub fn create_session_token(
    jwt_secret: &str,
    algorithm: &str,
    email: &str,
    user_id: i64,
    role: &str,
    client_type: &str,
    expires_delta: Option<Duration>,
) -> Result<(String, String), String> {
    let alg = parse_algorithm(algorithm)?;
    let jti = uuid::Uuid::new_v4().to_string();
    let exp = (Utc::now() + expires_delta.unwrap_or_else(|| Duration::days(365 * 100))).timestamp()
        as usize;

    let claims = JwtClaims {
        sub: Some(email.to_string()),
        id: Some(user_id),
        user_id: None,
        role: Some(role.to_string()),
        client_type: Some(client_type.to_string()),
        scope: Some("session".to_string()),
        file_id: None,
        family_id: None,
        jti: Some(jti.clone()),
        sid: None,
        exp,
    };

    let token = encode(
        &Header::new(alg),
        &claims,
        &EncodingKey::from_secret(jwt_secret.as_bytes()),
    )
    .map_err(|e| format!("jwt encode error: {e}"))?;
    Ok((token, jti))
}

/// Creates a persistent session token backed by a server-side `user_sessions.session_id`.
/// Does not expire until explicitly revoked via logout, password reset, or member removal.
pub fn create_persistent_session_token(
    jwt_secret: &str,
    algorithm: &str,
    email: &str,
    user_id: i64,
    role: &str,
    client_type: &str,
) -> Result<(String, String, String), String> {
    let alg = parse_algorithm(algorithm)?;
    let jti = uuid::Uuid::new_v4().to_string();
    let sid = uuid::Uuid::new_v4().to_string();
    let exp = (Utc::now() + Duration::days(365 * 100)).timestamp() as usize;

    let claims = JwtClaims {
        sub: Some(email.to_string()),
        id: Some(user_id),
        user_id: None,
        role: Some(role.to_string()),
        client_type: Some(client_type.to_string()),
        scope: Some("session".to_string()),
        file_id: None,
        family_id: None,
        jti: Some(jti.clone()),
        sid: Some(sid.clone()),
        exp,
    };

    let token = encode(
        &Header::new(alg),
        &claims,
        &EncodingKey::from_secret(jwt_secret.as_bytes()),
    )
    .map_err(|e| format!("jwt encode error: {e}"))?;
    Ok((token, jti, sid))
}

pub fn create_file_access_token(
    jwt_secret: &str,
    algorithm: &str,
    file_id: i64,
    user_id: i64,
) -> Result<String, String> {
    create_file_access_token_scoped(jwt_secret, algorithm, file_id, user_id, None)
}

pub fn create_file_access_token_scoped(
    jwt_secret: &str,
    algorithm: &str,
    file_id: i64,
    user_id: i64,
    family_id: Option<&str>,
) -> Result<String, String> {
    let alg = parse_algorithm(algorithm)?;
    let exp = (Utc::now() + Duration::hours(2)).timestamp() as usize;
    let claims = JwtClaims {
        sub: None,
        id: None,
        user_id: Some(user_id),
        role: None,
        client_type: None,
        scope: Some("file_preview".to_string()),
        file_id: Some(file_id),
        family_id: family_id.map(|s| s.to_string()),
        jti: Some(uuid::Uuid::new_v4().to_string()),
        sid: None,
        exp,
    };

    encode(
        &Header::new(alg),
        &claims,
        &EncodingKey::from_secret(jwt_secret.as_bytes()),
    )
    .map_err(|e| format!("jwt encode error: {e}"))
}

pub fn decode_token(
    token: &str,
    jwt_secret: &str,
    algorithm: &str,
) -> Result<JwtClaims, jsonwebtoken::errors::Error> {
    let alg = parse_algorithm(algorithm).unwrap_or(Algorithm::HS256);
    let mut validation = Validation::new(alg);
    validation.validate_exp = true;
    validation.leeway = 5;
    decode::<JwtClaims>(
        token,
        &DecodingKey::from_secret(jwt_secret.as_bytes()),
        &validation,
    )
    .map(|data| data.claims)
}

/// Encode an OAuth CSRF `state` token WITHOUT embedding `client_secret` in the URL.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthStateClaims {
    pub family_id: String,
    pub user_id: i64,
    pub action: String,
    pub nonce: String,
    pub exp: usize,
}

pub fn create_oauth_state_token(
    jwt_secret: &str,
    algorithm: &str,
    family_id: &str,
    user_id: i64,
    action: &str,
) -> Result<String, String> {
    let alg = parse_algorithm(algorithm)?;
    let claims = OAuthStateClaims {
        family_id: family_id.to_string(),
        user_id,
        action: action.to_string(),
        nonce: uuid::Uuid::new_v4().to_string(),
        exp: (Utc::now() + Duration::seconds(600)).timestamp() as usize,
    };
    encode(
        &Header::new(alg),
        &claims,
        &EncodingKey::from_secret(jwt_secret.as_bytes()),
    )
    .map_err(|e| format!("oauth state jwt error: {e}"))
}

pub fn decode_oauth_state_token(
    token: &str,
    jwt_secret: &str,
    algorithm: &str,
) -> Result<OAuthStateClaims, jsonwebtoken::errors::Error> {
    let alg = parse_algorithm(algorithm).unwrap_or(Algorithm::HS256);
    let validation = Validation::new(alg);
    decode::<OAuthStateClaims>(
        token,
        &DecodingKey::from_secret(jwt_secret.as_bytes()),
        &validation,
    )
    .map(|data| data.claims)
}

fn parse_algorithm(alg: &str) -> Result<Algorithm, String> {
    match alg.to_uppercase().as_str() {
        "HS256" => Ok(Algorithm::HS256),
        "HS384" => Ok(Algorithm::HS384),
        "HS512" => Ok(Algorithm::HS512),
        other => Err(format!("Unsupported JWT algorithm: {other}")),
    }
}
