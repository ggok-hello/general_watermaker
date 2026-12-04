//! wm-server 库形式入口：便于集成测试复用服务实现（main.rs 仅保留启动逻辑）。

pub mod config;

// tonic-build 生成的代码模块（OUT_DIR/hiddenwm.v1.rs）
pub mod pb {
    tonic::include_proto!("hiddenwm.v1");
}

pub mod service;
