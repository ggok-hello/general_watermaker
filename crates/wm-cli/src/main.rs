//! hidden-wm 命令行工具。
//!
//! 三种模式：
//! 1. 文件模式：输入/输出走文件，结果 JSON 走 stdout
//! 2. 管道模式（`pipe`）：stdin 裸图字节 → stdout 裸结果字节，stderr 单行 JSON 元数据
//!    （Java ProcessBuilder 集成无需临时文件）
//! 3. 批量模式（`batch`）：manifest JSON 描述多任务，rayon 并行处理
//!
//! 退出码契约：0 成功 / 2 参数错误 / 3 解码失败 / 4 未找到水印 / 5 容量不足 / 6 IO 错误

use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;
use wm_core::types::{Algo, EccMode, EmbedParams, ExtractParams, OutputFormat};
use wm_core::{WmError, RgbImage};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum AlgoArg {
    Lsb,
    Dct,
}

impl AlgoArg {
    fn to_core(self) -> Algo {
        match self {
            AlgoArg::Lsb => Algo::Lsb,
            AlgoArg::Dct => Algo::Dct,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum EccArg {
    None,
    Hamming,
    Rs,
}

impl EccArg {
    fn to_core(self) -> EccMode {
        match self {
            EccArg::None => EccMode::None,
            EccArg::Hamming => EccMode::Hamming,
            EccArg::Rs => EccMode::Rs,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum FormatArg {
    Png,
    Jpeg,
}

impl FormatArg {
    fn to_core(self) -> OutputFormat {
        match self {
            FormatArg::Png => OutputFormat::Png,
            FormatArg::Jpeg => OutputFormat::Jpeg,
        }
    }
}

/// 解析 "0x1a2b" 或十进制的密钥
fn parse_key(s: &str) -> Result<u64, String> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|e| format!("invalid key hex: {e}"))
    } else {
        s.parse::<u64>().map_err(|e| format!("invalid key: {e}"))
    }
}

#[derive(Parser)]
#[command(name = "hidden-wm", version, about = "隐藏水印：图片盲水印/隐写工具", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 嵌入水印
    Embed {
        #[command(subcommand)]
        kind: EmbedKind,
    },
    /// 提取水印
    Extract {
        #[command(subcommand)]
        kind: ExtractKind,
    },
    /// 查询图像尺寸与各算法容量
    Info {
        /// 输入图像路径
        #[arg(long = "in")]
        in_path: PathBuf,
    },
    /// 管道模式：字节流进出（适合 Java ProcessBuilder）
    Pipe {
        #[command(subcommand)]
        kind: PipeKind,
    },
    /// 批量嵌入：manifest JSON 多任务并行
    Batch {
        /// manifest 文件路径（JSON 数组）
        #[arg(long)]
        manifest: PathBuf,
    },
}

#[derive(Subcommand)]
enum EmbedKind {
    /// 嵌入文本水印
    Text {
        /// 输入图像路径
        #[arg(long = "in")]
        in_path: PathBuf,
        /// 水印文本（UTF-8，支持中文）
        #[arg(long)]
        text: String,
        /// 输出图像路径
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_enum, default_value = "dct")]
        algo: AlgoArg,
        /// DCT 强度 α（12-64，默认 24）
        #[arg(long, default_value_t = 24.0)]
        strength: f32,
        /// 键控置换密钥（0x 十六进制或十进制，0=禁用置换）
        #[arg(long, default_value = "0x5A17000000000001")]
        key: String,
        #[arg(long, value_enum, default_value = "rs")]
        ecc: EccArg,
        /// LSB 深度（1 或 2）
        #[arg(long, default_value_t = 1)]
        lsb_depth: u8,
        #[arg(long, value_enum, default_value = "png")]
        format: FormatArg,
        /// JPEG 质量（1-100）
        #[arg(long, default_value_t = 95)]
        quality: u8,
    },
    /// 嵌入图片水印（图片隐写图片）
    Image {
        #[arg(long = "in")]
        in_path: PathBuf,
        /// 水印图片路径（自动灰度化+抖动）
        #[arg(long)]
        wm: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// 水印位图宽度（缺省时按容量自动计算）
        #[arg(long)]
        wm_width: Option<u16>,
        #[arg(long, value_enum, default_value = "dct")]
        algo: AlgoArg,
        #[arg(long, default_value_t = 24.0)]
        strength: f32,
        #[arg(long, default_value = "0x5A17000000000001")]
        key: String,
        #[arg(long, value_enum, default_value = "rs")]
        ecc: EccArg,
        #[arg(long, default_value_t = 1)]
        lsb_depth: u8,
        #[arg(long, value_enum, default_value = "png")]
        format: FormatArg,
        #[arg(long, default_value_t = 95)]
        quality: u8,
    },
}

