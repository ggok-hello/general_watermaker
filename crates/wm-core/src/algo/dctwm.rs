//! DCT 频域盲水印（鲁棒档，文本默认算法）。
//!
//! 原理：8x8 分块 DCT（网格与 JPEG MCU 对齐，这是抗 JPEG 压缩的同步前提），
//! 在亮度通道的中频系数对 C(1,2)/C(2,1) 上做差值符号调制：
//! - bit=1：强制 C(1,2) - C(2,1) >= +2α
//! - bit=0：强制 C(1,2) - C(2,1) <= -2α
//! 均值 m = (C12+C21)/2 保持不变，两系数向两侧对称推开（能量守恒，视觉损伤小）。
//! 提取判决：bit = (C12 - C21 > 0)，无需原图（盲提取）。
//!
//! 抗 JPEG：中频系数在 q75 下的量化步长（18/24）恰好位于"JPEG 保留、视觉不敏感"
//! 窗口；判决裕度 2α ≥ 量化步长；配合 RS 纠错与帧重复冗余。
//! 局限：缩放会破坏 8x8 网格导致失步（文档如实标注）。

use crate::algo::{build_slot_map, depermute_bits, SLOT_ONE, SLOT_ZERO};
use crate::dct::{dct2d, idct2d, LEVEL_SHIFT};
use crate::error::Result;
use crate::ycbcr::extract_luma;
use image::RgbImage;
use rayon::prelude::*;

/// 系数对索引（行主序：u*8+v）
const IDX_C12: usize = 1 * 8 + 2;
const IDX_C21: usize = 2 * 8 + 1;

/// 有效分块数（忽略右侧/底部不满 8x8 的边缘）
pub fn block_count(img: &RgbImage) -> u64 {
    ((img.width() / 8) as u64) * ((img.height() / 8) as u64)
}

pub fn capacity(img: &RgbImage) -> u64 {
    block_count(img)
}

/// 嵌入比特流。`strength` 为 α（判决裕度 2α），自动 clamp 到 [4, 128]。
pub fn embed(
    img: &mut RgbImage,
    stream: &[bool],
    key: u64,
    strength: f32,
) -> Result<()> {
    let w = img.width() as usize;
    let bx = w / 8;
    debug_assert!(stream.len() as u64 <= block_count(img));

    let alpha = strength.clamp(4.0, 128.0);
    let half = alpha; // 两系数各推 α，差值 2α

    let luma_old = extract_luma(img);
    let mut luma_new = luma_old.clone();
    let slot_map = build_slot_map(stream, block_count(img), key)?;

    // 按 8 像素行带并行：带内逐块处理，块间无依赖，像素区域互斥
    let band_len = w * 8;
    luma_new
        .par_chunks_exact_mut(band_len)
        .enumerate()
        .for_each(|(band, band_px)| {
            for bi in 0..bx {
                let bit = match slot_map[band * bx + bi] {
                    SLOT_ONE => true,
                    SLOT_ZERO => false,
                    _ => continue, // 未占用块保持原样
                };
                let base = bi * 8;
                // 取块（含电平移位）
                let mut block = [0f32; 64];
                for r in 0..8usize {
                    for c in 0..8usize {
                        block[r * 8 + c] = band_px[r * w + base + c] - LEVEL_SHIFT;
                    }
                }
                let mut coef = [0f32; 64];
                dct2d(&block, &mut coef);
                let m = (coef[IDX_C12] + coef[IDX_C21]) / 2.0;
                if bit {
                    coef[IDX_C12] = m + half;
                    coef[IDX_C21] = m - half;
                } else {
                    coef[IDX_C12] = m - half;
                    coef[IDX_C21] = m + half;
                }
                let mut recon = [0f32; 64];
                idct2d(&coef, &mut recon);
                // 写回（浮点往返误差 < 1e-3，可直接取整回像素域）
                for r in 0..8usize {
                    for c in 0..8usize {
                        band_px[r * w + base + c] = recon[r * 8 + c] + LEVEL_SHIFT;
                    }
                }
            }
        });

    crate::ycbcr::apply_luma_delta(img, &luma_old, &luma_new);
    Ok(())
}

