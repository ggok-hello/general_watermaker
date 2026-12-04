# Java 接入指南（JNI）

## 产物

`cargo build --release -p wm-jni` 产出：

| 平台 | 文件 |
|---|---|
| Windows x64 | `target/release/hidden_wm_jni.dll` |
| Linux x64/ARM64 | `target/release/libhidden_wm_jni.so` |
| macOS ARM64 | `target/release/libhidden_wm_jni.dylib` |

## Java 侧配置

1. 拷贝 `bindings/java/src/main/java/io/hiddenwm/*.java` 到工程（或打 jar）
2. 动态库目录加入 `java.library.path`：

```bash
java -Djava.library.path=/opt/hiddenwm/lib -jar app.jar
```

3. 首次调用前加载（幂等）：`HiddenWm.load();`

## 基本用法

```java
import io.hiddenwm.HiddenWm;
import io.hiddenwm.WmException;

byte[] hostPng = readBytes("host.png");

// 嵌入：DCT + RS 纠错 + 默认密钥 + JPEG q95
byte[] stego = HiddenWm.embedTextDefault(hostPng, "泄露溯源 UID:10086");

// 提取
String text = HiddenWm.extractTextDefault(stego);   // "泄露溯源 UID:10086"
```

完整签名（可自定义参数）：

```java
embedText(byte[] image, String text, int algo, double strength, long key,
          int ecc, int lsbDepth, int format, int quality) throws WmException;
extractText(byte[] image, int algo, long key, int lsbDepth) throws WmException;
embedImage(byte[] image, byte[] watermark, int algo, double strength, long key,
           int ecc, int wmWidth, int format, int quality) throws WmException;
extractImage(byte[] image, int algo, long key, int lsbDepth) throws WmException;
```

## 错误处理

`WmException.getMessage()` 格式为 `[code] 描述`，code 与 CLI 退出码一致：

| code | 场景 | 建议处理 |
|---|---|---|
| 2 | 参数错 / 空 buffer | 检查入参 |
| 3 | 图像解码失败 | 检查字节完整性 |
| 4 | 未找到水印 / 校验失败 | 提取失败（可能被压缩破坏或密钥不对） |
| 5 | 容量不足（TooSmall） | 换更大宿主图或缩小水印 |
| 6 | IO/编码错误 | 上报内部错误 |

```java
try {
    String s = HiddenWm.extractTextDefault(stego);
} catch (WmException e) {
    switch (e.getCode()) {
        case 4 -> log.warn("水印缺失/已损坏");
        case 5 -> throw new IllegalArgumentException("图片太小放不下水印");
        default -> throw e;
    }
}
```

## 零拷贝快路径（大图推荐）

```java
// direct ByteBuffer：native 侧零拷贝读取
ByteBuffer in = ByteBuffer.allocateDirect(hostPng.length);
in.put(hostPng).flip();

ByteBuffer out = HiddenWm.embedTextDirect(in, "UID:10086",
        HiddenWm.ALGO_DCT, HiddenWm.DEFAULT_STRENGTH, HiddenWm.DEFAULT_KEY,
        HiddenWm.ECC_RS, 1, HiddenWm.FORMAT_JPEG, 95);

byte[] result = new byte[out.remaining()];
out.get(result);
HiddenWm.freeBuffer(out);   // 必须调用！Rust 侧分配的缓冲，泄漏即 OOM
```

注意：
- `embedTextDirect` 返回的 ByteBuffer 是独立对象，**不得 duplicate()/slice() 后传给 freeBuffer**
- byte[] 版本（`embedText`）内部仅多一次数组拷贝（10MB ≈ 1-2ms），简单场景优先用它

## 线程安全

- core 全部为纯函数，无全局锁；可在任意线程并发调用
- rayon 线程池全局复用，JNI 调用开销极低（进程内，无序列化）

## 二维码水印

```java
// Maven: com.google.zxing:core
BitMatrix m = new QRCodeWriter().encode(content, BarcodeFormat.QR_CODE, 128, 128);
BufferedImage img = MatrixToImageWriter.toBufferedImage(m);
ByteArrayOutputStream buf = new ByteArrayOutputStream();
ImageIO.write(img, "png", buf);
byte[] stego = HiddenWm.embedImage(hostPng, buf.toByteArray(),
        HiddenWm.ALGO_DCT, 24.0, HiddenWm.DEFAULT_KEY,
        HiddenWm.ECC_RS, 0 /*wmWidth=0 自动*/, HiddenWm.FORMAT_PNG, 95);
```

## 冒烟测试

```bash
javac -d /tmp/wm-classes bindings/java/src/main/java/io/hiddenwm/*.java
java -Djava.library.path=target/release -cp /tmp/wm-classes -e \
  "io.hiddenwm.HiddenWm"  # 建议编写简单 main：生成 PNG → embedText → extractText → 断言一致
```
