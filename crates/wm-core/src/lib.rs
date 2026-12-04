//! # wm-core — 隐藏水印核心算法库
//!
//! 纯函数式核心：所有入口只操作内存中的 `RgbImage` 与字节载荷，
//! 不做文件 IO、无全局状态。CLI / JNI / gRPC 三种产物共用同一套算法。
//!
//! 支持的算法：
//! - [`types::Algo::Lsb`]：像素域最低有效位，最快，仅适合无损传输
//! - [`types::Algo::Dct`]：8x8 分块 DCT 频域，抗 JPEG 压缩（鲁棒档）
//!
//! 典型用法：
//! ```no_run
//! use wm_core::{embed_text, extract_text, EmbedParams, ExtractParams};
//!
//! # let mut img: image::RgbImage = todo!();
//! let params = EmbedParams::default(); // DCT + RS 纠错
//! let report = embed_text(&mut img, "UID:10086", &params).unwrap();
//!
//! let (text, info) = extract_text(&img, &ExtractParams::default()).unwrap();
//! assert_eq!(text, "UID:10086");
//! ```

pub mod algo;
pub mod bitmap;
pub mod dct;
pub mod ecc;
pub mod error;
pub mod frame;
pub mod imageio;
pub mod perm;
pub mod types;
pub mod ycbcr;

pub use error::{Result, WmError};
pub use types::{
    Algo, EccMode, EmbedParams, EmbedReport, ExtractParams, ExtractReport, OutputFormat,
};
pub use image::RgbImage;

/// 计算载体对指定算法的可用容量（bit）
pub fn capacity(img: &RgbImage, algo: Algo, lsb_depth: u8) -> u64 {
    match algo {
        Algo::Lsb => algo::lsb::capacity(img, lsb_depth),
        Algo::Dct => algo::dctwm::capacity(img),
    }
}

fn validate_depth(depth: u8) -> Result<()> {
    match depth {
        1 | 2 => Ok(()),
        _ => Err(WmError::BadParams(format!(
            "lsb_depth must be 1 or 2, got {depth}"
        ))),
    }
}

/// 统一嵌入入口：构建帧 → 交织重复 → 分发到算法层
fn embed_payload(
    img: &mut RgbImage,
    payload_type: frame::PayloadType,
    payload: &[u8],
    p: &EmbedParams,
) -> Result<EmbedReport> {
    validate_depth(p.lsb_depth)?;
    if img.width() == 0 || img.height() == 0 {
        return Err(WmError::BadParams("empty image".into()));
    }

    let mut flags = 0u8;
    if p.key != 0 {
        flags |= frame::FLAG_PERMUTED;
    }
    if p.algo == Algo::Lsb && p.lsb_depth == 2 {
        flags |= frame::FLAG_LSB_DUAL;
    }

    let f = frame::build_frame(payload_type, p.ecc, flags, payload)?;
    let cap = capacity(img, p.algo, p.lsb_depth);
    let (stream, repeats) = frame::interleave(&f, cap)?;

    match p.algo {
        Algo::Lsb => algo::lsb::embed(img, &stream, p.key, p.lsb_depth)?,
        Algo::Dct => algo::dctwm::embed(img, &stream, p.key, p.strength)?,
    }

    Ok(EmbedReport {
        capacity_bits: cap,
        used_bits: stream.len() as u64,
        repeats,
        blocks_used: stream.len() as u64,
    })
}

/// 统一提取入口：算法层还原比特 → 帧解析
fn extract_payload_frame(img: &RgbImage, p: &ExtractParams) -> Result<(frame::ParsedFrame, f32, u32)> {
    validate_depth(p.lsb_depth)?;
    let bits = match p.algo {
        Algo::Lsb => algo::lsb::extract(img, p.key, p.lsb_depth)?,
        Algo::Dct => algo::dctwm::extract(img, p.key)?,
    };
    let read = |i: u64| bits[i as usize];
    frame::extract_frame(bits.len() as u64, &read)
}

