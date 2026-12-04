# 隐藏水印（hidden-wm）使用说明

> 版本 0.1.0 · 适用产物：CLI `hidden-wm` / 动态库 `hidden_wm_jni` / 服务 `hidden-wm-server`

---

## 1. 功能概览

把不可见的"水印"（溯源 ID、版权文本、二维码、Logo 图片等）嵌入图片，需要时提取还原。

| 能力 | 说明 |
|---|---|
| 文本水印 | UTF-8（支持中文），盲提取（无需原图） |
| 图片水印 | 图片隐写图片，提取还原位图 |
| DCT 算法 | **默认推荐**。抗 JPEG 压缩（q≥75 稳定存活），适合上传/转发场景 |
| LSB 算法 | 速度最快、容量最大，但**任何有损处理都会破坏水印** |
| 纠错 | RS(255,223) 默认，可纠 16 字节/块错误；Hamming 轻量档；无纠错档 |
| 密钥置换 | 不同 key 的水印互不可见、互不干扰，提取需同 key |

**算法选型一句话**：图片会被压缩/转格式 → 用 DCT；图片原样无损传输（PNG）→ 用 LSB 追求速度和容量。

---

## 2. 构建与产物

环境要求：Rust stable（Windows 需 MSVC Build Tools）。

```bash
cargo build --release          # 构建全部
cargo test --workspace         # 运行全部测试
```

产物位置 `target/release/`：

| 文件 | 平台 |
|---|---|
| `hidden-wm(.exe)` | CLI 工具 |
| `hidden_wm_jni.dll` / `libhidden_wm_jni.so` / `libhidden_wm_jni.dylib` | JNI 动态库 |
| `hidden-wm-server(.exe)` | gRPC 服务 |

CI（`.github/workflows/ci.yml`）自动产出 Windows x64 / Linux x64 / Linux ARM64 / macOS ARM64 四平台产物。

**不推仓库本地出 Linux 产物**（需装有 Docker，无需本地 Rust）：

```bash
./scripts/cross-build.sh                # 三个 Linux 目标全部构建 → dist/
./scripts/cross-build.sh musl           # 指定目标：x86_64（glibc）/ musl（静态）/ aarch64
./scripts/cross-build.sh --test         # 额外在容器内跑全量测试
```

---

## 3. CLI 快速上手

```bash
# ① 嵌入文本水印（默认 DCT + RS 纠错 + 默认密钥）
hidden-wm embed text --in host.png --text "溯源 UID:10086" --out stego.png

# ② 提取
hidden-wm extract text --in stego.png
# → {"ok":true,"action":"extract-text","text":"溯源 UID:10086","confidence":0.98,...}

# ③ 验证抗压缩：把结果转成 JPEG 再提取
magick stego.png -quality 85 stego.jpg
hidden-wm extract text --in stego.jpg     # 依然还原成功
```

图片水印（图片隐写图片）：

```bash
hidden-wm embed image --in host.png --wm logo.png --out stego.png   # 水印尺寸自动适配容量
hidden-wm extract image --in stego.png --out recovered.png          # 还原为 PNG
```

容量预查（不写入）：

```bash
hidden-wm info --in host.png
# → {"width":4000,"height":4000,"capacity_dct_bits":250000,"capacity_lsb_d1_bits":48000000,...}
```

---

## 4. CLI 命令参考

### 4.1 embed text — 嵌入文本

| 参数 | 默认 | 说明 |
|---|---|---|
| `--in` | 必填 | 宿主图路径（PNG/JPEG/WebP 自动识别） |
| `--text` | 必填 | 水印文本，UTF-8，不可为空 |
| `--out` | 必填 | 输出路径 |
| `--algo` | `dct` | `dct` / `lsb` |
| `--strength` | `24.0` | DCT 强度 α，范围 12–64。越大越抗压缩、视觉损伤越大 |
| `--key` | `0x5A17...` | 密钥，`0x` 十六进制或十进制；`0` = 禁用置换 |
| `--ecc` | `rs` | `rs` / `hamming` / `none` |
| `--lsb-depth` | `1` | 仅 LSB：1 或 2（2 容量翻倍，画质降约 6dB） |
| `--format` | `png` | 输出格式 `png` / `jpeg` |
| `--quality` | `95` | JPEG 质量 1–100 |

