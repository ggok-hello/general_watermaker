# 算法说明

## 载荷帧格式（所有算法共用）

```
[0..4]    magic = "HWM1"
[4]       version = 1
[5]       payload_type（0=文本 1=位图）
[6]       ecc_mode（0=无 1=Hamming 2=RS）
[7]       flags（bit0=键控置换 bit1=LSB双位）
[8..12]   payload_len (u32 LE)
[12..16]  crc32 (u32 LE, 覆盖 payload)
[16..]    payload
[..]      ECC 校验字节（覆盖 header+payload）
```

- 位图 payload 前 4 字节为宽/高（u16 LE），后接按行 MSB-first 打包的位数据。
- payload 上限 16 MiB（防垃圾数据触发离谱分配）。

## 重复冗余与同步

帧比特流按**位级交织**复制 R 份：帧的第 i 个比特占据载体位置 `{i*R + r | r∈[0,R)}`。

- R = min(容量/帧长, 4)，至少 1
- 提取端对 R∈[1,4] 自适应尝试：先只投票帧头 128 bit 校验 magic，通过后再投全帧
- 每比特多数投票 → CRC 兜底；局部损坏被均匀分摊到每份拷贝
- 交织替代固定同步标记，同步由帧结构自含
- **已知边界**：帧头前 128 bit（即载体流开头 R×128 个位置）是定位整帧的唯一步骤，
  这一段的大范围损坏会导致失步（FrameNotFound）。真实场景（JPEG q75-95 + R≥2）
  下概率极低；连续位置级损坏间距 > R 时投票可完全修复。该问题可通过"多偏移
  相位副本"方案解决，列为 backlog。

## 纠错码

| 档位 | 开销 | 能力 | 适用 |
|---|---|---|---|
| None | 0 | 仅 CRC 检错 | LSB 无损通道、短载荷 |
| Hamming SEC-DED | +12.5% | 纠 1 位错/8字节，检 2 位错 | LSB + 轻微风险 |
| RS(255,223) | +14.3% | 纠 16 字节错/223 字节 | DCT + JPEG（默认） |

RS 使用纯 Rust crate `reed-solomon`（GF(256)，Berlekamp-Massey + Chien + Forney）。

## 键控置换

splitmix64 与 XOR 均为 u64 双射，对越界结果 cycle-walk 重掷得到 [0,n) 双射：

```
f(x) = splitmix64(x ^ key)
permute(i) = 反复应用 f 直到结果 < n
```

- key=0 退化为恒等映射
- 作用：打散 LSB 平面规律性（抗 chi-square/顺序扫描），并让局部损坏均匀分布
- 嵌入与提取使用同一映射，密钥不同则提取失败

## LSB 算法

- 载体：RGB 三通道字节低位（Alpha 不动），slot = 字节内第 depth 位组
- 深度 1：每字节 1 bit，PSNR≈51dB；深度 2：每字节 2 bit，容量翻倍、PSNR 降约 6dB
- 容量 = W×H×3×depth bit（4000×4000 d1 = 6 MB）
- **局限**：任何有损重压缩/重采样/截屏即失效，仅适合无损通道

## DCT 盲水印（鲁棒档）

- 分块 8×8，网格与 JPEG MCU 对齐（原点对齐，抗 JPEG 的同步前提）
- 亮度 Y（Rec.601）通道；ΔY 均摊回 R/G/B 三通道回写（等价改 Y，避免 YCbCr 往返损失）
- 变换：可分离矩阵形式 F = C·X·Cᵀ，C 为预计算 8×8 正交余弦矩阵
  （相比 Loeffler 快速算法每块多 ~700 次乘法，但实现可对拍验证、LLVM 自动向量化友好）
- 系数对：C(1,2) 与 C(2,1)（JPEG 量化表步长 18/24，中频，"JPEG 保留、视觉不敏感"窗口）

嵌入（差值符号调制，均值守恒）：

```
m = (C12 + C21) / 2
bit=1: C12 = m + α, C21 = m - α   →  C12 - C21 = +2α
bit=0: C12 = m - α, C21 = m + α   →  C12 - C21 = -2α
```

提取判决（盲）：`bit = (C12 - C21 > 0)`。

- 强度 α 默认 24（可调 12-64）：q≥75 稳定存活，q=70 靠 RS 兜底
- 抗 JPEG 组合拳：中频系数选择 + 判决裕度 ≥ 量化步长 + RS(255,223) + R 份重复投票
- **局限**：缩放破坏 8×8 网格（失步）不支持；裁剪由均匀交织的重复冗余部分抵御

## 图片隐写图片

水印图 → 灰度 → 缩放（Triangle）→ **Floyd–Steinberg 抖动二值化** → 帧化 → DCT/LSB 嵌入。

- DCT 域容量 = (W/8)(H/8) bit：4000×4000 ≈ 31KB → 1-bit 位图约 176×176
- 高保真灰度图走 LSB 路线（容量 6MB，可嵌 1000×1000 8-bit 灰度场景按位图×抖动近似）
- 容量不足自动收缩水印尺寸并重试；显式指定尺寸且不足时返回 TooSmall

## 二维码水印

core 不内置 QR 生成（避免引入依赖）。Java 侧示例：

```java
BitMatrix m = new QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 128, 128);
BufferedImage qr = MatrixToImageWriter.toBufferedImage(m);
byte[] qrPng = toPngBytes(qr);
byte[] stego = HiddenWm.embedImage(hostBytes, qrPng, HiddenWm.ALGO_DCT,
        24.0, key, HiddenWm.ECC_RS, 0 /*自动尺寸*/, HiddenWm.FORMAT_PNG, 95);
```
