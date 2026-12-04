//! hidden-wm-server 入口：环境变量配置 → rayon 全局池 → tonic gRPC 服务。

use tonic::transport::Server;
use wm_server::{config, pb, service};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = config::Config::from_env();

    // rayon 全局池大小 = 并发上限（避免 tokio worker × rayon 超订）
    rayon::ThreadPoolBuilder::new()
        .num_threads(cfg.concurrency)
        .build_global()
        .ok();

    eprintln!(
        "hidden-wm-server listening on {}, max_image_bytes={}, concurrency={}",
        cfg.bind, cfg.max_image_bytes, cfg.concurrency
    );

    let msg_limit = cfg.max_image_bytes + 4 * 1024 * 1024;
    service::set_max_image_bytes(cfg.max_image_bytes);
    let svc = pb::hidden_wm_server::HiddenWmServer::new(service::WmService {
        semaphore: std::sync::Arc::new(tokio::sync::Semaphore::new(cfg.concurrency)),
        max_image_bytes: cfg.max_image_bytes,
    })
    .max_decoding_message_size(msg_limit)
    .max_encoding_message_size(msg_limit);

    Server::builder()
        .add_service(svc)
        .serve(cfg.bind)
        .await?;

    Ok(())
}
