//! RS(255,223)：GF(256) 上的 Reed-Solomon 纠错，每 223 字节数据补 32 字节校验，
//! 可纠每块最多 16 字节错。适合 DCT+JPEG 场景（JPEG 量化造成的突发错误）。
//!
//! 实现使用成熟纯 Rust crate `reed-solomon`（无 C 依赖）。
//! 数据长度非 223 的倍数时按短块编码（RS 支持变长块）；末块填充由帧层按 payload_len 截断。

use crate::error::{Result, WmError};
use reed_solomon::{Decoder, Encoder};

/// 每块数据字节数
const DATA_CHUNK: usize = 223;
/// 每块校验字节数
const ECC_LEN: usize = 32;

pub fn coded_len(data_len: usize) -> usize {
    let chunks = data_len.div_ceil(DATA_CHUNK);
    chunks * (DATA_CHUNK + ECC_LEN)
}

pub fn encode(data: &[u8]) -> Vec<u8> {
    let encoder = Encoder::new(ECC_LEN);
    let mut out = Vec::with_capacity(coded_len(data.len()));
    for chunk in data.chunks(DATA_CHUNK) {
        let codeword = encoder.encode(chunk);
        out.extend_from_slice(&codeword);
    }
    out
}

pub fn decode(code: &[u8]) -> Result<(Vec<u8>, u32)> {
    if code.is_empty() || code.len() % (DATA_CHUNK + ECC_LEN) != 0 {
        return Err(WmError::EccUncorrectable(format!(
            "rs codeword length {} is not a multiple of {}",
            code.len(),
            DATA_CHUNK + ECC_LEN
        )));
    }
    let decoder = Decoder::new(ECC_LEN);
    let mut data = Vec::with_capacity(code.len());
    let mut corrected: u32 = 0;
    for chunk_start in (0..code.len()).step_by(DATA_CHUNK + ECC_LEN) {
        let block = &code[chunk_start..chunk_start + DATA_CHUNK + ECC_LEN];
        let buffer = decoder.decode(&block.to_vec()).map_err(|e| {
            WmError::EccUncorrectable(format!("rs block decode failed: {e:?}"))
        })?;
        corrected += buffer.corrected_len().unwrap_or(0) as u32;
        data.extend_from_slice(&buffer);
    }
    Ok((data, corrected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_clean() {
        let data: Vec<u8> = (0..=255u8).cycle().take(500).collect();
        let code = encode(&data);
        assert_eq!(code.len(), coded_len(500));
        let (out, n) = decode(&code).unwrap();
        assert_eq!(&out[..data.len()], &data[..]);
        assert_eq!(n, 0);
    }

    #[test]
    fn corrects_up_to_16_bytes_per_block() {
        let data = vec![0xABu8; 223];
        let mut code = encode(&data);
        // 第一块注入 16 字节突发错误
        for i in 0..16 {
            code[i] ^= 0xFF;
        }
        let (out, n) = decode(&code).unwrap();
        assert_eq!(n, 16);
        assert_eq!(&out[..data.len()], &data[..]);
    }

    #[test]
    fn fails_over_16_bytes_per_block() {
        let data = vec![1u8; 223];
        let mut code = encode(&data);
        for i in 0..17 {
            code[i] ^= 0xFF;
        }
        assert!(decode(&code).is_err());
    }
}