/// 嵌入文本水印（UTF-8，支持中文）。空文本拒绝。
pub fn embed_text(img: &mut RgbImage, text: &str, p: &EmbedParams) -> Result<EmbedReport> {
    if text.is_empty() {
        return Err(WmError::BadParams("text must not be empty".into()));
    }
    let payload = text.as_bytes();
    embed_payload(img, frame::PayloadType::Text, payload, p)
}

/// 提取文本水印
pub fn extract_text(img: &RgbImage, p: &ExtractParams) -> Result<(String, ExtractReport)> {
    let (frame, confidence, repeats) = extract_payload_frame(img, p)?;
    if frame.payload_type != frame::PayloadType::Text {
        return Err(WmError::InvalidPayload(
            "payload is a bitmap, not text (wrong extract kind?)".into(),
        ));
    }
    let text = String::from_utf8(frame.payload)
        .map_err(|e| WmError::InvalidPayload(format!("payload is not valid utf-8: {e}")))?;
    Ok((
        text,
        ExtractReport {
            confidence,
            corrected_errors: frame.corrected,
            repeats,
        },
    ))
}

/// 嵌入位图水印（图片隐写图片）。位图尺寸上限 512x512（帧容量校验兜底）。
pub fn embed_bitmap(
    img: &mut RgbImage,
    width: u16,
    height: u16,
    bits: &[bool],
    p: &EmbedParams,
) -> Result<EmbedReport> {
    if (width as u64) * (height as u64) != bits.len() as u64 {
        return Err(WmError::BadParams(format!(
            "bits length {} != {}x{}",
            bits.len(),
            width,
            height
        )));
    }
    let payload = bitmap::pack(width, height, bits);
    embed_payload(img, frame::PayloadType::Bitmap, &payload, p)
}

/// 提取位图水印，返回（宽, 高, 位）
pub fn extract_bitmap(
    img: &RgbImage,
    p: &ExtractParams,
) -> Result<(u16, u16, Vec<bool>, ExtractReport)> {
    let (frame, confidence, repeats) = extract_payload_frame(img, p)?;
    if frame.payload_type != frame::PayloadType::Bitmap {
        return Err(WmError::InvalidPayload(
            "payload is text, not a bitmap (wrong extract kind?)".into(),
        ));
    }
    let (w, h, bits) = bitmap::unpack(&frame.payload)?;
    Ok((
        w,
        h,
        bits,
        ExtractReport {
            confidence,
            corrected_errors: frame.corrected,
            repeats,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grad_img(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8])
        })
    }

    #[test]
    fn text_roundtrip_dct_default_params() {
        let mut img = grad_img(512, 512);
        let report = embed_text(&mut img, "版权所有 UID:10086", &EmbedParams::default()).unwrap();
        assert!(report.used_bits > 0);
        let (text, info) = extract_text(&img, &ExtractParams::default()).unwrap();
        assert_eq!(text, "版权所有 UID:10086");
        assert!(info.confidence > 0.9);
    }

    #[test]
    fn text_roundtrip_lsb() {
        let mut img = grad_img(300, 200);
        let p = EmbedParams {
            algo: Algo::Lsb,
            ecc: EccMode::None,
            ..Default::default()
        };
        embed_text(&mut img, "lsb-test", &p).unwrap();
        let (text, _) = extract_text(&img, &ExtractParams { algo: Algo::Lsb, ..Default::default() }).unwrap();
        assert_eq!(text, "lsb-test");
    }

    #[test]
    fn too_small_image_rejected() {
        let mut tiny = grad_img(8, 8);
        let r = embed_text(&mut tiny, "this payload is far too long for 1 dct block", &EmbedParams::default());
        assert!(matches!(r, Err(WmError::TooSmall { .. })));
    }

    #[test]
    fn empty_text_rejected() {
        let mut img = grad_img(64, 64);
        assert!(embed_text(&mut img, "", &EmbedParams::default()).is_err());
    }
}
