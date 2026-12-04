//! gRPC 服务实现：CPU 密集任务走 spawn_blocking + 信号量限流，
//! 批量接口为双向流（客户端流水式发送，服务端按完成顺序回传）。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::{mpsc, Semaphore};
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status, Streaming};

use crate::pb::hidden_wm_server::HiddenWm;
use crate::pb::{
    EmbedImageRequest, EmbedReply, EmbedTextRequest, ExtractImageReply, ExtractImageRequest,
    ExtractTextReply, ExtractTextRequest, HealthReply, HealthRequest,
};

/// 单请求图像字节上限（main 启动时设置）
static MAX_BYTES: AtomicUsize = AtomicUsize::new(64 * 1024 * 1024);

pub fn set_max_image_bytes(n: usize) {
    MAX_BYTES.store(n, Ordering::Relaxed);
}

/// 服务状态
pub struct WmService {
    /// CPU 密集任务并发上限
    pub semaphore: Arc<Semaphore>,
    /// 单请求图像字节上限
    pub max_image_bytes: usize,
}

// ---------- 参数解析 ----------

/// proto CommonParams → (core EmbedParams, 输出格式, JPEG 质量)
fn parse_params(
    params: Option<&crate::pb::CommonParams>,
) -> Result<(wm_core::EmbedParams, wm_core::OutputFormat, u8), Status> {
    let p = params.cloned().unwrap_or_default();
    let algo = match p.algo {
        1 => wm_core::Algo::Lsb,
        _ => wm_core::Algo::Dct, // UNSPECIFIED / DCT 均走 DCT
    };
    let ecc = match p.ecc {
        1 => wm_core::EccMode::None,
        2 => wm_core::EccMode::Hamming,
        _ => wm_core::EccMode::Rs,
    };
    let format = match p.output_format {
        2 => wm_core::OutputFormat::Jpeg,
        _ => wm_core::OutputFormat::Png,
    };
    let quality = p.quality.clamp(1, 100) as u8;
    let strength = if p.strength > 0.0 { p.strength as f32 } else { 24.0 };
    Ok((
        wm_core::EmbedParams {
            algo,
            strength,
            key: p.key,
            ecc,
            lsb_depth: if p.lsb_depth == 2 { 2 } else { 1 },
        },
        format,
        quality,
    ))
}

fn map_status(e: wm_core::WmError) -> Status {
    match e.code() {
        2 | 3 => Status::invalid_argument(e.to_string()),
        4 => Status::not_found(e.to_string()),
        5 => Status::failed_precondition(e.to_string()),
        _ => Status::internal(e.to_string()),
    }
}

fn check_size(bytes: &[u8]) -> Result<(), Status> {
    let limit = MAX_BYTES.load(Ordering::Relaxed);
    if bytes.len() > limit {
        return Err(Status::invalid_argument(format!(
            "image {} bytes exceeds limit {limit}",
            bytes.len()
        )));
    }
    Ok(())
}

// ---------- 同步处理函数（spawn_blocking 内执行） ----------

pub fn process_embed_text(req: EmbedTextRequest) -> Result<EmbedReply, Status> {
    let start = Instant::now();
    check_size(&req.image)?;
    let (params, format, quality) = parse_params(req.params.as_ref())?;
    let mut img = wm_core::imageio::decode_rgb(&req.image).map_err(map_status)?;
    let report = wm_core::embed_text(&mut img, &req.text, &params).map_err(map_status)?;
    let out = wm_core::imageio::encode_rgb(&img, format, quality).map_err(map_status)?;
    Ok(EmbedReply {
        image: out,
        width: img.width(),
        height: img.height(),
        format: if format == wm_core::OutputFormat::Jpeg {
            "jpeg".into()
        } else {
            "png".into()
        },
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        capacity_bits: report.capacity_bits,
        used_bits: report.used_bits,
        repeats: report.repeats,
        request_id: String::new(),
    })
}

