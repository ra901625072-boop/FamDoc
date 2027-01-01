//! MIME type, filename safety, and magic-byte signature validation
//! matching `backend/utils/mime_utils.py` and `backend/routers/files.py`.

use regex::Regex;
use std::sync::OnceLock;

pub const VIDEO_EXTENSIONS: &[&str] = &[
    ".mp4", ".m4v", ".webm", ".mkv", ".mov", ".qt", ".avi", ".wmv", ".asf", ".flv", ".f4v", ".3gp",
    ".3g2", ".mpg", ".mpeg", ".mpe", ".mp2", ".m1v", ".m2v", ".ts", ".mts", ".m2ts", ".ogv",
    ".vob", ".rm", ".rmvb", ".divx", ".h264", ".h265", ".hevc",
];

pub const DOCUMENT_EXTENSIONS: &[&str] = &[
    ".pdf", ".docx", ".doc", ".xlsx", ".xls", ".txt", ".pptx", ".ppt", ".csv",
];

pub const IMAGE_EXTENSIONS: &[&str] = &[
    ".jpg", ".jpeg", ".png", ".webp", ".gif", ".svg", ".bmp", ".tiff", ".ico",
];

pub fn safe_filename_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[\w\-. ()\[\]]+$").expect("valid filename regex"))
}

pub fn is_safe_filename(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= 255
        && !trimmed.contains("..")
        && safe_filename_regex().is_match(trimmed)
}

pub fn split_extension(filename: &str) -> (&str, String) {
    match filename.rfind('.') {
        Some(idx) if idx > 0 => (&filename[..idx], filename[idx..].to_ascii_lowercase()),
        _ => (filename, String::new()),
    }
}

pub fn is_allowed_extension(ext: &str) -> bool {
    DOCUMENT_EXTENSIONS.contains(&ext)
        || IMAGE_EXTENSIONS.contains(&ext)
        || VIDEO_EXTENSIONS.contains(&ext)
}

pub fn is_video_extension(ext: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&ext)
}

pub fn is_svg_file(filename: &str, mime_type: &str) -> bool {
    let (_, ext) = split_extension(filename);
    ext == ".svg" || mime_type.eq_ignore_ascii_case("image/svg+xml")
}

/// Validate magic-byte signatures against extension matching Python `validate_file_content_signature`.
/// Also rejects dangerous executable/script headers across video and image types.
pub fn validate_file_content_signature(content: &[u8], ext: &str) -> bool {
    let has_dangerous_header = content.starts_with(b"MZ")
        || content.starts_with(b"\x7fELF")
        || content.starts_with(b"#!/")
        || content.starts_with(b"<?php")
        || content.starts_with(b"<html")
        || content.starts_with(b"<!DOCTYPE");

    match ext {
        ".pdf" => content.starts_with(b"%PDF"),
        ".jpg" | ".jpeg" => content.starts_with(b"\xff\xd8\xff"),
        ".png" => content.starts_with(b"\x89PNG\r\n\x1a\n"),
        ".gif" => content.starts_with(b"GIF87a") || content.starts_with(b"GIF89a"),
        ".webp" => {
            content.len() >= 12 && content.starts_with(b"RIFF") && &content[8..12] == b"WEBP"
        }
        ".bmp" => content.starts_with(b"BM"),
        ".docx" | ".xlsx" | ".pptx" => content.starts_with(b"PK\x03\x04"),
        ".doc" | ".xls" | ".ppt" => content.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"),
        ".txt" => {
            let sample = &content[..content.len().min(4096)];
            std::str::from_utf8(sample).is_ok()
        }
        _ if is_video_extension(ext) => {
            if has_dangerous_header {
                return false;
            }
            match ext {
                ".mp4" | ".m4v" | ".mov" | ".qt" | ".3gp" | ".3g2" => {
                    if content.len() >= 8 {
                        let box_type = &content[4..8];
                        if matches!(
                            box_type,
                            b"ftyp"
                                | b"moov"
                                | b"wide"
                                | b"mdat"
                                | b"free"
                                | b"skip"
                                | b"pnot"
                                | b"styp"
                                | b"meta"
                                | b"uuid"
                        ) {
                            return true;
                        }
                    }
                    let sample = &content[..content.len().min(256)];
                    [
                        &b"ftyp"[..],
                        b"moov",
                        b"mdat",
                        b"wide",
                        b"styp",
                        b"free",
                        b"skip",
                        b"pnot",
                        b"qt  ",
                    ]
                    .iter()
                    .any(|atom| sample.windows(atom.len()).any(|w| w == *atom))
                }
                ".mkv" | ".webm" => content.starts_with(b"\x1a\x45\xdf\xa3"),
                ".avi" | ".divx" => {
                    content.len() >= 12
                        && content.starts_with(b"RIFF")
                        && (&content[8..12] == b"AVI " || &content[8..12] == b"AVIX")
                }
                ".wmv" | ".asf" => content.starts_with(
                    b"\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9\x00\xaa\x00\x62\xce\x6c",
                ),
                ".flv" | ".f4v" => content.starts_with(b"FLV"),
                ".mpg" | ".mpeg" | ".mpe" | ".m1v" | ".m2v" | ".vob" => {
                    content.starts_with(b"\x00\x00\x01\xba")
                        || content.starts_with(b"\x00\x00\x01\xb3")
                }
                ".ts" | ".mts" | ".m2ts" => content.starts_with(b"\x47"),
                ".ogv" => content.starts_with(b"OggS"),
                ".rm" | ".rmvb" => content.starts_with(b".RMF") || content.starts_with(b".ra\xfd"),
                _ => true,
            }
        }
        _ => !has_dangerous_header || ext == ".csv" || ext == ".svg",
    }
}