#[derive(Subcommand)]
enum ExtractKind {
    /// 提取文本水印
    Text {
        #[arg(long = "in")]
        in_path: PathBuf,
        #[arg(long, value_enum, default_value = "dct")]
        algo: AlgoArg,
        #[arg(long, default_value = "0x5A17000000000001")]
        key: String,
        #[arg(long, default_value_t = 1)]
        lsb_depth: u8,
    },
    /// 提取图片水印（输出 PNG）
    Image {
        #[arg(long = "in")]
        in_path: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_enum, default_value = "dct")]
        algo: AlgoArg,
        #[arg(long, default_value = "0x5A17000000000001")]
        key: String,
        #[arg(long, default_value_t = 1)]
        lsb_depth: u8,
    },
}

#[derive(Subcommand)]
enum PipeKind {
    /// stdin 图像字节 → stdout 含水印图像字节，stderr 单行 JSON
    EmbedText {
        #[arg(long, value_enum, default_value = "dct")]
        algo: AlgoArg,
        #[arg(long)]
        text: String,
        #[arg(long, default_value_t = 24.0)]
        strength: f32,
        #[arg(long, default_value = "0x5A17000000000001")]
        key: String,
        #[arg(long, value_enum, default_value = "rs")]
        ecc: EccArg,
        #[arg(long, default_value_t = 1)]
        lsb_depth: u8,
        #[arg(long, value_enum, default_value = "jpeg")]
        format: FormatArg,
        #[arg(long, default_value_t = 95)]
        quality: u8,
    },
    /// stdin 图像字节 → stdout 单行 JSON（文本结果）
    ExtractText {
        #[arg(long, value_enum, default_value = "dct")]
        algo: AlgoArg,
        #[arg(long, default_value = "0x5A17000000000001")]
        key: String,
        #[arg(long, default_value_t = 1)]
        lsb_depth: u8,
    },
}

// ---------- JSON 输出契约 ----------

#[derive(Serialize)]
struct ImageMeta {
    width: u32,
    height: u32,
    format: Option<&'static str>,
}

#[derive(Serialize)]
struct EmbedMeta {
    capacity_bits: u64,
    used_bits: u64,
    repeats: u32,
}

#[derive(Serialize)]
struct CliResult {
    ok: bool,
    action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    confidence: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    corrected_errors: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repeats: Option<u32>,
    elapsed_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<ImageMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    embed: Option<EmbedMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<i32>,
}

#[derive(Serialize)]
struct InfoResult {
    ok: bool,
    action: String,
    width: u32,
    height: u32,
    format: Option<&'static str>,
    capacity_lsb_d1_bits: u64,
    capacity_lsb_d2_bits: u64,
    capacity_dct_bits: u64,
}

fn to_params(algo: AlgoArg, strength: f32, key: &str, ecc: EccArg, lsb_depth: u8) -> Result<EmbedParams, String> {
    Ok(EmbedParams {
        algo: algo.to_core(),
        strength,
        key: parse_key(key)?,
        ecc: ecc.to_core(),
        lsb_depth,
    })
}

fn to_extract_params(algo: AlgoArg, key: &str, lsb_depth: u8) -> Result<ExtractParams, String> {
    Ok(ExtractParams {
        algo: algo.to_core(),
        key: parse_key(key)?,
        lsb_depth,
    })
}

fn read_image_file(path: &Path) -> Result<(RgbImage, Option<&'static str>), WmError> {
    let bytes = std::fs::read(path).map_err(|e| WmError::Decode(format!("read file {path:?}: {e}")))?;
    let fmt = wm_core::imageio::detect_format(&bytes);
    let img = wm_core::imageio::decode_rgb(&bytes)?;
    Ok((img, fmt))
}

fn image_meta(img: &RgbImage, fmt: Option<&'static str>) -> ImageMeta {
    ImageMeta {
        width: img.width(),
        height: img.height(),
        format: fmt,
    }
}

