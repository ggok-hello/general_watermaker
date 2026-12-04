//! 位图水印：图片隐写图片的载荷处理。
//!
//! 水印图 → 灰度 → 缩放 → Floyd–Steinberg 抖动二值化（1-bit 位图）→ 打包。
//! 选择 1-bit 抖动位图而非多比特灰度：DCT 域容量有限
//! （4000x4000 = 250kbit ≈ 31KB），同容量下 1-bit 位图可达约 176x176 且
//! 抗 JPEG 后仍可辨识；高保真灰度图请走 LSB 路线。

use crate::error::{Result, WmError};

/// 位图载荷头：宽 u16 LE + 高 u16 LE，后接按行 MSB-first 打包的位数据
pub const BITMAP_HEADER: usize = 4;

/// 打包位图为载荷字节（行 MSB-first，每行按字节对齐尾部补 0）
pub fn pack(width: u16, height: u16, bits: &[bool]) -> Vec<u8> {
    let bytes_per_row = (width as usize).div_ceil(8);
    let mut out = Vec::with_capacity(BITMAP_HEADER + bytes_per_row * height as usize);
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    for row in 0..height as usize {
        let mut b = 0u8;
        let mut bit_in_byte = 0u8;
        let mut row_bytes = Vec::with_capacity(bytes_per_row);
        for col in 0..width as usize {
            let idx = row * width as usize + col;
            if idx < bits.len() && bits[idx] {
                b |= 1 << (7 - bit_in_byte);
            }
            bit_in_byte += 1;
            if bit_in_byte == 8 {
                row_bytes.push(b);
                b = 0;
                bit_in_byte = 0;
            }
        }
        if bit_in_byte > 0 {
            row_bytes.push(b);
        }
        out.extend_from_slice(&row_bytes);
    }
    out
}

/// 解包位图载荷 → (宽, 高, 布尔位)
pub fn unpack(payload: &[u8]) -> Result<(u16, u16, Vec<bool>)> {
    if payload.len() < BITMAP_HEADER {
        return Err(WmError::InvalidPayload("bitmap payload too short".into()));
    }
    let width = u16::from_le_bytes([payload[0], payload[1]]);
    let height = u16::from_le_bytes([payload[2], payload[3]]);
    if width == 0 || height == 0 {
        return Err(WmError::InvalidPayload("bitmap zero dimension".into()));
    }
    let bytes_per_row = (width as usize).div_ceil(8);
    let expected = BITMAP_HEADER + bytes_per_row * height as usize;
    if payload.len() < expected {
        return Err(WmError::InvalidPayload(format!(
            "bitmap payload truncated: expect {expected}, got {}",
            payload.len()
        )));
    }
    let mut bits = Vec::with_capacity(width as usize * height as usize);
    for row in 0..height as usize {
        let base = BITMAP_HEADER + row * bytes_per_row;
        for col in 0..width as usize {
            let byte = payload[base + col / 8];
            bits.push((byte >> (7 - (col % 8))) & 1 == 1);
        }
    }
    Ok((width, height, bits))
}

/// Floyd–Steinberg 抖动二值化：灰度图 → 1-bit 位图（误差扩散，视觉保真最佳）
pub fn dither(gray: &image::GrayImage) -> Vec<bool> {
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    // 工作副本：误差扩散会就地修改
    let mut buf: Vec<i16> = gray.pixels().map(|p| p.0[0] as i16).collect();
    let mut bits = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            let old = buf[y * w + x];
            let new = if old >= 128 { 255 } else { 0 };
            bits[y * w + x] = new == 255;
            let err = old - new as i16;
            // 误差按 Floyd–Steinberg 核扩散到右/下邻域
            if x + 1 < w {
                buf[y * w + x + 1] = clamp127(buf[y * w + x + 1] + err * 7 / 16);
            }
            if y + 1 < h {
                if x > 0 {
                    buf[(y + 1) * w + x - 1] = clamp127(buf[(y + 1) * w + x - 1] + err * 3 / 16);
                }
                buf[(y + 1) * w + x] = clamp127(buf[(y + 1) * w + x] + err * 5 / 16);
                if x + 1 < w {
                    buf[(y + 1) * w + x + 1] = clamp127(buf[(y + 1) * w + x + 1] + err * 1 / 16);
                }
            }
        }
    }
    bits
}