pub fn process_embed_image(req: EmbedImageRequest) -> Result<EmbedReply, Status> {
    let start = Instant::now();
    check_size(&req.image)?;
    check_size(&req.watermark)?;
    let (params, format, quality) = parse_params(req.params.as_ref())?;
    let mut img = wm_core::imageio::decode_rgb(&req.image).map_err(map_status)?;
    let gray = wm_core::imageio::decode_gray(&req.watermark).map_err(map_status)?;
    let cap = wm_core::capacity(&img, params.algo, params.lsb_depth);
    let (w, bits) = wm_core::bitmap::prepare_square(
        &gray,
        cap,
        params.ecc,
        if req.wm_width > 0 { Some(req.wm_width as u16) } else { None },
    )
    .map_err(map_status)?;
    let report = wm_core::embed_bitmap(&mut img, w, w, &bits, &params).map_err(map_status)?;
    let out = wm_core::imageio::encode_rgb(&img, format, quality).map_err(map_status)?;
    Ok(EmbedReply {
        image: out,
        width: img.width(),
        height: img.height(),
        format: if format == wm_core::OutputFormat::Jpeg {
            "jpeg".into()
        } else {
            "png".into()
        },
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        capacity_bits: report.capacity_bits,
        used_bits: report.used_bits,
        repeats: report.repeats,
        request_id: String::new(),
    })
}

pub fn process_extract_text(req: ExtractTextRequest) -> Result<ExtractTextReply, Status> {
    let start = Instant::now();
    check_size(&req.image)?;
    let img = wm_core::imageio::decode_rgb(&req.image).map_err(map_status)?;
    let params = wm_core::ExtractParams {
        algo: match req.algo {
            1 => wm_core::Algo::Lsb,
            _ => wm_core::Algo::Dct,
        },
        key: req.key,
        lsb_depth: if req.lsb_depth == 2 { 2 } else { 1 },
    };
    let (text, info) = wm_core::extract_text(&img, &params).map_err(map_status)?;
    Ok(ExtractTextReply {
        text,
        confidence: info.confidence as f64,
        corrected_errors: info.corrected_errors,
        repeats: info.repeats,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        request_id: String::new(),
    })
}

pub fn process_extract_image(req: ExtractImageRequest) -> Result<ExtractImageReply, Status> {
    let start = Instant::now();
    check_size(&req.image)?;
    let img = wm_core::imageio::decode_rgb(&req.image).map_err(map_status)?;
    let params = wm_core::ExtractParams {
        algo: match req.algo {
            1 => wm_core::Algo::Lsb,
            _ => wm_core::Algo::Dct,
        },
        key: req.key,
        lsb_depth: if req.lsb_depth == 2 { 2 } else { 1 },
    };
    let (w, h, bits, info) = wm_core::extract_bitmap(&img, &params).map_err(map_status)?;
    let gray = wm_core::bitmap::bits_to_gray(w, h, &bits);
    let out = wm_core::imageio::encode_rgb(
        &image::DynamicImage::ImageLuma8(gray).to_rgb8(),
        wm_core::OutputFormat::Png,
        95,
    )
    .map_err(map_status)?;
    Ok(ExtractImageReply {
        image: out,
        wm_width: w as u32,
        wm_height: h as u32,
        confidence: info.confidence as f64,
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        request_id: String::new(),
    })
}

// ---------- 异步服务实现 ----------
//
// 单请求模式：克隆信号量许可进入阻塞任务，避免 self 生命周期问题。

#[tonic::async_trait]
impl HiddenWm for WmService {
    async fn embed_text(
        &self,
        request: Request<EmbedTextRequest>,
    ) -> Result<Response<EmbedReply>, Status> {
        let sem = self.semaphore.clone();
        let req = request.into_inner();
        let reply = tokio::task::spawn_blocking(move || {
            let _permit = sem;
            process_embed_text(req)
        })
        .await
        .map_err(|e| Status::internal(format!("join: {e}")))??;
        Ok(Response::new(reply))
    }

    async fn embed_image(
        &self,
        request: Request<EmbedImageRequest>,
    ) -> Result<Response<EmbedReply>, Status> {
        let sem = self.semaphore.clone();
        let req = request.into_inner();
        let reply = tokio::task::spawn_blocking(move || {
            let _permit = sem;
            process_embed_image(req)
        })
        .await
        .map_err(|e| Status::internal(format!("join: {e}")))??;
        Ok(Response::new(reply))
    }

