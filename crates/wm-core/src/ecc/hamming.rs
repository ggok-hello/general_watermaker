//! Hamming SEC-DED (72,64)：每 64 位数据产生 7 位 Hamming 校验 + 1 位整体奇偶校验。
//! 能力：纠 1 位错，检 2 位错。每 8 字节数据补 1 字节校验（开销 12.5%）。
//!
//! 码字位布局（共 72 位，按 MSB-first 打包为 9 字节）：
//! - 位 0：整体奇偶校验
//! - 位 1..=71：标准 Hamming 位置，其中 2 的幂位置（1,2,4,8,16,32,64）为校验位，
//!   其余 64 个位置依序承载 64 位数据（数据位序：首字节 MSB → 末字节 LSB）。
//!
//! 数据长度非 8 的倍数时，最后一个分块以 0 填充；
//! 解码会输出包含填充的完整数据，由上层按帧头 payload_len 截断。

use crate::error::{Result, WmError};

/// 校验位位置（1-indexed）
const PARITY_POS: [usize; 7] = [1, 2, 4, 8, 16, 32, 64];
const CODE_BITS: usize = 72;

/// 每块数据字节数
const DATA_BYTES: usize = 8;
/// 每块码字字节数（72 bit = 9 byte）
const CODE_BYTES: usize = 9;

pub fn coded_len(data_len: usize) -> usize {
    let chunks = data_len.div_ceil(DATA_BYTES);
    chunks * CODE_BYTES
}

/// 读取 72 位码字中的第 `pos` 位（0-indexed，MSB-first）
#[inline]
fn get_bit(bits: &[u8], pos: usize) -> u8 {
    let byte = pos / 8;
    let shift = 7 - (pos % 8);
    (bits[byte] >> shift) & 1
}

#[inline]
fn set_bit(bits: &mut [u8], pos: usize, v: u8) {
    let byte = pos / 8;
    let shift = 7 - (pos % 8);
    if v == 1 {
        bits[byte] |= 1 << shift;
    } else {
        bits[byte] &= !(1 << shift);
    }
}

/// 取出码字位 0..=71 的数组形式，便于统一处理
#[inline]
fn to_bit_array(code9: &[u8; CODE_BYTES]) -> [u8; CODE_BITS] {
    let mut arr = [0u8; CODE_BITS];
    for (i, a) in arr.iter_mut().enumerate() {
        *a = get_bit(code9, i);
    }
    arr
}

pub fn encode(data: &[u8]) -> Vec<u8> {
    let chunks = data.len().div_ceil(DATA_BYTES);
    let mut out = Vec::with_capacity(chunks * CODE_BYTES);
    for c in 0..chunks {
        // 取 8 字节（末块补零）
        let mut chunk = [0u8; DATA_BYTES];
        let base = c * DATA_BYTES;
        let have = (data.len() - base).min(DATA_BYTES);
        chunk[..have].copy_from_slice(&data[base..base + have]);

        // 码字位：0=整体校验，1..=71 Hamming
        let mut bits = [0u8; CODE_BITS];
        // 数据位依序放入非 2 幂位置
        let mut d = 0usize;
        for pos in 1..CODE_BITS {
            if !PARITY_POS.contains(&pos) {
                let byte = d / 8;
                let shift = 7 - (d % 8);
                bits[pos] = (chunk[byte] >> shift) & 1;
                d += 1;
            }
        }
        debug_assert_eq!(d, 64);
        // Hamming 校验位：p = XOR(所有含该 2^k 位的位置)
        for &p in &PARITY_POS {
            let mut acc = 0u8;
            for pos in 1..CODE_BITS {
                if pos & p != 0 {
                    acc ^= bits[pos];
                }
            }
            bits[p] = acc;
        }
        // 整体校验位（偶校验，覆盖位 1..=71）
        let overall = bits[1..].iter().fold(0u8, |a, &b| a ^ b);
        bits[0] = overall;

        // 打包为 9 字节
        let mut code = [0u8; CODE_BYTES];
        for (i, &b) in bits.iter().enumerate() {
            set_bit(&mut code, i, b);
        }
        out.extend_from_slice(&code);
    }
    out
}

