use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, Rgb, RgbImage};
use std::io::Cursor;

/// Generate a 320x320 Lanczos JPEG thumbnail (quality=72) with RGB white-background flattening
/// and basic JPEG EXIF orientation support.
pub fn generate_thumbnail_jpeg(raw: &[u8]) -> Result<Vec<u8>, String> {
    let orientation = read_jpeg_exif_orientation(raw).unwrap_or(1);
    let mut img = image::load_from_memory(raw).map_err(|e| format!("image decode error: {e}"))?;

    img = apply_exif_orientation(img, orientation);
    let thumb = img.resize(320, 320, FilterType::Lanczos3);

    // Flatten alpha channel onto white background matching Python Pillow thumbnailer
    let rgb = match thumb {
        DynamicImage::ImageRgb8(r) => r,
        other => {
            let rgba = other.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut out = RgbImage::new(w, h);
            for (x, y, px) in rgba.enumerate_pixels() {
                let a = px[3] as f32 / 255.0;
                let inv = 1.0 - a;
                let r = (px[0] as f32 * a + 255.0 * inv).round() as u8;
                let g = (px[1] as f32 * a + 255.0 * inv).round() as u8;
                let b = (px[2] as f32 * a + 255.0 * inv).round() as u8;
                out.put_pixel(x, y, Rgb([r, g, b]));
            }
            out
        }
    };

    let mut out = Vec::new();
    let mut cursor = Cursor::new(&mut out);
    let mut encoder = JpegEncoder::new_with_quality(&mut cursor, 72);
    encoder
        .encode_image(&DynamicImage::ImageRgb8(rgb))
        .map_err(|e| format!("jpeg encode error: {e}"))?;
    Ok(out)
}

fn apply_exif_orientation(img: DynamicImage, orientation: u16) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// Minimal zero-dependency JPEG APP1 EXIF Orientation tag (0x0112) reader.
fn read_jpeg_exif_orientation(data: &[u8]) -> Option<u16> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            return None;
        }
        let marker = data[i + 1];
        i += 2;
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        let seg_len = u16::from_be_bytes([data[i], data[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > data.len() {
            return None;
        }
        if marker == 0xE1 && seg_len >= 14 && &data[i + 2..i + 8] == b"Exif\0\0" {
            let tiff = &data[i + 8..i + seg_len];
            if tiff.len() < 8 {
                return None;
            }
            let le = match &tiff[0..2] {
                b"II" => true,
                b"MM" => false,
                _ => return None,
            };
            let read_u16 = |off: usize| -> Option<u16> {
                let s = tiff.get(off..off + 2)?;
                Some(if le {
                    u16::from_le_bytes([s[0], s[1]])
                } else {
                    u16::from_be_bytes([s[0], s[1]])
                })
            };
            let read_u32 = |off: usize| -> Option<u32> {
                let s = tiff.get(off..off + 4)?;
                Some(if le {
                    u32::from_le_bytes([s[0], s[1], s[2], s[3]])
                } else {
                    u32::from_be_bytes([s[0], s[1], s[2], s[3]])
                })
            };
            let ifd0 = read_u32(4)? as usize;
            let count = read_u16(ifd0)? as usize;
            for entry in 0..count {
                let off = ifd0 + 2 + entry * 12;
                if read_u16(off)? == 0x0112 {
                    return read_u16(off + 8);
                }
            }
            return None;
        }
        i += seg_len;
    }
    None
}
