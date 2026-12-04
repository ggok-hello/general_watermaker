//! 性能基准：criterion。尺寸 {800x600, 2000x2000, 4000x4000} × {lsb, dct} × {embed, extract}。
//!
//! 运行：cargo bench -p wm-core
//! 目标（4000x4000，release）：LSB embed/extract < 40ms；DCT embed < 200ms、extract < 150ms

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use wm_core::types::{EmbedParams, ExtractParams};
use wm_core::{embed_text, extract_text, RgbImage};

fn gen_img(w: u32, h: u32, seed: u64) -> RgbImage {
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

const TEXT: &str = "benchmark payload 溯源水印测试 UID:0001";

fn bench_group(c: &mut Criterion, label: &str, w: u32, h: u32) {
    let mut group = c.benchmark_group(label);
    group.throughput(Throughput::Bytes((w as u64) * (h as u64) * 3));

    // DCT embed / extract
    group.bench_function("dct_embed", |b| {
        b.iter_batched(
            || gen_img(w, h, 1),
            |mut img| {
                embed_text(black_box(&mut img), TEXT, &EmbedParams::default()).unwrap();
            },
            criterion::BatchSize::LargeInput,
        )
    });
    group.bench_function("dct_extract", |b| {
        let mut img = gen_img(w, h, 1);
        embed_text(&mut img, TEXT, &EmbedParams::default()).unwrap();
        b.iter(|| {
            let (t, _) = extract_text(black_box(&img), &ExtractParams::default()).unwrap();
            assert_eq!(t, TEXT);
        })
    });

    // LSB embed / extract
    let lsb_embed = EmbedParams {
        algo: wm_core::Algo::Lsb,
        ..Default::default()
    };
    let lsb_extract = ExtractParams {
        algo: wm_core::Algo::Lsb,
        ..Default::default()
    };
    group.bench_function("lsb_embed", |b| {
        b.iter_batched(
            || gen_img(w, h, 2),
            |mut img| {
                embed_text(black_box(&mut img), TEXT, &lsb_embed).unwrap();
            },
            criterion::BatchSize::LargeInput,
        )
    });
    group.bench_function("lsb_extract", |b| {
        let mut img = gen_img(w, h, 2);
        embed_text(&mut img, TEXT, &lsb_embed).unwrap();
        b.iter(|| {
            let (t, _) = extract_text(black_box(&img), &lsb_extract).unwrap();
            assert_eq!(t, TEXT);
        })
    });

    group.finish();
}

fn bench_800x600(c: &mut Criterion) {
    bench_group(c, "800x600", 800, 600);
}
fn bench_2000x2000(c: &mut Criterion) {
    bench_group(c, "2000x2000", 2000, 2000);
}
fn bench_4000x4000(c: &mut Criterion) {
    bench_group(c, "4000x4000", 4000, 4000);
}

criterion_group!(
    benches,
    bench_800x600,
    bench_2000x2000,
    bench_4000x4000
);
criterion_main!(benches);
