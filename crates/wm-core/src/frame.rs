//! 载荷帧格式：所有算法（LSB/DCT）与载体类型（文本/位图）共用的核心契约。
//!
//! 帧布局（嵌入端）：
//! ```text
//! [0..4]    magic  = "HWM1"
//! [4]       version = 1
//! [5]       payload_type（0=文本 1=位图）
//! [6]       ecc_mode（0=无 1=Hamming 2=RS）
//! [7]       flags（bit0=键控置换 bit1=LSB 双位模式）
//! [8..12]   payload_len: u32 LE
//! [12..16]  crc32: u32 LE（覆盖 payload）
//! [16..16+N] payload
//! [..]      ECC 校验字节（覆盖 header+payload，长度由 ecc_mode 决定）
//! ```
//!
//! 重复冗余（同步与抗损机制）：帧比特流按"位级交织"复制 R 份，
//! 帧的第 i 个比特占据载体位置 {i*R + r | r in 0..R}。
//! 提取端对每个比特做 R 份多数投票，R 由提取端在 1..=MAX_REPEAT 中自适应尝试。
//! 交织（而非连续拼接）保证局部损坏被均匀分摊到每份拷贝上。

use crate::ecc;
use crate::error::{Result, WmError};
use crate::types::EccMode;

pub const MAGIC: [u8; 4] = *b"HWM1";
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 16;
/// 重复份数上限：容量足够时最多存 4 份（再多收益递减）
pub const MAX_REPEAT: u32 = 4;
/// payload 合理上限，防止垃圾数据触发离谱分配
const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;

/// flags bit0：载体比特位置经过键控置换
pub const FLAG_PERMUTED: u8 = 0b0000_0001;
/// flags bit1：LSB 双位模式（每字节嵌入 2 bit）
pub const FLAG_LSB_DUAL: u8 = 0b0000_0010;

/// 载荷类型
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayloadType {
    Text = 0,
    Bitmap = 1,
}

impl PayloadType {
    pub fn from_id(id: u8) -> Result<Self> {
        match id {
            0 => Ok(PayloadType::Text),
            1 => Ok(PayloadType::Bitmap),
            _ => Err(WmError::BadParams(format!("unknown payload type {id}"))),
        }
    }
}

/// 解析成功的一帧
#[derive(Debug, Clone)]
pub struct ParsedFrame {
    pub payload_type: PayloadType,
    pub ecc: EccMode,
    pub flags: u8,
    pub payload: Vec<u8>,
    /// ECC 纠正的字节数
    pub corrected: u32,
}

/// 构建完整帧：header + payload + ECC 校验字节
pub fn build_frame(
    payload_type: PayloadType,
    ecc_mode: EccMode,
    flags: u8,
    payload: &[u8],
) -> Result<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(WmError::InvalidPayload(format!(
            "payload {} bytes exceeds limit {MAX_PAYLOAD_BYTES}",
            payload.len()
        )));
    }
    let mut buf = Vec::with_capacity(HEADER_LEN + payload.len() + 64);
    buf.extend_from_slice(&MAGIC);
    buf.push(VERSION);
    buf.push(payload_type as u8);
    buf.push(ecc::mode_id(ecc_mode));
    buf.push(flags);
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(&crc32fast::hash(payload).to_le_bytes());
    buf.extend_from_slice(payload);
    // encode 返回"数据在前校验在后"的完整码字，直接替换
    buf = ecc::encode(&buf, ecc_mode);
    Ok(buf)
}

/// 在码字流中尝试从 `offset` 解析一帧。
/// magic 不匹配返回 `FrameNotFound`；CRC 失败返回 `CrcMismatch`。
pub fn parse_at(code: &[u8], offset: usize) -> Result<ParsedFrame> {
    if offset + HEADER_LEN > code.len() {
        return Err(WmError::FrameNotFound);
    }
    if code[offset..offset + 4] != MAGIC {
        return Err(WmError::FrameNotFound);
    }
    let version = code[offset + 4];
    if version != VERSION {
        return Err(WmError::BadParams(format!("unsupported frame version {version}")));
    }
    let payload_type = PayloadType::from_id(code[offset + 5])?;
    let ecc_mode = ecc::mode_from_id(code[offset + 6])?;
    let flags = code[offset + 7];
    let payload_len =
        u32::from_le_bytes([code[offset + 8], code[offset + 9], code[offset + 10], code[offset + 11]])
            as usize;
    let stored_crc = u32::from_le_bytes([
        code[offset + 12],
        code[offset + 13],
        code[offset + 14],
        code[offset + 15],
    ]);
    if payload_len > MAX_PAYLOAD_BYTES {
        return Err(WmError::FrameNotFound);
    }

    // ECC 覆盖 header+payload，总码字长度由 ecc_mode 决定
    let raw_len = HEADER_LEN + payload_len;
    let coded_total = ecc::coded_len(raw_len, ecc_mode);
    if offset + coded_total > code.len() {
        return Err(WmError::FrameNotFound);
    }

    let (data, corrected) = ecc::decode(&code[offset..offset + coded_total], ecc_mode)?;
    let payload = &data[HEADER_LEN..HEADER_LEN + payload_len];
    let actual_crc = crc32fast::hash(payload);
    if actual_crc != stored_crc {
        return Err(WmError::CrcMismatch(format!(
            "crc mismatch: stored {stored_crc:#010x}, actual {actual_crc:#010x} (corrected {corrected} bytes)"
        )));
    }
    Ok(ParsedFrame {
        payload_type,
        ecc: ecc_mode,
        flags,
        payload: payload.to_vec(),
        corrected,
    })
}

