# 性能说明与基准

> 本文档基准数据需在构建环境执行 `cargo bench -p wm-core` 后回填。
> 目标值来自架构设计，CI 上限为宽松校验线。

## 目标性能（4000×4000, release, 现代多核桌面 CPU）

| 场景 | 本机目标 | CI 上限 |
|---|---|---|
| LSB embed / extract 核心 | < 40 ms | 300 ms |
| DCT embed 核心 | < 200 ms | 1500 ms |
| DCT extract 核心 | < 150 ms | 1200 ms |
| pipe 全链路（JPEG in/out） | < 350 ms | 3000 ms |

## 真正的瓶颈：编解码

图像**核心处理**只占全链路的一部分；PNG/JPEG 编解码往往才是大头：

- 4000×4000 PNG 解码约 150-400ms
- PNG 快速档编码约 200ms（wm-core 已启用 `CompressionType::Fast` + fdeflate）
- JPEG/WebP 编解码合计通常 < 150ms —— **集成场景推荐 JPEG 输出**

## 实现要点

1. **rayon 数据并行**：LSB 按字节带、DCT 按 8 行块带切分；块间无依赖
2. **热路径零分配**：DCT 每块使用栈上 64 元素 f32 数组；亮度平面扁平 Vec，`as_raw()` 直切片
3. **ΔY 三通道均摊回写**：避免完整 YCbCr 往返的舍入与开销
4. **协议级零拷贝**：JNI direct ByteBuffer 输入不拷贝；CLI 管道模式裸流无临时文件
5. **并行策略**：
   - CLI batch：任务级并行（rayon）
   - gRPC server：请求级并发（tokio 信号量）× 任务内数据并行（rayon 池 = 并发上限）
   - tokio worker = 默认核数，rayon 池启动时显式设为 `HM_CONCURRENCY`，避免超订

## 已知优化空间（backlog）

- 手写 AVX2/NEON 8 点 DCT（运行时 feature 检测分发）——若基准显示 DCT 超 300ms 再做
- `zune-image` 直通解码（跳过 image crate 的中间分配）
- LSB matching（±1 随机方向修改）抗 chi-square 的进阶形态
- 全图 DFT 可视化水印形态（参考 Java 项目遗留形态，按需引入 rustfft）

## 基准方法

```bash
cargo bench -p wm-core
# 输出在 target/criterion/；尺寸 {800x600, 2000x2000, 4000x4000} × {lsb, dct} × {embed, extract}
```

测试图像全部程序生成（确定性 PRNG），仓库不含二进制 fixture。

## 回填表（CI 执行后填写）

| 场景 | 实测均值 | 实测 P95 |
|---|---|---|
| 800x600 dct_embed | TODO | TODO |
| 800x600 dct_extract | TODO | TODO |
| 800x600 lsb_embed | TODO | TODO |
| 800x600 lsb_extract | TODO | TODO |
| 4000x4000 dct_embed | TODO | TODO |
| 4000x4000 dct_extract | TODO | TODO |
| 4000x4000 lsb_embed | TODO | TODO |
| 4000x4000 lsb_extract | TODO | TODO |
