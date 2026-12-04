//! RGB ↔ 亮度 Y 转换（Rec.601）。
//!
//! 回写技巧：DCT 嵌入只改变亮度，将 ΔY 均匀加到 R/G/B 三通道，
//! 数学上等价于只改 Y 而保持色度不变，避免完整 YCbCr 往返的舍入损失。

/// RGB → 亮度 Y（Rec.601，范围 0-255）
#[inline]
pub fn rgb_to_y(r: u8, g: u8, b: u8) -> f32 {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

/// 将整幅图的亮度平面提取为扁平 f32 数组（行主序）
pub fn extract_luma(rgb: &image::RgbImage) -> Vec<f32> {
    let raw = rgb.as_raw();
    let n = raw.len() / 3;
    let mut y = Vec::with_capacity(n);
    for p in 0..n {
        let r = raw[p * 3];
        let g = raw[p * 3 + 1];
        let b = raw[p * 3 + 2];
        y.push(rgb_to_y(r, g, b));
    }
    y
}

/// 把亮度平面的变化量（delta）均摊回 RGB 三通道并 clamp。
/// `luma_new`：嵌入后亮度；`luma_old`：嵌入前亮度（提供 delta 基准）。
pub fn apply_luma_delta(
    rgb: &mut image::RgbImage,
    luma_old: &[f32],
    luma_new: &[f32],
) {
    let raw = rgb.as_mut_raw();
    let n = raw.len() / 3;
    debug_assert_eq!(n, luma_old.len());
    debug_assert_eq!(n, luma_new.len());
    for p in 0..n {
        let delta = (luma_new[p] - luma_old[p]).round();
        if delta != 0.0 {
            let d = delta as i32;
            for c in 0..3 {
                let v = raw[p * 3 + c] as i32 + d;
                raw[p * 3 + c] = v.clamp(0, 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luma_range() {
        assert!((rgb_to_y(0, 0, 0)).abs() < 1e-6);
        assert!((rgb_to_y(255, 255, 255) - 255.0).abs() < 1e-4);
        // 纯绿贡献最大
        assert!(rgb_to_y(0, 255, 0) > rgb_to_y(255, 0, 0));
        assert!(rgb_to_y(255, 0, 0) > rgb_to_y(0, 0, 255));
    }
}
