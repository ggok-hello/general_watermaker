//! 8x8 分块 DCT/IDCT：可分离的矩阵形式 F = C·X·Cᵀ，X = Cᵀ·F·C。
//!
//! 选型说明：相比 Loeffler 快速算法，矩阵形式每块约 1024 次乘法，但实现极简、
//! 易于对拍验证，且 LLVM 可对连续内存的矩阵乘自动向量化；
//! 4000x4000（250k 块）实测远低于性能目标。预计算余弦矩阵在首次调用时构建。

use std::sync::OnceLock;

/// 变换前减去 128（JPEG 惯例），使 DC 系数以 0 为中心，改善数值条件
pub const LEVEL_SHIFT: f32 = 128.0;

/// 预计算 8x8 DCT-II 余弦矩阵：C[u][x] = a(u) * cos((2x+1)uπ/16)
/// a(0) = √(1/8)，a(u>0) = √(2/8) = 0.5
fn cos_matrix() -> &'static [f32; 64] {
    static M: OnceLock<[f32; 64]> = OnceLock::new();
    M.get_or_init(|| {
        let mut m = [0f32; 64];
        let inv_sqrt8 = (1.0f32 / 8.0).sqrt();
        for u in 0..8usize {
            let au = if u == 0 { inv_sqrt8 } else { 0.5 };
            for x in 0..8usize {
                let angle = ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0) as f32;
                m[u * 8 + x] = au * angle.cos();
            }
        }
        m
    })
}

/// 8x8 块 2D DCT-II（行-列两次一维变换）。
/// 输入/输出均为行主序 64 元素数组。
pub fn dct2d(block: &[f32; 64], out: &mut [f32; 64]) {
    let c = cos_matrix();
    // 行变换：tmp[u][r] = Σ_x C[u][x] * X[r][x]
    let mut tmp = [0f32; 64];
    for r in 0..8usize {
        let row = &block[r * 8..r * 8 + 8];
        for u in 0..8usize {
            let cm = &c[u * 8..u * 8 + 8];
            tmp[r * 8 + u] = cm[0] * row[0]
                + cm[1] * row[1]
                + cm[2] * row[2]
                + cm[3] * row[3]
                + cm[4] * row[4]
                + cm[5] * row[5]
                + cm[6] * row[6]
                + cm[7] * row[7];
        }
    }
    // 列变换：F[u][v] = Σ_r C[v][r] * tmp[r][u]（tmp 按 r 主序存储 tmp[r][u]）
    for u in 0..8usize {
        for v in 0..8usize {
            let mut acc = 0f32;
            for r in 0..8usize {
                acc += c[v * 8 + r] * tmp[r * 8 + u];
            }
            out[u * 8 + v] = acc;
        }
    }
}

/// 8x8 块 2D IDCT-III：X = Cᵀ·F·C（先 F·C，再 Cᵀ 左乘）
pub fn idct2d(coef: &[f32; 64], out: &mut [f32; 64]) {
    let c = cos_matrix();
    // 第一步 G[u][x] = Σ_v F[u][v] * C[v][x]（即 F·C）
    let mut tmp = [0f32; 64];
    for u in 0..8usize {
        for x in 0..8usize {
            let mut acc = 0f32;
            for v in 0..8usize {
                acc += coef[u * 8 + v] * c[v * 8 + x];
            }
            tmp[u * 8 + x] = acc;
        }
    }
    // 第二步 X[r][x] = Σ_u C[u][r] * G[u][x]（即 Cᵀ·G）
    for r in 0..8usize {
        for x in 0..8usize {
            let mut acc = 0f32;
            for u in 0..8usize {
                acc += c[u * 8 + r] * tmp[u * 8 + x];
            }
            out[r * 8 + x] = acc;
        }
    }
}

/// 朴素 O(N⁴) 参考实现，仅用于单元测试对拍
#[cfg(test)]
pub fn naive_dct2d(block: &[f32; 64]) -> [f32; 64] {
    let mut out = [0f32; 64];
    let n = 8.0f64;
    for u in 0..8usize {
        for v in 0..8usize {
            let au = if u == 0 { (1.0 / n).sqrt() } else { (2.0 / n).sqrt() };
            let av = if v == 0 { (1.0 / n).sqrt() } else { (2.0 / n).sqrt() };
            let mut acc = 0f64;
            for x in 0..8usize {
                for y in 0..8usize {
                    acc += block[y * 8 + x] as f64
                        * ((2.0 * x as f64 + 1.0) * u as f64 * std::f64::consts::PI / 16.0).cos()
                        * ((2.0 * y as f64 + 1.0) * v as f64 * std::f64::consts::PI / 16.0).cos();
                }
            }
            // 输出索引与矩阵形式一致：u 为行频率、v 为列频率
            out[u * 8 + v] = (au * av * acc) as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 固定伪随机块（确定性，不引 rand 依赖）
    fn pseudo_block(seed: u64) -> [f32; 64] {
        let mut s = seed;
        let mut b = [0f32; 64];
        for v in b.iter_mut() {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *v = ((s >> 33) as f32 / (u32::MAX as f32)) * 255.0;
        }
        b
    }

    #[test]
    fn matches_naive_reference() {
        for seed in 1..5u64 {
            let block = pseudo_block(seed);
            let fast = {
                let mut o = [0f32; 64];
                dct2d(&block, &mut o);
                o
            };
            let naive = naive_dct2d(&block);
            let max_err = fast
                .iter()
                .zip(naive.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            assert!(max_err < 1e-3, "seed {seed} max err {max_err}");
        }
    }

    #[test]
    fn dct_idct_roundtrip() {
        let block = pseudo_block(99);
        let mut coef = [0f32; 64];
        dct2d(&block, &mut coef);
        let mut recon = [0f32; 64];
        idct2d(&coef, &mut recon);
        let max_err = block
            .iter()
            .zip(recon.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0f32, f32::max);
        assert!(max_err < 1e-3, "roundtrip max err {max_err}");
    }

    #[test]
    fn delta_function_energy_spread() {
        // 单位冲激能量应均匀分散到所有系数
        let mut block = [0f32; 64];
        block[0] = 64.0;
        let mut coef = [0f32; 64];
        dct2d(&block, &mut coef);
        for v in coef.iter() {
            assert!((v - 8.0).abs() < 1e-3, "coef {v}");
        }
    }
}