### 4.2 embed image — 嵌入图片水印

同上参数，另有：

| 参数 | 默认 | 说明 |
|---|---|---|
| `--wm` | 必填 | 水印图片路径（自动灰度化 + 抖动二值化） |
| `--wm-width` | 自动 | 水印方形边长；0/缺省 = 按宿主容量自动计算，过大自动收缩 |

### 4.3 extract text / extract image — 提取

| 参数 | 默认 | 说明 |
|---|---|---|
| `--in` | 必填 | 含水印图像 |
| `--algo` | `dct` | 必须与嵌入时一致 |
| `--key` | 默认密钥 | 必须与嵌入时一致 |
| `--lsb-depth` | `1` | 仅 LSB，必须与嵌入时一致 |
| `--out` | extract image 必填 | 提取出的位图 PNG 保存路径 |

提取失败返回退出码 4（未找到水印/校验失败）。

### 4.4 pipe — 管道模式（子进程集成推荐）

```
stdin  原始图像字节 → stdout  结果字节，元数据(单行 JSON)走 stderr
```

```bash
hidden-wm pipe embed-text --text "UID:10086" --format jpeg < host.png > stego.jpg
hidden-wm pipe extract-text < stego.jpg     # stdout 为单行 JSON（文本小，无污染问题）
```

### 4.5 batch — 批量嵌入

manifest.json：

```json
[
  {"in": "a.png", "text": "UID:1", "out": "a-wm.png", "format": "jpeg"},
  {"in": "b.png", "text": "UID:2", "out": "b-wm.png", "algo": "lsb", "ecc": "none"}
]
```

```bash
hidden-wm batch --manifest manifest.json
```

字段均可省略（默认与 embed text 一致）；任务级并行，逐任务返回成败。

### 4.6 退出码

| 码 | 含义 | 典型处理 |
|---|---|---|
| 0 | 成功 | — |
| 2 | 参数错误 | 检查命令行参数 |
| 3 | 图像解码失败 | 检查输入文件完整性/格式 |
| 4 | 未找到水印 | 图片可能被压缩破坏、key 不对、或本来就没嵌 |
| 5 | 容量不足 | 换大图 / 缩短文本 / 缩小水印 |
| 6 | IO/编码错误 | 检查磁盘与输出路径 |

---

## 5. Java 接入方式一：JNI 动态库（进程内，性能最高）

### 5.1 接入步骤

1. 把 `bindings/java/src/main/java/io/hiddenwm/` 下两个类拷入工程（或打成 jar）
2. 动态库放到某目录，启动参数指定：`-Djava.library.path=/opt/hiddenwm/lib`
3. 代码中 `HiddenWm.load()`（幂等）

### 5.2 常规用法

```java
import io.hiddenwm.HiddenWm;
import io.hiddenwm.WmException;

// 嵌入（DCT + RS + 默认密钥 + JPEG q95）
byte[] stego = HiddenWm.embedTextDefault(hostPngBytes, "UID:10086");

// 提取
String text = HiddenWm.extractTextDefault(stego);   // "UID:10086"

// 自定义参数版本
byte[] stego2 = HiddenWm.embedText(hostPngBytes, "工单A10086",
        HiddenWm.ALGO_DCT,        // 算法
        24.0,                     // 强度 α
        HiddenWm.DEFAULT_KEY,     // 密钥（生产环境请自定义）
        HiddenWm.ECC_RS,          // 纠错档
        1,                        // lsbDepth（仅 LSB 有效）
        HiddenWm.FORMAT_JPEG, 95);// 输出格式与质量
```

图片水印与二维码：

```java
// 图片水印（wmWidth=0 自动适配）
byte[] stego3 = HiddenWm.embedImage(hostBytes, logoPngBytes,
        HiddenWm.ALGO_DCT, 24.0, HiddenWm.DEFAULT_KEY,
        HiddenWm.ECC_RS, 0, HiddenWm.FORMAT_PNG, 95);

// 二维码水印：Java 侧用 ZXing 生成二维码 PNG 后按图片水印嵌入（见 docs/algorithms.md）
byte[] wmPng = qrPngBytes; // ZXing BitMatrix → PNG
byte[] stego4 = HiddenWm.embedImage(hostBytes, wmPng,
        HiddenWm.ALGO_DCT, 24.0, HiddenWm.DEFAULT_KEY,
        HiddenWm.ECC_RS, 0, HiddenWm.FORMAT_PNG, 95);
```