    async fn extract_text(
        &self,
        request: Request<ExtractTextRequest>,
    ) -> Result<Response<ExtractTextReply>, Status> {
        let sem = self.semaphore.clone();
        let req = request.into_inner();
        let reply = tokio::task::spawn_blocking(move || {
            let _permit = sem;
            process_extract_text(req)
        })
        .await
        .map_err(|e| Status::internal(format!("join: {e}")))??;
        Ok(Response::new(reply))
    }

    async fn extract_image(
        &self,
        request: Request<ExtractImageRequest>,
    ) -> Result<Response<ExtractImageReply>, Status> {
        let sem = self.semaphore.clone();
        let req = request.into_inner();
        let reply = tokio::task::spawn_blocking(move || {
            let _permit = sem;
            process_extract_image(req)
        })
        .await
        .map_err(|e| Status::internal(format!("join: {e}")))??;
        Ok(Response::new(reply))
    }

    type BatchEmbedTextStream = ReceiverStream<Result<EmbedReply, Status>>;

    async fn batch_embed_text(
        &self,
        request: Request<Streaming<EmbedTextRequest>>,
    ) -> Result<Response<Self::BatchEmbedTextStream>, Status> {
        let mut incoming = request.into_inner();
        let (tx, rx) = mpsc::channel::<Result<EmbedReply, Status>>(64);
        let sem = self.semaphore.clone();
        let max_bytes = self.max_image_bytes;
        tokio::spawn(async move {
            while let Ok(Some(req)) = incoming.message().await {
                if req.image.len() > max_bytes {
                    let _ = tx
                        .send(Err(Status::invalid_argument("image exceeds limit")))
                        .await;
                    continue;
                }
                // 先拿许可再派发，避免大图同时打爆内存
                let Ok(permit) = sem.clone().acquire_owned().await else {
                    break;
                };
                let tx2 = tx.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    match tokio::task::spawn_blocking(move || process_embed_text(req)).await {
                        Ok(Ok(reply)) => {
                            let _ = tx2.send(Ok(reply)).await;
                        }
                        Ok(Err(status)) => {
                            let _ = tx2.send(Err(status)).await;
                        }
                        Err(e) => {
                            let _ =
                                tx2.send(Err(Status::internal(format!("join: {e}")))).await;
                        }
                    }
                });
            }
        });
        Ok(Response::new(ReceiverStream::new(rx)))
    }

    type BatchExtractTextStream = ReceiverStream<Result<ExtractTextReply, Status>>;

    async fn batch_extract_text(
        &self,
        request: Request<Streaming<ExtractTextRequest>>,
    ) -> Result<Response<Self::BatchExtractTextStream>, Status> {
        let mut incoming = request.into_inner();
        let (tx, rx) = mpsc::channel::<Result<ExtractTextReply, Status>>(64);
        let sem = self.semaphore.clone();
        let max_bytes = self.max_image_bytes;
        tokio::spawn(async move {
            while let Ok(Some(req)) = incoming.message().await {
                if req.image.len() > max_bytes {
                    let _ = tx
                        .send(Err(Status::invalid_argument("image exceeds limit")))
                        .await;
                    continue;
                }
                let Ok(permit) = sem.clone().acquire_owned().await else {
                    break;
                };
                let tx2 = tx.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    match tokio::task::spawn_blocking(move || process_extract_text(req)).await {
                        Ok(Ok(reply)) => {
                            let _ = tx2.send(Ok(reply)).await;
                        }
                        Ok(Err(status)) => {
                            let _ = tx2.send(Err(status)).await;
                        }
                        Err(e) => {
                            let _ =
                                tx2.send(Err(Status::internal(format!("join: {e}")))).await;
                        }
                    }
                });
            }
        });
        Ok(Response::new(ReceiverStream::new(rx)))
    }

    async fn health(
        &self,
        _request: Request<HealthRequest>,
    ) -> Result<Response<HealthReply>, Status> {
        Ok(Response::new(HealthReply {
            version: env!("CARGO_PKG_VERSION").into(),
            ready: true,
        }))
    }
}
