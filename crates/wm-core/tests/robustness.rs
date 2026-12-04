//! 鲁棒性测试：DCT 嵌入后经受 JPEG 有损重编码再提取。

use wm_core::imageio;
use wm_core::types::{EmbedParams, ExtractParams};
use wm_core::{embed_text, extract_text, RgbImage};

fn noise_img(w: u32, h: u32, seed: u64) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        let v = |s: u64| {
            let mut z = (x as u64)
                .wrapping_mul(73856093)
                ^ (y as u64)
                    .wrapping_mul(19349663)
                ^ (seed + s).wrapping_mul(83492791);
            z = z
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (z >> 33) as u8
        };
        image::Rgb([v(1), v(2), v(3)])
    })
}

/// 模拟 JPEG 往返：编码为 JPEG（指定质量）再解码
fn jpeg_roundtrip(img: &RgbImage, quality: u8) -> RgbImage {
    let bytes = imageio::encode_rgb(img, wm_core::OutputFormat::Jpeg, quality).unwrap();
    imageio::decode_rgb(&bytes).unwrap()
}

#[test]
fn dct_survives_jpeg_q95() {
    let mut img = noise_img(1024, 1024, 21);
    let text = "泄露溯源-用户10086";
    embed_text(&mut img, text, &EmbedParams::default()).unwrap();
    let degraded = jpeg_roundtrip(&img, 95);
    let (out, _) = extract_text(&degraded, &ExtractParams::default()).unwrap();
    assert_eq!(out, text, "q95 必须无损恢复");
}

#[test]
fn dct_survives_jpeg_q85() {
    let mut img = noise_img(1024, 1024, 22);
    let text = "robust-watermark-q85";
    embed_text(&mut img, text, &EmbedParams::default()).unwrap();
    let degraded = jpeg_roundtrip(&img, 85);
    let (out, info) = extract_text(&degraded, &ExtractParams::default()).unwrap();
    assert_eq!(out, text, "q85 必须恢复（RS 兜底）");
    assert!(info.confidence > 0.8);
}

#[test]
fn dct_survives_jpeg_q75() {
    let mut img = noise_img(1024, 1024, 23);
    let text = "q75-threshold-test";
    embed_text(&mut img, text, &EmbedParams::default()).unwrap();
    let degraded = jpeg_roundtrip(&img, 75);
    let (out, info) = extract_text(&degraded, &ExtractParams::default()).unwrap();
    assert_eq!(out, text, "q75 应恢复（计划验收线）");
    // 低质量下允许出现纠错
    println!("q75: confidence={}, corrected={}", info.confidence, info.corrected_errors);
}

#[test]
fn lsb_does_not_survive_jpeg_documented() {
    // 文档化行为：LSB 不抗有损压缩（此处仅验证不会 panic，而是提取失败或内容不符）
    let mut img = noise_img(600, 400, 24);
    let p = EmbedParams {
        algo: wm_core::Algo::Lsb,
        ..Default::default()
    };
    embed_text(&mut img, "will not survive", &p).unwrap();
    let degraded = jpeg_roundtrip(&img, 95);
    let r = extract_text(
        &degraded,
        &ExtractParams {
            algo: wm_core::Algo::Lsb,
            ..Default::default()
        },
    );
    // 失败形态不定（FrameNotFound / CrcMismatch / 错误文本），只要不 panic
    if let Ok((out, _)) = r {
        assert_ne!(out, "will not survive");
    }
}

#[test]
fn dct_survives_mild_noise() {
    let mut img = noise_img(1024, 1024, 25);
    let text = "noise-resistant";
    embed_text(&mut img, text, &EmbedParams::default()).unwrap();
    // 注入轻度噪声（σ≈4 的确定性扰动）
    let mut noisy = img.clone();
    for (i, px) in noisy.pixels_mut().enumerate() {
        let mut c = px.0;
        for ch in c.iter_mut() {
            let delta = ((i + *ch as usize) % 9) as i32 - 4;
            let v = *ch as i32 + delta;
            *ch = v.clamp(0, 255) as u8;
        }
        *px = image::Rgb(c);
    }
    let (out, _) = extract_text(&noisy, &ExtractParams::default()).unwrap();
    assert_eq!(out, text);
}
