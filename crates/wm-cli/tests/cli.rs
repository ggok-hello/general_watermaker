//! CLI 集成测试：真实子进程调用，验证 JSON 契约与退出码矩阵。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tempfile::TempDir;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_hidden-wm")
}

/// 程序生成测试 PNG（wm-core 编码，保证确定性）
fn make_test_png(dir: &TempDir, name: &str, w: u32, h: u32) -> PathBuf {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * 3 + y) % 256) as u8])
    });
    let bytes = wm_core::imageio::encode_rgb(&img, wm_core::OutputFormat::Png, 95).unwrap();
    let p = dir.path().join(name);
    std::fs::write(&p, &bytes).unwrap();
    p
}

fn run(args: &[&str], stdin: Option<&[u8]>) -> (i32, String, Vec<u8>) {
    let mut cmd = Command::new(bin());
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn");
    if let Some(data) = stdin {
        child.stdin.as_mut().unwrap().write_all(data).unwrap();
    }
    let out = child.wait_with_output().expect("wait");
    (
        out.status.code().unwrap_or(-1) as i32,
        String::from_utf8_lossy(&out.stdout).to_string(),
        out.stderr,
    )
}

#[test]
fn info_reports_capacity() {
    let dir = TempDir::new().unwrap();
    let png = make_test_png(&dir, "info.png", 200, 150);
    let (code, stdout, _) = run(&[bin(), "info", "--in", png.to_str().unwrap()], None);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["width"], 200);
    assert_eq!(v["capacity_dct_bits"], 25 * 18);
    assert_eq!(v["capacity_lsb_d1_bits"], 200 * 150 * 3);
}

#[test]
fn embed_extract_text_roundtrip() {
    let dir = TempDir::new().unwrap();
    let png = make_test_png(&dir, "host.png", 600, 600);
    let stego = dir.path().join("stego.png");
    let stego_s = stego.to_str().unwrap();

    let (code, stdout, _) = run(
        &[
            bin(), "embed", "text",
            "--in", png.to_str().unwrap(),
            "--text", "溯源测试-工单A10086",
            "--out", stego_s,
        ],
        None,
    );
    assert_eq!(code, 0, "stdout: {stdout}");
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["action"], "embed-text");

    let (code, stdout, _) = run(&[bin(), "extract", "text", "--in", stego_s], None);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["text"], "溯源测试-工单A10086");
    assert!(v["confidence"].as_f64().unwrap() > 0.9);
}

#[test]
fn extract_text_missing_gives_code_4() {
    let dir = TempDir::new().unwrap();
    let png = make_test_png(&dir, "clean.png", 600, 600);
    let (code, _, stderr) = run(&[bin(), "extract", "text", "--in", png.to_str().unwrap()], None);
    assert_eq!(code, 4, "未找到水印退出码 4，实际 {code}");
    // 错误 JSON 走 stderr
    let err_json = String::from_utf8_lossy(&stderr);
    assert!(err_json.contains("\"code\":4"), "stderr: {err_json}");
}

#[test]
fn bad_params_gives_code_2() {
    let dir = TempDir::new().unwrap();
    let png = make_test_png(&dir, "x.png", 64, 64);
    // 非法 lsb_depth → clap 校验或 BadParams；非法 ecc 值由 clap 拒绝（退出码 2）
    let (code, _, _) = run(
        &[
            bin(), "embed", "text",
            "--in", png.to_str().unwrap(),
            "--text", "x",
            "--out", dir.path().join("o.png").to_str().unwrap(),
            "--ecc", "bogus",
        ],
        None,
    );
    assert_eq!(code, 2, "clap 参数错误退出码 2");
}

#[test]
fn pipe_embed_extract_roundtrip() {
    let dir = TempDir::new().unwrap();
    let png = make_test_png(&dir, "pipe.png", 800, 800);
    let bytes = std::fs::read(&png).unwrap();

    // pipe embed-text：stdout = 结果图像字节，stderr = JSON 元数据
    let mut child = Command::new(bin())
        .args(["pipe", "embed-text", "--text", "pipe-mode-test", "--format", "png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.as_mut().unwrap().write_all(&bytes).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    let meta: serde_json::Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    assert_eq!(meta["event"], "done");
    assert!(meta["elapsed_ms"].as_u64().is_some());

    // pipe extract-text：stdout = 单行 JSON
    let (code, stdout, _) = run(&[bin(), "pipe", "extract-text"], Some(&out.stdout));
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["text"], "pipe-mode-test");
}

#[test]
fn batch_manifest_processes_all_jobs() {
    let dir = TempDir::new().unwrap();
    let a = make_test_png(&dir, "a.png", 500, 500);
    let b = make_test_png(&dir, "b.png", 500, 500);
    let manifest = serde_json::json!([
        {"in": a.to_str().unwrap(), "text": "job-1", "out": dir.path().join("a-wm.png").to_str().unwrap()},
        {"in": b.to_str().unwrap(), "text": "job-2", "out": dir.path().join("b-wm.png").to_str().unwrap()},
    ]);
    let mp = dir.path().join("manifest.json");
    std::fs::write(&mp, manifest.to_string()).unwrap();
    let (code, stdout, _) = run(&[bin(), "batch", "--manifest", mp.to_str().unwrap()], None);
    assert_eq!(code, 0, "stdout: {stdout}");
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(v["total"], 2);
    assert_eq!(v["failed"], 0);
    assert!(dir.path().join("a-wm.png").exists());
}
