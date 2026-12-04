//! 服务端集成测试：进程内启动随机端口服务，用生成客户端完成嵌入/提取往返。

use std::sync::Arc;
use tokio::sync::Semaphore;
use tonic::transport::{Channel, Server};
use wm_server::pb::hidden_wm_client::HiddenWmClient;
use wm_server::pb::hidden_wm_server::HiddenWmServer;
use wm_server::pb::{
    EmbedTextRequest, ExtractTextRequest,
};
use wm_server::service::WmService;

// 测试需访问 crate 内部模块：把 main.rs 拆出的 service/pb 通过 lib 暴露
// （见 crates/wm-server/src/lib.rs）

fn gen_png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
    });
    wm_core::imageio::encode_rgb(&img, wm_core::OutputFormat::Png, 95).unwrap()
}

async fn spawn_server() -> (HiddenWmClient<Channel>, tokio::task::JoinHandle<()>) {
    // 随机可用端口
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);

    let svc = HiddenWmServer::new(WmService {
        semaphore: Arc::new(Semaphore::new(4)),
        max_image_bytes: 32 * 1024 * 1024,
    });
    let handle = tokio::spawn(async move {
        Server::builder()
            .add_service(svc)
            .serve(addr)
            .await
            .unwrap();
    });
    // 等服务就绪
    let mut client = None;
    for _ in 0..50 {
        if let Ok(c) = HiddenWmClient::connect(format!("http://{addr}")).await {
            client = Some(c);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    (client.expect("client connect"), handle)
}

#[tokio::test]
async fn embed_extract_roundtrip_via_grpc() {
    let (mut client, _server) = spawn_server().await;

    let img = gen_png(800, 800);
    let embed_req = EmbedTextRequest {
        image: img,
        text: "grpc 往返测试".into(),
        params: None,
    };
    let reply = client.embed_text(embed_req).await.unwrap().into_inner();
    assert_eq!(reply.width, 800);
    assert!(reply.used_bits > 0);

    let extract_req = ExtractTextRequest {
        image: reply.image,
        algo: 2, // DCT
        key: wm_core::types::ExtractParams::default().key,
        lsb_depth: 1,
    };
    let out = client.extract_text(extract_req).await.unwrap().into_inner();
    assert_eq!(out.text, "grpc 往返测试");
    assert!(out.confidence > 0.9);
}

#[tokio::test]
async fn batch_stream_processes_all() {
    let (mut client, _server) = spawn_server().await;

    let mut stream_reqs: Vec<EmbedTextRequest> = Vec::new();
    for i in 0..10 {
        stream_reqs.push(EmbedTextRequest {
            image: gen_png(400, 400),
            text: format!("batch-{i}"),
            params: None,
        });
    }

    let outbound = tokio_stream::iter(stream_reqs);
    let mut responses = client
        .batch_embed_text(outbound)
        .await
        .unwrap()
        .into_inner();

    let mut count = 0;
    while let Ok(Some(reply)) = responses.message().await {
        assert!(reply.used_bits > 0);
        count += 1;
    }
    assert_eq!(count, 10);
}

#[tokio::test]
async fn extract_not_found_is_not_found_status() {
    let (mut client, _server) = spawn_server().await;
    let req = ExtractTextRequest {
        image: gen_png(800, 800),
        algo: 2,
        key: 1,
        lsb_depth: 1,
    };
    let status = client.extract_text(req).await.unwrap_err();
    assert_eq!(status.code(), tonic::Code::NotFound);
}
