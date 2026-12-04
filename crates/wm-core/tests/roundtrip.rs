//! 集成测试：嵌入 → 提取全链路往返。

use wm_core::types::{Algo, EccMode, EmbedParams, ExtractParams};
use wm_core::{embed_bitmap, embed_text, extract_bitmap, extract_text, RgbImage};

fn grad_img(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
    })
}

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

#[test]
fn dct_text_roundtrip_various_sizes() {
    for (w, h) in [(64usize, 64usize), (300, 200), (800, 600)] {
        let mut img = noise_img(w as u32, h as u32, 10);
        let text = format!("溯源测试 UID:{w}x{h}");
        wm_core::embed_text(&mut img, &text, &EmbedParams::default()).unwrap();
        let (out, info) = wm_core::extract_text(&img, &ExtractParams::default()).unwrap();
        assert_eq!(out, text, "size {w}x{h}");
        assert!(info.confidence > 0.9);
    }
}

#[test]
fn lsb_text_roundtrip_exact() {
    let mut img = grad_img(400, 300);
    let p = EmbedParams {
        algo: Algo::Lsb,
        ecc: EccMode::Hamming,
        ..Default::default()
    };
    wm_core::embed_text(&mut img, "LSB 精确往返 PNG", &p).unwrap();
    let (out, _) = wm_core::extract_text(
        &img,
        &ExtractParams {
            algo: Algo::Lsb,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(out, "LSB 精确往返 PNG");
}

#[test]
fn lsb_roundtrip_max_length_payload() {
    // 400x300x3 = 360000 bit ≈ 45KB 容量；帧头/ECC 后仍可容纳数 KB
    let mut img = grad_img(400, 300);
    let text = "A".repeat(4096);
    let p = EmbedParams {
        algo: Algo::Lsb,
        ecc: EccMode::None,
        ..Default::default()
    };
    wm_core::embed_text(&mut img, &text, &p).unwrap();
    let (out, _) = wm_core::extract_text(
        &img,
        &ExtractParams {
            algo: Algo::Lsb,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(out, text);
}

#[test]
fn bitmap_roundtrip_lsb_pixel_exact() {
    let mut img = grad_img(500, 500);
    let wm_bits: Vec<bool> = (0..64 * 64).map(|i| (i * 7 + 3) % 5 < 2).collect();
    let p = EmbedParams {
        algo: Algo::Lsb,
        ..Default::default()
    };
    wm_core::embed_bitmap(&mut img, 64, 64, &wm_bits, &p).unwrap();
    let (w, h, bits, _) = wm_core::extract_bitmap(
        &img,
        &ExtractParams {
            algo: Algo::Lsb,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!((w, h), (64, 64));
    assert_eq!(bits, wm_bits, "LSB 路线位图必须逐位一致");
}

#[test]
fn bitmap_roundtrip_dct_high_match() {
    let mut img = noise_img(1024, 1024, 77);
    let wm_bits: Vec<bool> = (0..64 * 64).map(|i| (i % 11) < 5).collect();
    wm_core::embed_bitmap(&mut img, 64, 64, &wm_bits, &EmbedParams::default()).unwrap();
    let (_, _, bits, info) = wm_core::extract_bitmap(&img, &ExtractParams::default()).unwrap();
    let agree = bits
        .iter()
        .zip(wm_bits.iter())
        .filter(|(a, b)| a == b)
        .count() as f64
        / wm_bits.len() as f64;
    assert!(agree > 0.99, "clean channel bitmap match {agree}");
    assert!(info.confidence > 0.9);
}

#[test]
fn too_small_reports_needed_and_available() {
    let mut img = grad_img(16, 16);
    let r = wm_core::embed_text(&mut img, "x".repeat(1000).as_str(), &EmbedParams::default());
    match r {
        Err(wm_core::WmError::TooSmall {
            needed_bits,
            available_bits,
        }) => {
            assert!(needed_bits > available_bits);
            assert_eq!(available_bits, 4); // 16x16 → 2x2 blocks
        }
        other => panic!("expected TooSmall, got {other:?}"),
    }
}

#[test]
fn capacity_info() {
    let img = grad_img(800, 600);
    assert_eq!(wm_core::capacity(&img, Algo::Lsb, 1), 800 * 600 * 3);
    assert_eq!(wm_core::capacity(&img, Algo::Lsb, 2), 800 * 600 * 6);
    assert_eq!(wm_core::capacity(&img, Algo::Dct, 1), 100 * 75);
}