### 5.3 错误处理

异常消息格式 `[code] 描述`，`e.getCode()` 取码（同 CLI 退出码 2/3/4/5/6）：

```java
try {
    String s = HiddenWm.extractTextDefault(stego);
} catch (WmException e) {
    if (e.getCode() == 4) {
        log.warn("水印缺失或已损坏");          // 常见于被压缩过度的图片
    } else if (e.getCode() == 5) {
        throw new IllegalArgumentException("图片太小放不下水印");
    } else {
        throw e;
    }
}
```

### 5.4 零拷贝快路径（大图 / 高频调用）

```java
ByteBuffer in = ByteBuffer.allocateDirect(bytes.length);
in.put(bytes).flip();

ByteBuffer out = HiddenWm.embedTextDirect(in, "UID:10086",
        HiddenWm.ALGO_DCT, HiddenWm.DEFAULT_STRENGTH, HiddenWm.DEFAULT_KEY,
        HiddenWm.ECC_RS, 1, HiddenWm.FORMAT_JPEG, 95);

byte[] result = new byte[out.remaining()];
out.get(result);
HiddenWm.freeBuffer(out);   // ⚠️ 必须调用，否则原生内存泄漏
```

注意：`freeBuffer` 必须传入**原** ByteBuffer 对象（不能 duplicate/slice 后释放）。

### 5.5 线程安全

core 全部为纯函数、无全局状态，**任意线程可并发调用**，无需加锁。

---

## 6. Java 接入方式二：CLI 子进程（隔离性好）

管道模式无临时文件开销，推荐：

```java
public static byte[] embedWatermark(byte[] hostPng, String text) throws Exception {
    Process p = new ProcessBuilder("hidden-wm", "pipe", "embed-text",
            "--text", text, "--format", "jpeg", "--quality", "95")
            .start();
    try (p; var out = p.getOutputStream()) {
        out.write(hostPng);
    }
    byte[] stego = p.getInputStream().readAllBytes();
    String meta  = new String(p.getErrorStream().readAllBytes()); // 单行 JSON 元数据
    int code = p.waitFor();
    if (code != 0) throw new IllegalStateException("embed failed, exit=" + code + " " + meta);
    return stego;
}

public static String extractWatermark(byte[] stegoBytes) throws Exception {
    Process p = new ProcessBuilder("hidden-wm", "pipe", "extract-text").start();
    try (p; var out = p.getOutputStream()) {
        out.write(stegoBytes);
    }
    String json = new String(p.getInputStream().readAllBytes()); // {"ok":true,"text":...}
    int code = p.waitFor();
    if (code == 4) return null;   // 无水印
    if (code != 0) throw new IllegalStateException("extract failed, exit=" + code);
    // 用任意 JSON 库取 "text" 字段
    return parseTextField(json);
}
```

---

## 7. Java 接入方式三：gRPC 服务（高并发批量）

### 7.1 启动服务

```bash
HM_BIND=0.0.0.0:50051 HM_CONCURRENCY=8 ./hidden-wm-server
```

| 环境变量 | 默认 | 说明 |
|---|---|---|
| `HM_BIND` | `0.0.0.0:50051` | 监听地址 |
| `HM_MAX_IMAGE_BYTES` | `64MiB` | 单请求图像上限 |
| `HM_CONCURRENCY` | 物理核数 | 同时处理的 CPU 任务数 |

### 7.2 生成 Java stub

```bash
# 用 grpc-java + protoc 编译 crates/wm-server/proto/hiddenwm/v1/hiddenwm.proto
# Maven: io.grpc:grpc-netty-shaded / grpc-protobuf / grpc-stub
```

### 7.3 调用示例

