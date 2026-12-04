use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 使用 vendored protoc，避免要求系统安装 protoc（Windows 友好）
    let protoc = protoc_bin_vendored::protoc_bin_path()?;
    // prost-build / tonic-build 读取 PROTOC 环境变量
    std::env::set_var("PROTOC", protoc);

    let out_dir = PathBuf::from(std::env::var("OUT_DIR")?);
    tonic_build::configure()
        .build_client(true) // 生成客户端供集成测试与 Rust 调用方使用
        .compile_protos(
            &["proto/hiddenwm/v1/hiddenwm.proto"],
            &["proto"],
        )?;
    let _ = out_dir;
    Ok(())
}
