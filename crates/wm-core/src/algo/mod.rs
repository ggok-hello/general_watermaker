//! 算法层公共逻辑：slot 比特映射（键控置换方向）、统一嵌入/提取流程。
//!
//! 统一抽象："载体 slot" 是承载 1 bit 的最小单元：
//! - LSB：一个通道字节内的 depth 个低位之一
//! - DCT：一个 8x8 亮度块（系数对符号判决）
//!
//! 嵌入：帧比特流的第 i 个比特写入 slot `permute(i, n, key)`。
//! 提取：对每个位置 i 读取 slot `permute(i, n, key)` 上的比特，再交给 frame 层解析。

pub mod dctwm;
pub mod lsb;

use crate::error::Result;
use crate::perm::permute;

/// slot 状态编码（避免 Option<bool> 的内存开销）
pub const SLOT_UNUSED: u8 = 0;
pub const SLOT_ZERO: u8 = 1;
pub const SLOT_ONE: u8 = 2;

/// 构建 slot → 比特映射表（嵌入方向）。
/// 未被帧占用的 slot 保持 UNUSED。
pub fn build_slot_map(stream: &[bool], carrier_len: u64, key: u64) -> Result<Vec<u8>> {
    let mut map = vec![SLOT_UNUSED; carrier_len as usize];
    for (i, &b) in stream.iter().enumerate() {
        let p = permute(i as u64, carrier_len, key) as usize;
        map[p] = if b { SLOT_ONE } else { SLOT_ZERO };
    }
    Ok(map)
}

/// 构建去置换后的比特流（提取方向）：第 i 个比特 = slot permute(i) 上的值
pub fn depermute_bits(raw_slot_bits: &[bool], key: u64) -> Vec<bool> {
    let n = raw_slot_bits.len() as u64;
    // 大载体时并行映射（splitmix64 无共享状态，天然并行安全）
    if n >= 1 << 20 {
        use rayon::prelude::*;
        (0..n as usize)
            .into_par_iter()
            .map(|i| raw_slot_bits[permute(i as u64, n, key) as usize])
            .collect()
    } else {
        (0..n)
            .map(|i| raw_slot_bits[permute(i, n, key) as usize])
            .collect()
    }
}