```java
ManagedChannel ch = ManagedChannelBuilder.forAddress("127.0.0.1", 50051)
        .usePlaintext().maxInboundMessageSize(64 * 1024 * 1024).build();
HiddenWmGrpc.HiddenWmBlockingStub stub = HiddenWmGrpc.newBlockingStub(ch);

// 单张嵌入
EmbedReply reply = stub.embedText(EmbedTextRequest.newBuilder()
        .setImage(ByteString.copyFrom(hostPng))
        .setText("UID:10086")
        .setParams(CommonParams.newBuilder()
                .setAlgo(Algo.ALGO_DCT)
                .setEcc(EccMode.ECC_RS)
                .setOutputFormat(OutputFormat.FORMAT_JPEG)
                .setQuality(95))
        .build());

// 单张提取
ExtractTextReply r = stub.extractText(ExtractTextRequest.newBuilder()
        .setImage(reply.getImage())
        .setAlgo(Algo.ALGO_DCT)
        .setKey(0x5A17000000000001L)
        .build());
System.out.println(r.getText());

// 批量（流式）：客户端流水发送，服务端按完成顺序回传
Iterator<EmbedReply> it = stub.batchEmbedText(requestStream);
```

错误映射：参数/解码错 → `INVALID_ARGUMENT`；未找到水印 → `NOT_FOUND`；容量不足 → `FAILED_PRECONDITION`。

---

## 8. 参数推荐组合

| 场景 | 推荐配置 |
|---|---|
| 用户上传图片溯源（会被压缩） | `algo=dct, strength=24, ecc=rs, format=jpeg(q85+)` |
| 图片会经历多轮转发/二压 | `strength=32~40`（视觉损伤略增） |
| 无损通道、追求速度 | `algo=lsb, ecc=hamming, format=png` |
| 嵌二维码/Logo | `embed image`，DCT + RS |
| 超大图（>16MP）高频处理 | JNI 零拷贝路径 或 gRPC 服务 |

---

## 9. 容量与限制

| 算法 | 容量公式 | 4000×4000 | 800×600 |
|---|---|---|---|
| LSB d1 | W×H×3 bit | 6 MB | 180 KB |
| LSB d2 | W×H×6 bit | 12 MB | 360 KB |
| DCT | (W/8)×(H/8) bit | ≈31 KB | ≈7.5 KB |

文本实际可用容量需扣除帧头（16 字节）与 ECC 开销（RS +14.3%）。

**务必知晓的局限**：

- LSB：转 JPEG、缩放、截屏、微信/社交平台转存 → **水印必丢**
- DCT：缩放/旋转破坏 8×8 网格 → 提取失败；轻度裁剪靠重复冗余部分抵御
- 水印不是加密：默认密钥是公开的，**生产环境务必自定义 key** 并妥善保管

---

## 10. FAQ

**Q：提取返回 code=4（未找到水印）？**
按序排查：① 图片是否被有损处理（LSB 必丢）；② `--algo`/`--key`/`--lsb-depth` 是否与嵌入一致；③ 图片是否被缩放（DCT 失步）；④ 原图是否太小、水印本就嵌不上。

**Q：支持中文吗？**
支持，payload 为 UTF-8。注意 DCT 提取失败时可能输出乱码并报 InvalidPayload——先看错误码。

**Q：同一张图能嵌多个不同密钥的水印吗？**
可以。不同 key 的水印互不感知，但都会轻微改变画质；DCT 算法叠加层数建议 ≤2 层，强度相应降低。

**Q：一次能嵌多长的文本？**
DCT：800×600 约 5KB / 4000×4000 约 25KB（RS 档）。LSB：几乎无限制。嵌入前可先用 `info` 预查容量。

**Q：性能不达标？**
① 输出用 JPEG（PNG 编码是大头）；② 确认 release 构建；③ 大图走 JNI 零拷贝或 gRPC 常驻服务，避免 CLI 冷启动；④ 检查 `HM_CONCURRENCY` 与机器核数匹配。

**Q：动态库加载失败 `UnsatisfiedLinkError`？**
确认 `java.library.path` 指向目录且包含对应平台库文件；库名不含前缀后缀（`loadLibrary("hidden_wm_jni")`）。

---

## 11. 文档索引

| 文档 | 内容 |
|---|---|
| `docs/algorithms.md` | 算法原理：帧格式、纠错码、DCT/Lsb 数学细节 |
| `docs/cli-protocol.md` | CLI 协议完整定义（JSON 契约、退出码） |
| `docs/jni-guide.md` | JNI 接入细节与产物说明 |
| `docs/performance.md` | 性能目标、基准方法、优化路线 |
