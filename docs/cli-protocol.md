# CLI 协议（hidden-wm）

## 模式

### 1. 文件模式

结果 JSON 走 stdout；错误 JSON（含 code）同样走 stdout（clap 参数错误走 stderr）。

```
hidden-wm info --in img.png
hidden-wm embed text --in host.png --text "..." [--algo dct|lsb] [--strength 24]
    [--key 0x...] [--ecc rs|hamming|none] [--lsb-depth 1|2]
    --out out.png [--format png|jpeg] [--quality 95]
hidden-wm embed image --in host.png --wm wm.png --out out.png [--wm-width 128] [同上参数]
hidden-wm extract text --in stego.png [--algo dct] [--key 0x...] [--lsb-depth 1]
hidden-wm extract image --in stego.png --out wm.png [同上参数]
hidden-wm batch --manifest jobs.json
```

### 2. 管道模式（Java ProcessBuilder 推荐）

二进制载荷走裸流，元数据走 stderr 单行 JSON —— 无需临时文件：

```
hidden-wm pipe embed-text --text "..." [--format jpeg --quality 95] [其他参数]
    stdin  : 原始图像字节（PNG/JPEG/WebP 自检测）
    stdout : 含水印图像字节
    stderr : {"event":"done","width":...,"height":...,"elapsed_ms":...}

hidden-wm pipe extract-text [--algo dct] [--key 0x...]
    stdin  : 图像字节
    stdout : 单行 JSON {"ok":true,"text":"...","confidence":...}
```

Java 示例：

```java
Process p = new ProcessBuilder("hidden-wm", "pipe", "embed-text",
        "--text", "UID:10086", "--format", "jpeg").start();
p.getOutputStream().write(hostPngBytes);
p.getOutputStream().close();
byte[] stego = p.getInputStream().readAllBytes();
String meta = new String(p.getErrorStream().readAllBytes()); // 单行 JSON
int code = p.waitFor(); // 0 = 成功
```

### 3. 批量模式

manifest JSON（数组），任务级 rayon 并行：

```json
[
  {"in": "a.png", "text": "UID:1", "out": "a-wm.png", "algo": "dct", "format": "jpeg"},
  {"in": "b.png", "text": "UID:2", "out": "b-wm.png", "ecc": "rs", "key": "0x123"}
]
```

输出：`{"ok":..., "total":N, "failed":M, "results":[{index, ok, elapsed_ms}...]}`

## JSON 输出契约（文件模式）

```json
{
  "ok": true,
  "action": "extract-text",
  "text": "溯源 UID:10086",
  "confidence": 0.98,
  "corrected_errors": 0,
  "repeats": 4,
  "elapsed_ms": 180.5,
  "image": {"width": 4000, "height": 4000, "format": "jpeg"},
  "embed": {"capacity_bits": 250000, "used_bits": 8192, "repeats": 4}
}
```

失败：`{"ok": false, "error": "...", "code": 4, ...}`

## 退出码

| code | 含义 |
|---|---|
| 0 | 成功 |
| 2 | 参数错误（含空文本、非法 key 格式） |
| 3 | 图像解码失败 |
| 4 | 未找到水印 / CRC 校验失败 / 纠错失败 |
| 5 | 容量不足（TooSmall） |
| 6 | IO/编码错误 |
| 其他 | clap 参数解析错误默认 2 |

## info 输出

```json
{"ok":true,"action":"info","width":800,"height":600,"format":"png",
 "capacity_lsb_d1_bits":1440000,"capacity_lsb_d2_bits":2880000,"capacity_dct_bits":7500}
```