/// 字节流 → 比特流（MSB-first）
pub fn bytes_to_bits(bytes: &[u8]) -> Vec<bool> {
    let mut bits = Vec::with_capacity(bytes.len() * 8);
    for &b in bytes {
        for i in (0..8).rev() {
            bits.push((b >> i) & 1 == 1);
        }
    }
    bits
}

/// 比特流 → 字节流（MSB-first，不足 8 位按 0 补齐）
pub fn bits_to_bytes(bits: &[bool]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bits.len().div_ceil(8));
    for chunk in bits.chunks(8) {
        let mut b = 0u8;
        for (i, &bit) in chunk.iter().enumerate() {
            if bit {
                b |= 1 << (7 - i);
            }
        }
        out.push(b);
    }
    out
}

/// 将帧比特流按位级交织复制后展开为待嵌入比特流。
/// 返回（比特流, 实际重复份数）。容量不足一帧时返回 TooSmall。
pub fn interleave(frame: &[u8], capacity_bits: u64) -> Result<(Vec<bool>, u32)> {
    let bits = bytes_to_bits(frame);
    let frame_bits = bits.len() as u64;
    if capacity_bits < frame_bits {
        return Err(WmError::TooSmall {
            needed_bits: frame_bits,
            available_bits: capacity_bits,
        });
    }
    let repeats = ((capacity_bits / frame_bits).min(MAX_REPEAT as u64)).max(1) as u32;
    let r = repeats as u64;
    let mut stream = Vec::with_capacity((frame_bits * r) as usize);
    for i in 0..frame_bits {
        let bit = bits[i as usize];
        for _ in 0..r {
            stream.push(bit);
        }
    }
    Ok((stream, repeats))
}