#[inline]
fn clamp127(v: i16) -> i16 {
    v.clamp(0, 255)
}

/// 把位图（布尔位）还原为灰度图（0/255）
pub fn bits_to_gray(width: u16, height: u16, bits: &[bool]) -> image::GrayImage {
    image::GrayImage::from_fn(width as u32, height as u32, |x, y| {
        let idx = y as usize * width as usize + x as usize;
        if bits.get(idx).copied().unwrap_or(false) {
            image::Luma([255u8])
        } else {
            image::Luma([0u8])
        }
    })
}

/// 按目标尺寸自动计算合适的水印位图边长：
/// 取可用容量减去帧头与 ECC 开销后，能容纳的最大正方形位图。
/// 简化为按 payload 位容量（含 ECC 余量系数 1.35）估算。
pub fn suggest_size(capacity_bits: u64, ecc_overhead: f64) -> u16 {
    let usable = (capacity_bits as f64 / ecc_overhead) as u64;
    // usable = 4*8(头) + rows*ceil(w/8)*h ≈ w*h（宽≥16 时近似成立）
    let side = (usable as f64).sqrt().floor() as u64;
    side.clamp(16, 512) as u16
}

/// 水印图准备全流程（CLI/JNI 共用）：
/// 灰度图 → 缩放到 size×size（wm_width 为 None 时按容量自动定尺寸，
/// 过大则按容量比例收缩重试）→ Floyd–Steinberg 抖动 → 校验帧容量。
/// 返回（位图边长, 位数据）。
pub fn prepare_square(
    gray: &image::GrayImage,
    capacity_bits: u64,
    ecc: crate::types::EccMode,
    mut wm_width: Option<u16>,
) -> Result<(u16, Vec<bool>)> {
    loop {
        let size = wm_width
            .unwrap_or_else(|| suggest_size(capacity_bits, 1.35));
        let resized = image::imageops::resize(
            gray,
            size as u32,
            size as u32,
            image::imageops::FilterType::Triangle,
        );
        let bits = dither(&resized);
        let payload = pack(size, size, &bits);
        let frame = crate::frame::build_frame(
            crate::frame::PayloadType::Bitmap,
            ecc,
            0,
            &payload,
        )?;
        let frame_bits = frame.len() as u64 * 8;
        if frame_bits <= capacity_bits {
            return Ok((size, bits));
        }
        if wm_width.is_some() {
            return Err(WmError::TooSmall {
                needed_bits: frame_bits,
                available_bits: capacity_bits,
            });
        }
        let next = ((size as u64) * capacity_bits / frame_bits).max(16) as u16;
        if next >= size {
            return Err(WmError::TooSmall {
                needed_bits: frame_bits,
                available_bits: capacity_bits,
            });
        }
        wm_width = Some(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_unpack_roundtrip() {
        let bits: Vec<bool> = (0..32 * 16).map(|i| i % 3 == 0).collect();
        let packed = pack(32, 16, &bits);
        let (w, h, out) = unpack(&packed).unwrap();
        assert_eq!((w, h), (32, 16));
        assert_eq!(out, bits);
    }

    #[test]
    fn pack_row_alignment() {
        // 宽度非 8 倍数时行尾补零
        let bits = vec![true; 9 * 2]; // 9x2 位图
        let packed = pack(9, 2, &bits);
        assert_eq!(packed.len(), BITMAP_HEADER + 2 * 2);
        let (w, h, out) = unpack(&packed).unwrap();
        assert_eq!((w, h), (9, 2));
        assert!(out.iter().take(9).all(|&b| b));
    }

    #[test]
    fn dither_full_range() {
        // 全黑/全白图的抖动结果应确定性可预期
        let black = image::GrayImage::from_pixel(8, 8, image::Luma([0u8]));
        let bits = dither(&black);
        assert!(bits.iter().all(|&b| !b));
        let white = image::GrayImage::from_pixel(8, 8, image::Luma([255u8]));
        let bits = dither(&white);
        assert!(bits.iter().all(|&b| b));
    }

    #[test]
    fn unpack_rejects_garbage() {
        assert!(unpack(&[1, 2]).is_err());
        assert!(unpack(&[0, 0, 0, 0, 1, 2, 3]).is_err());
    }
}
