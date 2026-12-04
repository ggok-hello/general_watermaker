//! 公共参数与结果类型。

use serde::{Deserialize, Serialize};

/// 隐写算法档位
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Algo {
    /// LSB 像素域：最快，容量最大，仅适合无损传输（PNG/无损 WebP）
    Lsb,
    /// DCT 频域：抗 JPEG 压缩，鲁棒档
    Dct,
}

/// 纠错码档位
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EccMode {
    /// 无纠错（仅 CRC32 校验）
    None,
    /// Hamming SEC-DED（每 8 字节补 1 字节校验，纠 1 位错）
    Hamming,
    /// RS(255,223)：每 223 字节补 32 字节校验，纠 16 字节错（DCT+JPEG 场景默认）
    Rs,
}

/// 输出格式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputFormat {
    Png,
    Jpeg,
}

/// 嵌入参数
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbedParams {
    pub algo: Algo,
    /// DCT 强度 α（判决裕度 2α），可调范围 12-64，默认 24
    pub strength: f32,
    /// 键控置换密钥（0 表示不做置换）
    pub key: u64,
    pub ecc: EccMode,
    /// LSB 每字节嵌入位数：1（默认，PSNR 约 51dB）或 2（容量翻倍，PSNR 下降约 6dB）
    pub lsb_depth: u8,
}

impl Default for EmbedParams {
    fn default() -> Self {
        Self {
            algo: Algo::Dct,
            strength: 24.0,
            key: 0x5A17_0000_0000_0001,
            ecc: EccMode::Rs,
            lsb_depth: 1,
        }
    }
}

/// 提取参数
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractParams {
    pub algo: Algo,
    pub key: u64,
    pub lsb_depth: u8,
}

impl Default for ExtractParams {
    fn default() -> Self {
        Self {
            algo: Algo::Dct,
            key: 0x5A17_0000_0000_0001,
            lsb_depth: 1,
        }
    }
}

/// 嵌入报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbedReport {
    /// 载体可用总容量（bit）
    pub capacity_bits: u64,
    /// 实际写入的比特数（含重复冗余）
    pub used_bits: u64,
    /// 帧重复份数（抗局部损坏）
    pub repeats: u32,
    /// DCT 使用的有效分块数 / LSB 使用的通道位数
    pub blocks_used: u64,
}

/// 提取结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractReport {
    /// 多数投票通过的一致率（0-1），衡量信道质量
    pub confidence: f32,
    /// ECC 纠正的字节数
    pub corrected_errors: u32,
    /// 实际生效的重复份数（提取端自适应发现）
    pub repeats: u32,
}
