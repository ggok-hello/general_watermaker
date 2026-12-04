//! 纠错码模块：Hamming SEC-DED 与 RS(255,223)。
//!
//! 接口约定：输入数据字节流，输出追加校验字节后的完整码字；
//! 解码侧输入（可能损坏的）完整码字，输出修复后的数据字节流与纠正字节数。

pub mod hamming;
pub mod rs;

use crate::error::{Result, WmError};
use crate::types::EccMode;

/// 对 `data` 追加校验字节，返回完整码字（数据在前，校验在后）。
pub fn encode(data: &[u8], mode: EccMode) -> Vec<u8> {
    match mode {
        EccMode::None => data.to_vec(),
        EccMode::Hamming => hamming::encode(data),
        EccMode::Rs => rs::encode(data),
    }
}

/// 校验并修复完整码字，返回（修复后的数据字节, 纠正的字节数）。
pub fn decode(code: &[u8], mode: EccMode) -> Result<(Vec<u8>, u32)> {
    match mode {
        EccMode::None => Ok((code.to_vec(), 0)),
        EccMode::Hamming => hamming::decode(code),
        EccMode::Rs => rs::decode(code),
    }
}

/// 给定原始数据长度，计算追加校验后的码字总长。
pub fn coded_len(data_len: usize, mode: EccMode) -> usize {
    match mode {
        EccMode::None => data_len,
        EccMode::Hamming => hamming::coded_len(data_len),
        EccMode::Rs => rs::coded_len(data_len),
    }
}

/// ECC 模式的序列化编号（与帧头 ecc_mode 字段一致）
pub fn mode_id(mode: EccMode) -> u8 {
    match mode {
        EccMode::None => 0,
        EccMode::Hamming => 1,
        EccMode::Rs => 2,
    }
}

pub fn mode_from_id(id: u8) -> Result<EccMode> {
    match id {
        0 => Ok(EccMode::None),
        1 => Ok(EccMode::Hamming),
        2 => Ok(EccMode::Rs),
        _ => Err(WmError::BadParams(format!("unknown ecc mode id {id}"))),
    }
}
