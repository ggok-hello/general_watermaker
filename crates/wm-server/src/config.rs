//! 服务配置：全部通过环境变量，零配置文件。

use std::net::SocketAddr;

#[derive(Debug, Clone)]
pub struct Config {
    /// 监听地址，默认 0.0.0.0:50051
    pub bind: SocketAddr,
    /// 单条消息最大字节数（即图像上限），默认 64 MiB
    pub max_image_bytes: usize,
    /// 同时处理的 CPU 密集任务数上限，默认 = 物理核数
    pub concurrency: usize,
}

impl Config {
    pub fn from_env() -> Self {
        let bind = std::env::var("HM_BIND")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(|| "0.0.0.0:50051".parse().expect("default bind"));
        let max_image_bytes = std::env::var("HM_MAX_IMAGE_BYTES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(64 * 1024 * 1024);
        let concurrency = std::env::var("HM_CONCURRENCY")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(num_cpus_physical);
        Self {
            bind,
            max_image_bytes,
            concurrency,
        }
    }
}

/// 物理核数估算（逻辑核 / 2，至少 2）
fn num_cpus_physical() -> usize {
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (logical / 2).max(2)
}