fn write_result(result: &CliResult) {
    let json = serde_json::to_string(result).expect("serialize result");
    println!("{json}");
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            // main 层兜底：参数类错误输出 JSON 到 stderr
            eprintln!(
                "{}",
                serde_json::json!({"ok": false, "error": e.to_string(), "code": e.code()})
            );
            ExitCode::from(e.code().max(1) as u8)
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode, WmError> {
    match cli.command {
        Commands::Info { in_path } => cmd_info(&in_path),
        Commands::Embed { kind } => match kind {
            EmbedKind::Text { .. } => cmd_embed_text(kind),
            EmbedKind::Image { .. } => cmd_embed_image(kind),
        },
        Commands::Extract { kind } => match kind {
            ExtractKind::Text { .. } => cmd_extract_text(kind),
            ExtractKind::Image { .. } => cmd_extract_image(kind),
        },
        Commands::Pipe { kind } => cmd_pipe(kind),
        Commands::Batch { manifest } => cmd_batch(&manifest),
    }
}

fn cmd_info(in_path: &Path) -> Result<ExitCode, WmError> {
    let (img, fmt) = read_image_file(in_path)?;
    let result = InfoResult {
        ok: true,
        action: "info".into(),
        width: img.width(),
        height: img.height(),
        format: fmt,
        capacity_lsb_d1_bits: wm_core::capacity(&img, Algo::Lsb, 1),
        capacity_lsb_d2_bits: wm_core::capacity(&img, Algo::Lsb, 2),
        capacity_dct_bits: wm_core::capacity(&img, Algo::Dct, 1),
    };
    println!("{}", serde_json::to_string(&result).expect("serialize"));
    Ok(ExitCode::SUCCESS)
}

fn cmd_embed_text(kind: EmbedKind) -> Result<ExitCode, WmError> {
    // 借助解构获取参数（clap 已校验齐全）
    let EmbedKind::Text {
        in_path,
        text,
        out,
        algo,
        strength,
        key,
        ecc,
        lsb_depth,
        format,
        quality,
    } = kind
    else {
        unreachable!("cmd_embed_text 只接收 Text 分支");
    };
    let start = Instant::now();
    let params = to_params(algo, strength, &key, ecc, lsb_depth)
        .map_err(|m| WmError::BadParams(m))?;
    let (mut img, fmt) = read_image_file(&in_path)?;
    let report = wm_core::embed_text(&mut img, &text, &params)?;
    let bytes = wm_core::imageio::encode_rgb(&img, format.to_core(), quality)?;
    std::fs::write(&out, &bytes).map_err(|e| WmError::Encode(format!("write {out:?}: {e}")))?;
    write_result(&CliResult {
        ok: true,
        action: "embed-text".into(),
        text: None,
        confidence: None,
        corrected_errors: None,
        repeats: Some(report.repeats),
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        image: Some(image_meta(&img, fmt)),
        embed: Some(EmbedMeta {
            capacity_bits: report.capacity_bits,
            used_bits: report.used_bits,
            repeats: report.repeats,
        }),
        error: None,
        code: None,
    });
    Ok(ExitCode::SUCCESS)
}

fn cmd_embed_image(kind: EmbedKind) -> Result<ExitCode, WmError> {
    let EmbedKind::Image {
        in_path,
        wm,
        out,
        wm_width,
        algo,
        strength,
        key,
        ecc,
        lsb_depth,
        format,
        quality,
    } = kind
    else {
        unreachable!();
    };
    let start = Instant::now();
    let params = to_params(algo, strength, &key, ecc, lsb_depth)
        .map_err(WmError::BadParams)?;
    let (mut img, fmt) = read_image_file(&in_path)?;

    // 水印图：灰度 → 缩放 → 抖动（容量自动适配）
    let wm_bytes = std::fs::read(&wm).map_err(|e| WmError::Decode(format!("read {wm:?}: {e}")))?;
    let gray = wm_core::imageio::decode_gray(&wm_bytes)?;
    let cap = wm_core::capacity(&img, params.algo, params.lsb_depth);
    let (wm_w, bits) =
        wm_core::bitmap::prepare_square(&gray, cap, params.ecc, wm_width)?;
    let report = wm_core::embed_bitmap(&mut img, wm_w, wm_w, &bits, &params)?;

    let bytes = wm_core::imageio::encode_rgb(&img, format.to_core(), quality)?;
    std::fs::write(&out, &bytes).map_err(|e| WmError::Encode(format!("write {out:?}: {e}")))?;
    write_result(&CliResult {
        ok: true,
        action: "embed-image".into(),
        text: None,
        confidence: None,
        corrected_errors: None,
        repeats: Some(report.repeats),
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        image: Some(image_meta(&img, fmt)),
        embed: Some(EmbedMeta {
            capacity_bits: report.capacity_bits,
            used_bits: report.used_bits,
            repeats: report.repeats,
        }),
        error: None,
        code: None,
    });
    Ok(ExitCode::SUCCESS)
}

fn cmd_extract_text(kind: ExtractKind) -> Result<ExitCode, WmError> {
    let ExtractKind::Text {
        in_path,
        algo,
        key,
        lsb_depth,
    } = kind
    else {
        unreachable!();
    };
    let start = Instant::now();
    let params = to_extract_params(algo, &key, lsb_depth).map_err(WmError::BadParams)?;
    let (img, fmt) = read_image_file(&in_path)?;
    let (text, info) = wm_core::extract_text(&img, &params)?;
    write_result(&CliResult {
        ok: true,
        action: "extract-text".into(),
        text: Some(text),
        confidence: Some(info.confidence),
        corrected_errors: Some(info.corrected_errors),
        repeats: Some(info.repeats),
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        image: Some(image_meta(&img, fmt)),
        embed: None,
        error: None,
        code: None,
    });
    Ok(ExitCode::SUCCESS)
}

fn cmd_extract_image(kind: ExtractKind) -> Result<ExitCode, WmError> {
    let ExtractKind::Image {
        in_path,
        out,
        algo,
        key,
        lsb_depth,
    } = kind
    else {
        unreachable!();
    };
    let start = Instant::now();
    let params = to_extract_params(algo, &key, lsb_depth).map_err(WmError::BadParams)?;
    let (img, fmt) = read_image_file(&in_path)?;
    let (w, h, bits, info) = wm_core::extract_bitmap(&img, &params)?;
    let gray = wm_core::bitmap::bits_to_gray(w, h, &bits);
    let bytes = wm_core::imageio::encode_rgb(&image::DynamicImage::ImageLuma8(gray).to_rgb8(), OutputFormat::Png, 95)?;
    std::fs::write(&out, &bytes).map_err(|e| WmError::Encode(format!("write {out:?}: {e}")))?;
    write_result(&CliResult {
        ok: true,
        action: "extract-image".into(),
        text: None,
        confidence: Some(info.confidence),
        corrected_errors: Some(info.corrected_errors),
        repeats: Some(info.repeats),
        elapsed_ms: start.elapsed().as_secs_f64() * 1000.0,
        image: Some(image_meta(&img, fmt)),
        embed: None,
        error: None,
        code: None,
    });
    Ok(ExitCode::SUCCESS)
}

// ---------- 管道模式 ----------

fn read_stdin_bytes() -> Result<Vec<u8>, WmError> {
    let mut buf = Vec::new();
    std::io::stdin()
        .read_to_end(&mut buf)
        .map_err(|e| WmError::Decode(format!("read stdin: {e}")))?;
    Ok(buf)
}

fn stderr_json<T: Serialize>(v: &T) {
    let _ = writeln!(std::io::stderr(), "{}", serde_json::to_string(v).expect("serialize"));
}

fn cmd_pipe(kind: PipeKind) -> Result<ExitCode, WmError> {
    match kind {
        PipeKind::EmbedText {
            algo,
            text,
            strength,
            key,
            ecc,
            lsb_depth,
            format,
            quality,
        } => {
            let start = Instant::now();
            let params = to_params(algo, strength, &key, ecc, lsb_depth)
                .map_err(WmError::BadParams)?;
            let bytes_in = read_stdin_bytes()?;
            let mut img = wm_core::imageio::decode_rgb(&bytes_in)?;
            let report = wm_core::embed_text(&mut img, &text, &params)?;
            let out_bytes = wm_core::imageio::encode_rgb(&img, format.to_core(), quality)?;
            std::io::stdout()
                .write_all(&out_bytes)
                .map_err(|e| WmError::Encode(format!("write stdout: {e}")))?;
            stderr_json(&serde_json::json!({
                "event": "done",
                "width": img.width(),
                "height": img.height(),
                "capacity_bits": report.capacity_bits,
                "used_bits": report.used_bits,
                "repeats": report.repeats,
                "elapsed_ms": (start.elapsed().as_secs_f64() * 1000.0) as u64,
            }));
            Ok(ExitCode::SUCCESS)
        }
        PipeKind::ExtractText { algo, key, lsb_depth } => {
            let start = Instant::now();
            let params = to_extract_params(algo, &key, lsb_depth).map_err(WmError::BadParams)?;
            let bytes_in = read_stdin_bytes()?;
            let img = wm_core::imageio::decode_rgb(&bytes_in)?;
            let (text, info) = wm_core::extract_text(&img, &params)?;
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "action": "pipe-extract-text",
                    "text": text,
                    "confidence": info.confidence,
                    "corrected_errors": info.corrected_errors,
                    "repeats": info.repeats,
                    "elapsed_ms": (start.elapsed().as_secs_f64() * 1000.0) as u64,
                })
            );
            Ok(ExitCode::SUCCESS)
        }
    }
}

