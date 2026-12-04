package io.hiddenwm;

import java.nio.ByteBuffer;

/**
 * 隐藏水印 Java 包装类（JNI）。
 *
 * <p>使用方式：
 * <pre>
 *   HiddenWm.load();                                  // 或首次调用任意方法自动加载
 *   byte[] stego = HiddenWm.embedText(hostPng, "UID:10086",
 *           HiddenWm.ALGO_DCT, 24.0, HiddenWm.DEFAULT_KEY,
 *           HiddenWm.ECC_RS, 1, HiddenWm.FORMAT_JPEG, 95);
 *   String extracted = HiddenWm.extractText(stego, HiddenWm.ALGO_DCT,
 *           HiddenWm.DEFAULT_KEY, 1);
 * </pre>
 *
 * <p>动态库搜索：默认 {@code System.loadLibrary("hidden_wm_jni")}，
 * 需将 hidden_wm_jni.dll/.so/.dylib 所在目录加入 {@code java.library.path}
 * （启动参数 {@code -Djava.library.path=...}）。
 *
 * <p>算法常量：{@link #ALGO_LSB}（最快，仅无损传输）/{@link #ALGO_DCT}（抗 JPEG）。
 * ECC 常量：{@link #ECC_NONE}/{@link #ECC_HAMMING}/{@link #ECC_RS}。
 * 格式常量：{@link #FORMAT_PNG}/{@link #FORMAT_JPEG}。
 */
public final class HiddenWm {

    // ---------- 算法常量 ----------
    /** LSB 像素域：最快、容量最大，仅适合无损通道（PNG/无损 WebP） */
    public static final int ALGO_LSB = 0;
    /** DCT 频域：抗 JPEG 压缩（鲁棒档，默认） */
    public static final int ALGO_DCT = 1;

    public static final int ECC_NONE = 0;
    public static final int ECC_HAMMING = 1;
    public static final int ECC_RS = 2;

    public static final int FORMAT_PNG = 0;
    public static final int FORMAT_JPEG = 1;

    /** 默认密钥（与 CLI/gRPC 默认值一致；0 表示禁用键控置换） */
    public static final long DEFAULT_KEY = 0x5A17000000000001L;
    /** DCT 强度 α 默认值（判决裕度 2α；推荐范围 12-64） */
    public static final double DEFAULT_STRENGTH = 24.0;

    private static volatile boolean loaded = false;

    private HiddenWm() {
    }

    /** 显式加载动态库（可重复调用，幂等） */
    public static synchronized void load() {
        if (!loaded) {
            System.loadLibrary("hidden_wm_jni");
            loaded = true;
        }
    }

    // ---------- 文本水印 ----------

    /** 嵌入文本水印，返回含水印图像字节 */
    public static native byte[] embedText(byte[] image, String text, int algo,
                                          double strength, long key, int ecc,
                                          int lsbDepth, int format, int quality)
            throws WmException;

    /** 提取文本水印；未找到或校验失败抛 WmException（code=4） */
    public static native String extractText(byte[] image, int algo, long key, int lsbDepth)
            throws WmException;

    // ---------- 图片水印（图片隐写图片） ----------

    /**
     * 嵌入图片水印。水印图自动灰度化、缩放为 wmWidth×wmWidth 方形
     * （wmWidth=0 时按宿主容量自动计算）并抖动二值化。
     */
    public static native byte[] embedImage(byte[] image, byte[] watermark, int algo,
                                           double strength, long key, int ecc,
                                           int wmWidth, int format, int quality)
            throws WmException;

    /** 提取图片水印，返回 PNG 字节 */
    public static native byte[] extractImage(byte[] image, int algo, long key, int lsbDepth)
            throws WmException;

    // ---------- 零拷贝快路径 ----------

    /**
     * 直接 ByteBuffer 快路径：输入不拷贝、输出为 Rust 原生缓冲。
     * image 必须是 allocateDirect 创建的 direct ByteBuffer，position=0，limit=数据长度。
     * 返回的 ByteBuffer 用完后【必须】调用 {@link #freeBuffer}（否则原生内存泄漏）。
     */
    public static native ByteBuffer embedTextDirect(ByteBuffer image, String text, int algo,
                                                    double strength, long key, int ecc,
                                                    int lsbDepth, int format, int quality)
            throws WmException;

    /** 释放 embedTextDirect 返回的原生缓冲（必须传入原 ByteBuffer 对象） */
    public static native void freeBuffer(ByteBuffer buffer);

    // ---------- 元信息 ----------

    /** 原生库版本号 */
    public static native String nativeVersion();

    // ---------- 便捷封装 ----------

    /** 最常用场景：DCT + RS + 默认密钥，输出 JPEG q95 */
    public static byte[] embedTextDefault(byte[] image, String text) throws WmException {
        return embedText(image, text, ALGO_DCT, DEFAULT_STRENGTH, DEFAULT_KEY,
                ECC_RS, 1, FORMAT_JPEG, 95);
    }

    /** 与 embedTextDefault 配对的提取 */
    public static String extractTextDefault(byte[] image) throws WmException {
        return extractText(image, ALGO_DCT, DEFAULT_KEY, 1);
    }
}
