//! 图像编解码封装：字节流 ↔ RgbImage。所有解码统一转 Rgb8（比 Rgba8 少 1 字节/像素）。

use crate::error::{Result, WmError};
use crate::types::OutputFormat;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, RgbImage};
use std::io::Cursor;

/// 从字节流解码图像（自动探测 PNG/JPEG/WebP 格式）
pub fn decode_rgb(bytes: &[u8]) -> Result<RgbImage> {
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| WmError::Decode(format!("read image: {e}")))?;
    let img = reader
        .decode()
        .map_err(|e| WmError::Decode(format!("decode image: {e}")))?;
    Ok(img.to_rgb8())
}

/// 编码 RgbImage 到目标格式字节流。
/// PNG 使用快速压缩档（fdeflate），JPEG 可指定质量（1-100）。
pub fn encode_rgb(img: &RgbImage, format: OutputFormat, quality: u8) -> Result<Vec<u8>> {
    let (w, h) = (img.width(), img.height());
    let raw = img.as_raw();
    let mut out = Cursor::new(Vec::with_capacity(raw.len() / 2));
    match format {
        OutputFormat::Png => {
            let encoder = image::codecs::png::PngEncoder::new_with_quality(
                &mut out,
                image::codecs::png::CompressionType::Fast,
                image::codecs::png::FilterType::Adaptive,
            );
            encoder
                .write_image(raw, w, h, ExtendedColorType::Rgb8)
                .map_err(|e| WmError::Encode(format!("png encode: {e}")))?;
        }
        OutputFormat::Jpeg => {
            let q = quality.clamp(1, 100);
            let encoder =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q);
            encoder
                .write_image(raw, w, h, ExtendedColorType::Rgb8)
                .map_err(|e| WmError::Encode(format!("jpeg encode: {e}")))?;
        }
    }
    Ok(out.into_inner())
}

/// 从字节流解码水印图并灰度化
pub fn decode_gray(bytes: &[u8]) -> Result<image::GrayImage> {
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| WmError::Decode(format!("read watermark: {e}")))?;
    let img = reader
        .decode()
        .map_err(|e| WmError::Decode(format!("decode watermark: {e}")))?;
    Ok(img.to_luma8())
}

/// 判断图像字节流的实际格式（用于报告）
pub fn detect_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpeg")
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}