// ---------- 批量模式 ----------

#[derive(serde::Deserialize)]
struct BatchJob {
    #[serde(rename = "in")]
    in_path: PathBuf,
    text: String,
    out: PathBuf,
    #[serde(default)]
    algo: Option<String>,
    #[serde(default)]
    strength: Option<f32>,
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    ecc: Option<String>,
    #[serde(default)]
    lsb_depth: Option<u8>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    quality: Option<u8>,
}

#[derive(Serialize)]
struct BatchItemResult {
    index: usize,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    elapsed_ms: Option<f64>,
}

fn parse_algo_name(s: &str) -> Result<Algo, WmError> {
    match s {
        "lsb" => Ok(Algo::Lsb),
        "dct" => Ok(Algo::Dct),
        _ => Err(WmError::BadParams(format!("unknown algo {s}"))),
    }
}

fn parse_ecc_name(s: &str) -> Result<EccMode, WmError> {
    match s {
        "none" => Ok(EccMode::None),
        "hamming" => Ok(EccMode::Hamming),
        "rs" => Ok(EccMode::Rs),
        _ => Err(WmError::BadParams(format!("unknown ecc {s}"))),
    }
}

fn cmd_batch(manifest_path: &Path) -> Result<ExitCode, WmError> {
    let manifest_bytes = std::fs::read(manifest_path)
        .map_err(|e| WmError::Decode(format!("read manifest: {e}")))?;
    let jobs: Vec<BatchJob> = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| WmError::BadParams(format!("manifest parse: {e}")))?;

    // 任务级并行（每任务内部算法层已有数据并行）
    let results: Vec<BatchItemResult> = jobs
        .par_iter()
        .enumerate()
        .map(|(i, job)| {
            let start = Instant::now();
            let r = (|| -> Result<(), WmError> {
                let params = EmbedParams {
                    algo: job
                        .algo
                        .as_deref()
                        .map(parse_algo_name)
                        .transpose()?
                        .unwrap_or(Algo::Dct),
                    strength: job.strength.unwrap_or(24.0),
                    key: match &job.key {
                        Some(k) => parse_key(k).map_err(WmError::BadParams)?,
                        None => 0x5A17_0000_0000_0001,
                    },
                    ecc: job
                        .ecc
                        .as_deref()
                        .map(parse_ecc_name)
                        .transpose()?
                        .unwrap_or(EccMode::Rs),
                    lsb_depth: job.lsb_depth.unwrap_or(1),
                };
                let format = match job.format.as_deref() {
                    Some("jpeg") | Some("jpg") => OutputFormat::Jpeg,
                    _ => OutputFormat::Png,
                };
                let (mut img, _) = read_image_file(&job.in_path)?;
                wm_core::embed_text(&mut img, &job.text, &params)?;
                let bytes = wm_core::imageio::encode_rgb(&img, format, job.quality.unwrap_or(95))?;
                std::fs::write(&job.out, &bytes)
                    .map_err(|e| WmError::Encode(format!("write {0:?}: {e}", job.out)))?;
                Ok(())
            })();
            match r {
                Ok(()) => BatchItemResult {
                    index: i,
                    ok: true,
                    error: None,
                    code: None,
                    elapsed_ms: Some(start.elapsed().as_secs_f64() * 1000.0),
                },
                Err(e) => BatchItemResult {
                    index: i,
                    ok: false,
                    error: Some(e.to_string()),
                    code: Some(e.code()),
                    elapsed_ms: Some(start.elapsed().as_secs_f64() * 1000.0),
                },
            }
        })
        .collect();

    let all_ok = results.iter().all(|r| r.ok);
    println!("{}", serde_json::json!({
        "ok": all_ok,
        "action": "batch",
        "total": results.len(),
        "failed": results.iter().filter(|r| !r.ok).count(),
        "results": results,
    }));
    Ok(if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(4)
    })
}

// rayon 通过 wm-core 传递使用；此处显式引入 par_iter
use rayon::prelude::*;
