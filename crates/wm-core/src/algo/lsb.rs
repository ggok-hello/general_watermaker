//! LSB（最低有效位）像素域隐写：性能最高档。
//!
//! 仅修改 RGB 通道字节低位（Alpha 不动）。深度 1 时每字节嵌 1 bit（PSNR≈51dB），
//! 深度 2 时每字节嵌 2 bit（容量翻倍，PSNR 下降约 6dB）。
//!
//! 明确局限：任何有损重压缩（转 JPEG、缩放）都会破坏数据，
//! 仅适合无损通道（PNG / 无损 WebP）的传输不改图场景。

use crate::algo::{build_slot_map, depermute_bits, SLOT_ONE};
use crate::error::Result;
use crate::frame;
use image::RgbImage;
use rayon::prelude::*;

/// 载体容量（bit）= 通道字节数 × 深度
pub fn capacity(img: &RgbImage, depth: u8) -> u64 {
    (img.as_raw().len() as u64) * depth.max(1) as u64
}

/// slot p → (字节下标, 位掩码, 移位量)
#[inline]
#[cfg(test)]
fn slot_layout(p: u64, depth: u8) -> (usize, u8, u8) {
    let d = depth as u64;
    let byte = (p / d) as usize;
    let sub = (p % d) as u8;
    let shift = 8 - depth - sub * depth;
    let mask = ((1u16 << depth) - 1) as u8;
    (byte, mask, shift)
}

/// 嵌入比特流到图像（原地修改）。`stream` 长度必须 ≤ capacity。
pub fn embed(img: &mut RgbImage, stream: &[bool], key: u64, depth: u8) -> Result<()> {
    let raw = img.as_mut_raw();
    let n = (raw.len() * depth as usize) as u64;
    debug_assert!(stream.len() as u64 <= n);

    // 先构建 slot 映射（流短，开销可忽略），再按字节写入。
    // 深度 1：slot 与字节一一对应，写入互斥，可并行；
    // 深度 2：同一字节的两个 slot 可能来自不同流位置，必须按字节聚合写入。
    let slot_map = build_slot_map(stream, n, key)?;
    if depth == 1 {
        raw.par_iter_mut().enumerate().for_each(|(i, b)| match slot_map[i] {
            crate::algo::SLOT_ZERO => *b &= !1,
            SLOT_ONE => *b |= 1,
            _ => {}
        });
    } else {
        raw.iter_mut().enumerate().for_each(|(i, b)| {
            let s0 = slot_map[i * 2];
            let s1 = slot_map[i * 2 + 1];
            let mut v = *b & 0b1111_1100;
            if s0 == SLOT_ONE {
                v |= 0b0000_0010;
            }
            if s1 == SLOT_ONE {
                v |= 0b0000_0001;
            }
            *b = v;
        });
    }
    Ok(())
}

/// 从图像提取载体比特流（按置换方向还原）
pub fn extract(img: &RgbImage, key: u64, depth: u8) -> Result<Vec<bool>> {
    let raw = img.as_raw();
    let n = (raw.len() * depth as usize) as u64;

    // 并行读取全部 slot 比特
    let slot_bits: Vec<bool> = if depth == 1 {
        raw.par_iter().map(|b| b & 1 == 1).collect()
    } else {
        raw.par_iter().flat_map_iter(|&b| {
            [(b >> 1) & 1 == 1, b & 1 == 1]
        }).collect()
    };

    Ok(depermute_bits(&slot_bits, key))
}

/// 供 frame::extract_frame 使用的总载体比特数
pub fn total_bits(img: &RgbImage, depth: u8) -> u64 {
    capacity(img, depth)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_img(w: u32, h: u32) -> RgbImage {
        // 程序生成确定性渐变图
        RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
        })
    }

    #[test]
    fn embed_extract_roundtrip_depth1() {
        let mut img = test_img(120, 90);
        let payload = b"LSB roundtrip test 中文";
        let frame_bytes = frame::build_frame(frame::PayloadType::Text, crate::types::EccMode::Rs, 0, payload).unwrap();
        let (stream, _) = frame::interleave(&frame_bytes, capacity(&img, 1)).unwrap();
        embed(&mut img, &stream, 12345, 1).unwrap();
        let bits = extract(&img, 12345, 1).unwrap();
        let read = |p: u64| bits[p as usize];
        let (parsed, _, _) = frame::extract_frame(bits.len() as u64, &read).unwrap();
        assert_eq!(parsed.payload, payload);
    }

    #[test]
    fn embed_extract_roundtrip_depth2() {
        let mut img = test_img(120, 90);
        let payload = vec![0xA5u8; 64];
        let frame_bytes = frame::build_frame(frame::PayloadType::Text, crate::types::EccMode::None, 0, &payload).unwrap();
        let (stream, _) = frame::interleave(&frame_bytes, capacity(&img, 2)).unwrap();
        embed(&mut img, &stream, 999, 2).unwrap();
        let bits = extract(&img, 999, 2).unwrap();
        let read = |p: u64| bits[p as usize];
        let (parsed, _, _) = frame::extract_frame(bits.len() as u64, &read).unwrap();
        assert_eq!(parsed.payload, payload);
    }

    #[test]
    fn wrong_key_fails() {
        let mut img = test_img(100, 100);
        let frame_bytes = frame::build_frame(frame::PayloadType::Text, crate::types::EccMode::None, 0, b"secret").unwrap();
        let (stream, _) = frame::interleave(&frame_bytes, capacity(&img, 1)).unwrap();
        embed(&mut img, &stream, 111, 1).unwrap();
        let bits = extract(&img, 222, 1).unwrap();
        let read = |p: u64| bits[p as usize];
        assert!(frame::extract_frame(bits.len() as u64, &read).is_err());
    }

    #[test]
    fn slot_layout_is_exhaustive() {
        // 深度 2 的 slot 布局覆盖全部位且互不重叠
        let depth = 2u8;
        let mut covered = [false; 8];
        for p in 0..4u64 {
            let (_, mask, shift) = slot_layout(p, depth);
            for b in 0..8usize {
                if mask & (1 << b) != 0 {
                    assert!(!covered[b], "bit {b} covered twice");
                    covered[b] = true;
                    let _ = shift;
                }
            }
        }
        assert!(covered.iter().all(|&c| c));
    }
}