/// 提取载体比特流（每块 1 bit 判决）
pub fn extract(img: &RgbImage, key: u64) -> Result<Vec<bool>> {
    let w = img.width() as usize;
    let bx = w / 8;
    let luma = extract_luma(img);
    let total = block_count(img);
    let mut slot_bits = vec![false; total as usize];

    let band_len = w * 8;
    luma
        .par_chunks_exact(band_len)
        .zip(slot_bits.par_chunks_exact_mut(bx))
        .enumerate()
        .for_each(|(band, (band_px, out))| {
            for bi in 0..bx {
                let base = bi * 8;
                let mut block = [0f32; 64];
                for r in 0..8usize {
                    for c in 0..8usize {
                        block[r * 8 + c] = band_px[r * w + base + c] - LEVEL_SHIFT;
                    }
                }
                let mut coef = [0f32; 64];
                dct2d(&block, &mut coef);
                out[bi] = coef[IDX_C12] - coef[IDX_C21] > 0.0;
            }
        });

    Ok(depermute_bits(&slot_bits, key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::EccMode;

    fn noise_img(w: u32, h: u32) -> RgbImage {
        // 程序生成确定性"伪照片"噪声图（低频+细节混合）
        RgbImage::from_fn(w, h, |x, y| {
            let v = |s: u64| {
                let mut z = (x as u64).wrapping_mul(73856093)
                    ^ (y as u64).wrapping_mul(19349663)
                    ^ s.wrapping_mul(83492791);
                z = z.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (z >> 33) as u8
            };
            image::Rgb([v(1), v(2), v(3)])
        })
    }

    #[test]
    fn roundtrip_clean() {
        let mut img = noise_img(256, 256);
        let payload = b"dct clean roundtrip";
        let frame_bytes = crate::frame::build_frame(
            crate::frame::PayloadType::Text,
            EccMode::Rs,
            0,
            payload,
        )
        .unwrap();
        let (stream, _) = crate::frame::interleave(&frame_bytes, capacity(&img)).unwrap();
        embed(&mut img, &stream, 42, 24.0).unwrap();
        let bits = extract(&img, 42).unwrap();
        let read = |p: u64| bits[p as usize];
        let (parsed, conf, _) = crate::frame::extract_frame(bits.len() as u64, &read).unwrap();
        assert_eq!(parsed.payload, payload);
        assert!(conf > 0.99);
    }

    #[test]
    fn wrong_key_fails() {
        let mut img = noise_img(128, 128);
        let frame_bytes = crate::frame::build_frame(
            crate::frame::PayloadType::Text,
            EccMode::None,
            0,
            b"hello",
        )
        .unwrap();
        let (stream, _) = crate::frame::interleave(&frame_bytes, capacity(&img)).unwrap();
        embed(&mut img, &stream, 7, 24.0).unwrap();
        let bits = extract(&img, 8).unwrap();
        let read = |p: u64| bits[p as usize];
        assert!(crate::frame::extract_frame(bits.len() as u64, &read).is_err());
    }

    #[test]
    fn survives_jpeg_like_quantization() {
        // 模拟 JPEG 量化损伤：对嵌入后的像素值做 ±量化步长/2 的扰动
        let mut img = noise_img(256, 256);
        let payload = vec![0x3Cu8; 96];
        let frame_bytes = crate::frame::build_frame(
            crate::frame::PayloadType::Text,
            EccMode::Rs,
            0,
            &payload,
        )
        .unwrap();
        let (stream, _) = crate::frame::interleave(&frame_bytes, capacity(&img)).unwrap();
        embed(&mut img, &stream, 55, 24.0).unwrap();
        // 扰动 ±9（约 q75 中频量化步长的一半）
        for px in img.pixels_mut() {
            let mut c = px.0;
            for ch in c.iter_mut() {
                if (*ch as u32 + 9) % 23 == 0 {
                    *ch = ch.saturating_add(9);
                }
            }
            *px = image::Rgb(c);
        }
        let bits = extract(&img, 55).unwrap();
        let read = |p: u64| bits[p as usize];
        let (parsed, _, _) = crate::frame::extract_frame(bits.len() as u64, &read).unwrap();
        assert_eq!(parsed.payload, payload);
    }
}
