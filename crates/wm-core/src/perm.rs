//! 键控位置置换：把线性比特位置打乱到整个载体域上，
//! 抵御顺序扫描与 chi-square 统计攻击，同时让局部损坏均匀分散到帧的各处。
//!
//! 实现为 cycle-walking：splitmix64 与 XOR 均是 u64 上的双射，
//! 对超出 [0, n) 的结果反复迭代同一双射，最终得到 [0, n) 上的双射。

/// splitmix64：纯函数双射，无状态
#[inline]
fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn next_pow2(n: u64) -> u64 {
    debug_assert!(n > 0);
    n.next_power_of_two()
}

/// 将线性位置 `i`（0 <= i < n）映射到打乱后的位置（[0, n) 内的双射）。
/// key == 0 时返回恒等映射（不做置换）。
///
/// # Panics
/// `i >= n` 时 panic（调用方必须保证）。
#[inline]
pub fn permute(i: u64, n: u64, key: u64) -> u64 {
    debug_assert!(i < n, "permute index out of domain");
    if key == 0 || n <= 1 {
        return i;
    }
    let domain = next_pow2(n);
    // XOR key 后再过 splitmix64：保持双射
    let f = |x: u64| splitmix64(x ^ key);
    let mut x = f(i);
    while x >= n {
        x = f(x);
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_when_key_zero() {
        for i in 0..100u64 {
            assert_eq!(permute(i, 100, 0), i);
        }
    }

    #[test]
    fn is_bijection() {
        // 双射性：全值域覆盖测试（n 不为 2 的幂，覆盖 cycle-walking 路径）
        let n: u64 = 1000;
        let key: u64 = 0xDEAD_BEEF_1234_5678;
        let mut seen = vec![false; n as usize];
        for i in 0..n {
            let p = permute(i, n, key);
            assert!(p < n);
            assert!(!seen[p as usize], "duplicate mapping at i={i} p={p}");
            seen[p as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn deterministic_and_key_sensitive() {
        let a = permute(42, 10_000, 12345);
        assert_eq!(a, permute(42, 10_000, 12345));
        assert_ne!(permute(42, 10_000, 12345), permute(42, 10_000, 54321));
    }
}
