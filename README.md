# 隐藏水印（hidden-wm）

> 📘 **完整使用说明见 [docs/usage.md](docs/usage.md)**（快速上手、CLI 参数参考、Java 接入、FAQ）

Rust 实现的高性能图片隐藏水印（盲水印/隐写）库，提供 **三种调用方式** 供 Java 等语言集成：

| 调用方式 | 产物 | 适用场景 |
|---|---|---|
| **JNI 动态库** | `hidden_wm_jni.dll/.so/.dylib` | 进程内调用，性能最高，无启动开销 |
| **CLI 子进程** | `hidden-wm`（含管道模式） | Java `ProcessBuilder` 启动调用，隔离性好，无需临时文件 |
| **gRPC 服务** | `hidden-wm-server` | 高并发批量处理，常驻服务 |

## 支持的算法

| 算法 | 特点 | 适用场景 |
|---|---|---|
| **DCT 频域**（默认） | 抗 JPEG 压缩（q≥75 稳定存活）、盲提取、支持中文文本 | 泄露溯源、版权标识 |
| **LSB 像素域** | 最快（4000×4000 < 40ms）、容量大 | 无损通道（PNG）传输不改图 |

两种算法均支持：文本水印（UTF-8）与图片水印（抖动二值化嵌入）。

## 快速开始（构建）

```bash
# 本地构建（Windows 需 MSVC Build Tools，或使用 gnu 工具链）
cargo build --release

# 运行全部测试
cargo test --workspace

# 性能基准
cargo bench -p wm-core
```

## CLI 用法

```bash
# 嵌入文本水印（DCT，默认 RS 纠错）
hidden-wm embed text --in host.png --text "溯源 UID:10086" --out stego.png

# 提取
hidden-wm extract text --in stego.png
# {"ok":true,"action":"extract-text","text":"溯源 UID:10086","confidence":0.98,...}

# 图片水印
hidden-wm embed image --in host.png --wm logo.png --out stego.png
hidden-wm extract image --in stego.png --out recovered.png

# 管道模式（Java ProcessBuilder：stdin 图像字节 → stdout 结果字节）
hidden-wm pipe embed-text --text "UID:10086" --format jpeg < host.png > stego.jpg
hidden-wm pipe extract-text < stego.jpg

# 批量（manifest JSON）
hidden-wm batch --manifest jobs.json
```

退出码：`0` 成功 / `2` 参数错 / `3` 解码失败 / `4` 未找到水印 / `5` 容量不足 / `6` IO 错。
详细协议见 `docs/cli-protocol.md`。

## Java 接入（JNI）

```java
import io.hiddenwm.HiddenWm;

HiddenWm.load(); // -Djava.library.path=<动态库目录>

// 嵌入（DCT + RS 纠错 + 默认密钥）
byte[] stego = HiddenWm.embedTextDefault(hostPngBytes, "UID:10086");

// 提取
String text = HiddenWm.extractTextDefault(stego);

// 零拷贝快路径
ByteBuffer in = ByteBuffer.allocateDirect(bytes.length);
in.put(bytes).flip();
ByteBuffer out = HiddenWm.embedTextDirect(in, "UID:10086",
        HiddenWm.ALGO_DCT, HiddenWm.DEFAULT_STRENGTH, HiddenWm.DEFAULT_KEY,
        HiddenWm.ECC_RS, 1, HiddenWm.FORMAT_JPEG, 95);
// ... 使用 out ...
HiddenWm.freeBuffer(out); // 必须调用，否则原生内存泄漏
```

包装类与异常类在 `bindings/java/`，接入细节见 `docs/jni-guide.md`。

## gRPC 服务

```bash
HM_BIND=0.0.0.0:50051 HM_CONCURRENCY=8 ./hidden-wm-server
```

proto 定义见 `crates/wm-server/proto/hiddenwm/v1/hiddenwm.proto`，
含 `EmbedText / EmbedImage / ExtractText / ExtractImage / BatchEmbedText(流) / BatchExtractText(流) / Health`。
Java 侧用 grpc-java 按标准流程生成 stub 即可。

## 安全与局限（务必阅读）

- **LSB 不抗任何有损处理**：转 JPEG、缩放、截屏都会破坏数据
- **DCT 不抗缩放/旋转**：会破坏 8x8 网格导致失步；轻度裁剪由重复冗余部分抵御
- 文本水印不是加密：默认密钥是公开的，生产环境请自定义 `key`
- 二维码水印：Java 侧用 ZXing 生成二维码图片后调 `embedImage` 即可

## 目录结构

```
crates/wm-core      核心算法（帧格式/纠错码/LSB/DCT/位图抖动）
crates/wm-cli       命令行工具（hidden-wm）
crates/wm-jni       JNI 动态库（hidden_wm_jni）
crates/wm-server    gRPC 服务（hidden-wm-server）
bindings/java       Java 包装类（HiddenWm.java / WmException.java）
docs/               算法、协议、接入指南、性能（usage.md 为完整使用说明）
scripts/            test.sh 一键测试 / cross-build.sh Docker 交叉编译 Linux 产物
```

## 多平台产物

CI（`.github/workflows/`）产出：Windows x64、Linux x64/musl、Linux ARM64、macOS ARM64。

不推仓库、本地直接出 Linux 产物（装有 Docker 即可，无需本地 Rust）：

```bash
./scripts/cross-build.sh            # 三个 Linux 目标全部构建 → dist/
./scripts/cross-build.sh musl       # 指定目标：x86_64（glibc）/ musl（静态）/ aarch64（ARM64）
./scripts/cross-build.sh --test     # 额外在容器内跑全量测试
```

每个 `dist/linux-*/` 目录含 `hidden-wm`、`hidden-wm-server`、`libhidden_wm_jni.so` 三件套。

一键测试脚本（Linux/CI）：`./scripts/test.sh [--release] [--bench]`，依次执行 fmt / clippy / 全量测试，可选构建 release 产物与基准冒烟。