/// Detect MIME type and default extension from magic bytes (`backend/utils/mime_utils.py`).
pub fn detect_mime_from_bytes(content: &[u8]) -> Option<(&'static str, &'static str)> {
    if content.is_empty() {
        return None;
    }
    let header = &content[..content.len().min(32)];

    if header.len() >= 12 && header.starts_with(b"RIFF") && &header[8..12] == b"WEBP" {
        return Some(("image/webp", ".webp"));
    }
    if header[..header.len().min(16)]
        .windows(4)
        .any(|w| w == b"ftyp")
    {
        return Some(("video/mp4", ".mp4"));
    }
    if header.starts_with(b"PK\x03\x04") {
        return Some(("application/zip", ".zip"));
    }

    const SIGS: &[(&[u8], &str, &str)] = &[
        (b"\xff\xd8\xff", "image/jpeg", ".jpg"),
        (b"\x89PNG\r\n\x1a\n", "image/png", ".png"),
        (b"%PDF-", "application/pdf", ".pdf"),
        (b"GIF87a", "image/gif", ".gif"),
        (b"GIF89a", "image/gif", ".gif"),
        (b"BM", "image/bmp", ".bmp"),
        (b"\x1a\x45\xdf\xa3", "video/webm", ".webm"),
        (b"ID3", "audio/mpeg", ".mp3"),
        (b"\xff\xfb", "audio/mpeg", ".mp3"),
    ];

    for (magic, mime, ext) in SIGS {
        if header.starts_with(magic) {
            return Some((*mime, *ext));
        }
    }
    None
}

pub fn mime_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        ".jpg" | ".jpeg" => Some("image/jpeg"),
        ".png" => Some("image/png"),
        ".webp" => Some("image/webp"),
        ".gif" => Some("image/gif"),
        ".svg" => Some("image/svg+xml"),
        ".bmp" => Some("image/bmp"),
        ".ico" => Some("image/x-icon"),
        ".pdf" => Some("application/pdf"),
        ".zip" => Some("application/zip"),
        ".json" => Some("application/json"),
        ".txt" => Some("text/plain"),
        ".csv" => Some("text/csv"),
        ".html" => Some("text/html"),
        ".mp4" => Some("video/mp4"),
        ".webm" => Some("video/webm"),
        ".mov" => Some("video/quicktime"),
        ".mp3" => Some("audio/mpeg"),
        ".wav" => Some("audio/wav"),
        ".doc" => Some("application/msword"),
        ".docx" => Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        ".xls" => Some("application/vnd.ms-excel"),
        ".xlsx" => Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        _ => None,
    }
}

pub fn default_ext_for_mime(mime: &str) -> Option<&'static str> {
    match mime {
        "image/jpeg" | "image/jpg" => Some(".jpg"),
        "image/png" => Some(".png"),
        "image/webp" => Some(".webp"),
        "image/gif" => Some(".gif"),
        "image/svg+xml" => Some(".svg"),
        "image/bmp" => Some(".bmp"),
        "image/x-icon" => Some(".ico"),
        "application/pdf" => Some(".pdf"),
        "application/zip" | "application/x-zip-compressed" => Some(".zip"),
        "application/json" => Some(".json"),
        "text/plain" => Some(".txt"),
        "text/csv" => Some(".csv"),
        "text/html" => Some(".html"),
        "video/mp4" => Some(".mp4"),
        "video/webm" => Some(".webm"),
        "video/quicktime" => Some(".mov"),
        "audio/mpeg" => Some(".mp3"),
        "audio/wav" => Some(".wav"),
        "application/msword" => Some(".doc"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some(".docx"),
        "application/vnd.ms-excel" => Some(".xls"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some(".xlsx"),
        _ => None,
    }
}

pub fn resolve_download_filename_and_type(
    filename: &str,
    file_type: Option<&str>,
    content_head: Option<&[u8]>,
) -> (String, String) {
    let clean_name = if filename.trim().is_empty() {
        "document"
    } else {
        filename.trim()
    };
    let clean_type = file_type.unwrap_or("").trim().to_ascii_lowercase();

    let detected = content_head.and_then(detect_mime_from_bytes);
    let (_, current_ext) = split_extension(clean_name);

    let final_mime = if let Some((m, _)) = detected {
        m.to_string()
    } else if !clean_type.is_empty() && clean_type != "application/octet-stream" {
        clean_type
    } else if let Some(m) = mime_for_ext(&current_ext) {
        m.to_string()
    } else {
        mime_guess::from_path(clean_name)
            .first_raw()
            .unwrap_or("application/octet-stream")
            .to_string()
    };

    let target_ext = if current_ext.len() >= 2 {
        Some(current_ext.as_str())
    } else if let Some((_, ext)) = detected {
        Some(ext)
    } else {
        default_ext_for_mime(&final_mime)
    };

    let final_filename = match target_ext {
        Some(ext) if !clean_name.to_ascii_lowercase().ends_with(ext) => {
            format!("{clean_name}{ext}")
        }
        _ => clean_name.to_string(),
    };

    (final_filename, final_mime)
}

/// Sanitize filename used inside `Content-Disposition` header to prevent header injection.
pub fn sanitize_header_filename(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '"' | '\r' | '\n' | '\\'))
        .collect()
}
