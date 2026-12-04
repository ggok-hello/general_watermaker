//! 错误类型定义。错误码 2-6 与 CLI 退出码、JNI 异常 code 保持一致。

use thiserror::Error;

/// 统一错误类型。
/// code 语义：2=参数错误，3=图像解码失败，4=未找到水印，5=容量不足，6=IO/编码错误
#[derive(Debug, Error)]
pub enum WmError {
    /// 图像字节无法解码（JPEG/PNG/WebP 格式损坏或不受支持）
    #[error("image decode failed: {0}")]
    Decode(String),

    /// 结果图像编码失败
    #[error("image encode failed: {0}")]
    Encode(String),

    /// 载荷容量不足
    #[error("capacity too small: need {needed_bits} bits, available {available_bits} bits")]
    TooSmall {
        needed_bits: u64,
        available_bits: u64,
    },

    /// 比特流中未找到合法帧头（magic 校验失败）
    #[error("watermark frame not found (no valid magic header in bit stream)")]
    FrameNotFound,

    /// 帧校验失败且纠错码无法修复
    #[error("frame integrity check failed: {0}")]
    CrcMismatch(String),

    /// 纠错码无法修复当前损坏程度
    #[error("ECC uncorrectable: {0}")]
    EccUncorrectable(String),

    /// 参数不合法（强度越界、文本过长等）
    #[error("bad params: {0}")]
    BadParams(String),

    /// 文本含非法 UTF-8 或无法编码的内容
    #[error("invalid payload: {0}")]
    InvalidPayload(String),
}

impl WmError {
    /// 返回与 CLI/JNI 契约一致的错误码（0 成功 / 2..=6 错误）
    pub fn code(&self) -> i32 {
        match self {
            WmError::BadParams(_) | WmError::InvalidPayload(_) => 2,
            WmError::Decode(_) => 3,
            WmError::FrameNotFound => 4,
            WmError::CrcMismatch(_) => 4,
            WmError::EccUncorrectable(_) => 4,
            WmError::TooSmall { .. } => 5,
            WmError::Encode(_) => 6,
        }
    }
}

pub type Result<T> = std::result::Result<T, WmError>;