/// 修复完整码字（长度必须是 9 的倍数），返回数据字节与纠正位数。
pub fn decode(code: &[u8]) -> Result<(Vec<u8>, u32)> {
    if code.is_empty() || code.len() % CODE_BYTES != 0 {
        return Err(WmError::EccUncorrectable(format!(
            "hamming codeword length {} is not a multiple of {CODE_BYTES}",
            code.len()
        )));
    }
    let mut data = Vec::with_capacity(code.len() / CODE_BYTES * DATA_BYTES);
    let mut corrected: u32 = 0;
    for c in 0..code.len() / CODE_BYTES {
        let mut code9 = [0u8; CODE_BYTES];
        code9.copy_from_slice(&code[c * CODE_BYTES..(c + 1) * CODE_BYTES]);
        let mut bits = to_bit_array(&code9);

        // 综合校验子 s（7 位，按位权求和）
        let mut s: usize = 0;
        for &p in &PARITY_POS {
            let mut acc = 0u8;
            for pos in 1..CODE_BITS {
                if pos & p != 0 {
                    acc ^= bits[pos];
                }
            }
            if acc == 1 {
                s += p;
            }
        }
        // 整体校验子 s8
        let s8 = bits.iter().fold(0u8, |a, &b| a ^ b);

        match (s, s8) {
            (0, 0) => {}
            (0, 1) => {
                // 仅整体校验位错
                bits[0] ^= 1;
                corrected += 1;
            }
            (s_pos, 1) => {
                // 单位错，s_pos 即错误位置（1..=71）
                debug_assert!((1..CODE_BITS).contains(&s_pos));
                bits[s_pos] ^= 1;
                corrected += 1;
            }
            (s_pos, 0) => {
                // 双位错：不可纠
                return Err(WmError::EccUncorrectable(format!(
                    "hamming double-bit error detected (syndrome {s_pos:#x})"
                )));
            }
            _ => unreachable!(),
        }

        // 从非 2 幂位置回收 64 位数据
        let mut chunk = [0u8; DATA_BYTES];
        let mut d = 0usize;
        for pos in 1..CODE_BITS {
            if !PARITY_POS.contains(&pos) {
                let byte = d / 8;
                let shift = 7 - (d % 8);
                if bits[pos] == 1 {
                    chunk[byte] |= 1 << shift;
                }
                d += 1;
            }
        }
        data.extend_from_slice(&chunk);
    }
    Ok((data, corrected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_clean() {
        let data: Vec<u8> = (0..64u8).collect();
        let code = encode(&data);
        assert_eq!(code.len(), coded_len(64));
        let (out, n) = decode(&code).unwrap();
        assert_eq!((out[..data.len()].as_ref()), data.as_slice());
        assert_eq!(n, 0);
    }

    #[test]
    fn corrects_single_bit_per_block() {
        let data: Vec<u8> = (0..32u8).collect();
        let mut code = encode(&data);
        // 每个块注入 1 位错
        for c in 0..code.len() / CODE_BYTES {
            code[c * CODE_BYTES + 2] ^= 0b0010_0000;
        }
        let (out, n) = decode(&code).unwrap();
        assert_eq!(n, 4);
        assert_eq!(&out[..data.len()], &data[..]);
    }

    #[test]
    fn detects_double_bit() {
        let data = vec![42u8; 8];
        let mut code = encode(&data);
        code[0] ^= 0b1000_0000;
        code[3] ^= 0b0000_0100;
        assert!(decode(&code).is_err());
    }

    #[test]
    fn non_multiple_of_eight_padded() {
        let data = vec![7u8; 5];
        let code = encode(&data);
        assert_eq!(code.len(), CODE_BYTES);
        let (out, _) = decode(&code).unwrap();
        assert_eq!(out.len(), DATA_BYTES);
        assert_eq!(&out[..5], &[7, 7, 7, 7, 7]);
        assert_eq!(&out[5..], &[0, 0, 0]);
    }
}