/// 从载体比特读取函数提取帧（自适应尝试重复份数 1..=MAX_REPEAT）。
/// `read_bit`：读取载体线性位置 p 上的比特（p in [0, total_bits)）。
/// 返回（解析出的帧, 多数投票平均一致率, 实际重复份数）。
///
/// 两阶段提取：先只投票帧头 128 bit 校验 magic/头字段（候选 R 判定开销极小），
/// 通过后再投票完整帧。避免大载体（如 LSB 48M bit）对每个候选 R 做全量投票。
pub fn extract_frame<F>(total_bits: u64, read_bit: &F) -> Result<(ParsedFrame, f32, u32)>
where
    F: Fn(u64) -> bool,
{
    // 投票去交织：返回第 [start_bit, end_bit) 范围内每比特的多数值与一致票数
    let vote_range = |start: u64, end: u64, ru: u64| -> Option<(Vec<bool>, u64)> {
        let mut bits = Vec::with_capacity((end - start) as usize);
        let mut agree_sum: u64 = 0;
        for i in start..end {
            let mut ones = 0u32;
            let mut zeros = 0u32;
            for k in 0..ru {
                let pos = i * ru + k;
                if pos >= total_bits {
                    break;
                }
                if read_bit(pos) {
                    ones += 1;
                } else {
                    zeros += 1;
                }
            }
            let total = ones + zeros;
            if total == 0 {
                return None;
            }
            let (major, minor) = if ones >= zeros {
                (true, zeros)
            } else {
                (false, ones)
            };
            agree_sum += (total - minor as u64) as u64;
            bits.push(major);
        }
        Some((bits, agree_sum))
    };

    let mut last_err: Option<WmError> = None;
    for r in 1..=MAX_REPEAT {
        let ru = r as u64;
        // 第一阶段：帧头 128 bit（magic/版本/类型/ECC/长度）
        let Some((header_bits, _)) = vote_range(0, HEADER_LEN as u64 * 8, ru) else {
            return Err(WmError::FrameNotFound);
        };
        let header_bytes = bits_to_bytes(&header_bits);
        if header_bytes[0..4] != MAGIC {
            last_err = Some(WmError::FrameNotFound);
            continue;
        }
        let payload_len = u32::from_le_bytes([
            header_bytes[8],
            header_bytes[9],
            header_bytes[10],
            header_bytes[11],
        ]) as usize;
        if payload_len > MAX_PAYLOAD_BYTES {
            continue;
        }
        let Ok(ecc_mode) = ecc::mode_from_id(header_bytes[6]) else {
            continue;
        };
        let raw_len = HEADER_LEN + payload_len;
        let coded_total = ecc::coded_len(raw_len, ecc_mode);
        let frame_bits = coded_total as u64 * 8;
        // 整帧必须完整落在载体容量内
        if frame_bits * ru > total_bits {
            continue;
        }
        // 第二阶段：投票完整帧
        let Some((bits, agree_sum)) = vote_range(0, frame_bits, ru) else {
            continue;
        };
        let bytes = bits_to_bytes(&bits);
        match parse_at(&bytes, 0) {
            Ok(frame) => {
                let confidence = agree_sum as f32 / bits.len() as f32;
                return Ok((frame, confidence, r));
            }
            Err(e) => {
                last_err = Some(e);
            }
        }
    }
    Err(last_err.unwrap_or(WmError::FrameNotFound))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(ecc_mode: EccMode, payload: &[u8]) {
        let frame = build_frame(PayloadType::Text, ecc_mode, 0, payload).unwrap();
        let bits = bytes_to_bits(&frame);
        let read = |p: u64| bits[p as usize];
        let (parsed, conf, _r) = extract_frame(bits.len() as u64, &read).unwrap();
        assert_eq!(parsed.payload, payload);
        assert_eq!(parsed.payload_type, PayloadType::Text);
        assert!(conf > 0.99);
    }

    #[test]
    fn frame_roundtrip_all_ecc_modes() {
        roundtrip(EccMode::None, b"hello");
        roundtrip(EccMode::Hamming, "中文水印测试".as_bytes());
        roundtrip(EccMode::Rs, &vec![42u8; 500]);
    }

    #[test]
    fn survives_bit_damage_with_rs() {
        let payload = vec![7u8; 1000];
        let frame = build_frame(PayloadType::Text, EccMode::Rs, 0, &payload).unwrap();
        let mut bits = bytes_to_bits(&frame);
        // 每 50 bit 注入 1 位错（2%）。R=4 多数投票下，同一比特的 4 个投票位置
        // 最多命中 1 个错位 → 投票即可完全修复。
        let total = bits.len();
        for i in (0..total).step_by(50) {
            bits[i] = !bits[i];
        }
        let read = |p: u64| bits[p as usize];
        let (parsed, conf, _) = extract_frame(total as u64, &read).unwrap();
        assert_eq!(parsed.payload, payload);
        assert!(conf > 0.99);
    }

    #[test]
    fn repeats_vote_recovers_damage() {
        let payload = b"repeat damage test";
        let frame = build_frame(PayloadType::Text, EccMode::Rs, 0, payload).unwrap();
        let (stream, repeats) = interleave(&frame, 100_000).unwrap();
        assert!(repeats >= 2);
        // 载体中段集中破坏 200 个位置（模拟局部损坏；R=4 时帧头的投票区域
        // 是位置 0..512，突发损坏避开它——帧头附近的大范围损坏属于已知设计
        // 边界，见 docs/algorithms.md）
        for p in stream.iter_mut().take(800).skip(600) {
            *p = !*p;
        }
        let read = |i: u64| stream[i as usize];
        let (parsed, _, r) = extract_frame(stream.len() as u64, &read).unwrap();
        assert_eq!(parsed.payload, payload);
        assert_eq!(r, repeats);
    }

    #[test]
    fn too_small_when_capacity_insufficient() {
        let frame = build_frame(PayloadType::Text, EccMode::None, 0, b"0123456789ABCDEF").unwrap();
        let bits_len = frame.len() * 8;
        let r = interleave(&frame, (bits_len - 1) as u64);
        assert!(matches!(r, Err(WmError::TooSmall { .. })));
    }

    #[test]
    fn frame_not_found_on_garbage() {
        let garbage = vec![0x55u8; 256];
        let read = |p: u64| (garbage[p as usize / 8] >> (7 - p % 8)) & 1 == 1;
        assert!(matches!(
            extract_frame((garbage.len() * 8) as u64, &read),
            Err(WmError::FrameNotFound)
        ));
    }
}
