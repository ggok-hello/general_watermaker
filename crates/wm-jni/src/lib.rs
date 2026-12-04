//! JNI 导出层：薄壳，所有业务逻辑在 wm-core。
//!
//! 设计要点：
//! - 全部入口 `catch_unwind` 包裹，panic 转为 Java 异常，杜绝跨 FFI UB
//! - 错误统一抛 `io.hiddenwm.WmException`，消息前缀 "[code]" 携带错误码
//!   （code 语义与 CLI 退出码一致：2 参数错 / 3 解码失败 / 4 未找到 / 5 容量不足 / 6 IO）
//! - 快路径 `*Direct`：direct ByteBuffer 输入零拷贝；输出用 Rust 分配的
//!   Vec 经 `NewDirectByteBuffer` 包装返回，Java 侧用完必须调 `freeBuffer`
//! - 线程安全：core 全部纯函数无共享状态，无需全局锁
//!
//! 对应 Java 包装类见 bindings/java/src/main/java/io/hiddenwm/HiddenWm.java

use jni::objects::{JByteBuffer, JClass, JString};
use jni::sys::{jbyteArray, jdouble, jint, jlong};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};
use wm_core::types::{Algo, EccMode, EmbedParams, ExtractParams, OutputFormat};
use wm_core::WmError;

const VERSION: &str = env!("CARGO_PKG_VERSION");

// ---------- 枚举映射 ----------

fn algo_from_id(id: jint) -> Result<Algo, WmError> {
    match id {
        0 => Ok(Algo::Lsb),
        1 => Ok(Algo::Dct),
        _ => Err(WmError::BadParams(format!("unknown algo id {id}"))),
    }
}

fn ecc_from_id(id: jint) -> Result<EccMode, WmError> {
    match id {
        0 => Ok(EccMode::None),
        1 => Ok(EccMode::Hamming),
        2 => Ok(EccMode::Rs),
        _ => Err(WmError::BadParams(format!("unknown ecc id {id}"))),
    }
}

fn format_from_id(id: jint) -> Result<OutputFormat, WmError> {
    match id {
        0 => Ok(OutputFormat::Png),
        1 => Ok(OutputFormat::Jpeg),
        _ => Err(WmError::BadParams(format!("unknown format id {id}"))),
    }
}

// ---------- 异常与辅助 ----------

/// 抛出 WmException（消息携带错误码前缀）
fn throw(env: &mut JNIEnv, e: &WmError) {
    let msg = format!("[{}] {}", e.code(), e);
    let _ = env.throw_new("io/hiddenwm/WmException", msg.as_str());
}

fn throw_msg(env: &mut JNIEnv, msg: String) {
    let _ = env.throw_new("io/hiddenwm/WmException", msg.as_str());
}

fn build_embed_params(algo: jint, strength: jdouble, key: jlong, ecc: jint, lsb_depth: jint) -> Result<EmbedParams, WmError> {
    Ok(EmbedParams {
        algo: algo_from_id(algo)?,
        strength: strength as f32,
        key: key as u64,
        ecc: ecc_from_id(ecc)?,
        lsb_depth: lsb_depth as u8,
    })
}

fn build_extract_params(algo: jint, key: jlong, lsb_depth: jint) -> Result<ExtractParams, WmError> {
    Ok(ExtractParams {
        algo: algo_from_id(algo)?,
        key: key as u64,
        lsb_depth: lsb_depth as u8,
    })
}

/// 解码宿主图并执行文本嵌入，返回（编码后图像字节, 宽, 高）
fn do_embed_text(
    image_bytes: &[u8],
    text: &str,
    params: &EmbedParams,
    format: OutputFormat,
    quality: jint,
) -> Result<(Vec<u8>, u32, u32), WmError> {
    let mut img = wm_core::imageio::decode_rgb(image_bytes)?;
    wm_core::embed_text(&mut img, text, params)?;
    let (w, h) = (img.width(), img.height());
    let out = wm_core::imageio::encode_rgb(&img, format, quality.clamp(1, 100) as u8)?;
    Ok((out, w, h))
}

/// 图片水印准备：灰度 → 缩放 → 抖动（容量自动适配）
fn prepare_watermark(wm_bytes: &[u8], host: &wm_core::RgbImage, params: &EmbedParams, wm_width: jint) -> Result<(u16, Vec<bool>), WmError> {
    let gray = wm_core::imageio::decode_gray(wm_bytes)?;
    let cap = wm_core::capacity(host, params.algo, params.lsb_depth);
    let opt = if wm_width > 0 { Some(wm_width as u16) } else { None };
    wm_core::bitmap::prepare_square(&gray, cap, params.ecc, opt)
}

// ---------- 简单路径 API（byte[] 进出，内部拷贝一次） ----------

/// Java: static native byte[] embedText(byte[] image, String text, int algo,
///     double strength, long key, int ecc, int lsbDepth, int format, int quality)
#[no_mangle]
pub extern "system" fn Java_io_hiddenwm_HiddenWm_embedText(
    mut env: JNIEnv,
    _class: JClass,
    image: jbyteArray,
    text: JString,
    algo: jint,
    strength: jdouble,
    key: jlong,
    ecc: jint,
    lsb_depth: jint,
    format: jint,
    quality: jint,
) -> jbyteArray {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<jbyteArray, WmError> {
        let img_bytes: Vec<u8> = unsafe { env.convert_byte_array(image) }
            .map_err(|e| WmError::BadParams(format!("read image bytes: {e}")))?;
        let text: String = unsafe { env.get_string(&text) }
            .map_err(|e| WmError::BadParams(format!("read text: {e}")))?
            .into();
        let params = build_embed_params(algo, strength, key, ecc, lsb_depth)?;
        let format = format_from_id(format)?;
        let (out, _, _) = do_embed_text(&img_bytes, &text, &params, format, quality)?;
        unsafe { env.byte_array_from_slice(&out) }
            .map_err(|e| WmError::Encode(format!("byte_array_from_slice: {e}")))
    }));
    match result {
        Ok(Ok(arr)) => arr,
        Ok(Err(e)) => {
            throw(&mut env, &e);
            std::ptr::null_mut()
        }
        Err(_) => {
            throw_msg(&mut env, "[2] internal panic in embedText".into());
            std::ptr::null_mut()
        }
    }
}

/// Java: static native String extractText(byte[] image, int algo, long key, int lsbDepth)
#[no_mangle]
pub extern "system" fn Java_io_hiddenwm_HiddenWm_extractText(
    mut env: JNIEnv,
    _class: JClass,
    image: jbyteArray,
    algo: jint,
    key: jlong,
    lsb_depth: jint,
) -> JString {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<JString, WmError> {
        let img_bytes: Vec<u8> = unsafe { env.convert_byte_array(image) }
            .map_err(|e| WmError::BadParams(format!("read image bytes: {e}")))?;
        let img = wm_core::imageio::decode_rgb(&img_bytes)?;
        let params = build_extract_params(algo, key, lsb_depth)?;
        let (text, _) = wm_core::extract_text(&img, &params)?;
        let jstr = env
            .new_string(&text)
            .map_err(|e| WmError::Encode(format!("new_string: {e}")))?;
        Ok(jstr)
    }));
    match result {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            throw(&mut env, &e);
            JString::from(jni::objects::JObject::null())
        }
        Err(_) => {
            throw_msg(&mut env, "[2] internal panic in extractText".into());
            JString::from(jni::objects::JObject::null())
        }
    }
}

/// Java: static native byte[] embedImage(byte[] image, byte[] watermark, int algo,
///     double strength, long key, int ecc, int wmWidth, int format, int quality)
#[no_mangle]
pub extern "system" fn Java_io_hiddenwm_HiddenWm_embedImage(
    mut env: JNIEnv,
    _class: JClass,
    image: jbyteArray,
    watermark: jbyteArray,
    algo: jint,
    strength: jdouble,
    key: jlong,
    ecc: jint,
    wm_width: jint,
    format: jint,
    quality: jint,
) -> jbyteArray {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<jbyteArray, WmError> {
        let img_bytes: Vec<u8> = unsafe { env.convert_byte_array(image) }
            .map_err(|e| WmError::BadParams(format!("read image bytes: {e}")))?;
        let wm_bytes: Vec<u8> = unsafe { env.convert_byte_array(watermark) }
            .map_err(|e| WmError::BadParams(format!("read watermark bytes: {e}")))?;
        let params = build_embed_params(algo, strength, key, ecc, 1)?;
        let format = format_from_id(format)?;

        let mut img = wm_core::imageio::decode_rgb(&img_bytes)?;
        let (w, bits) = prepare_watermark(&wm_bytes, &img, &params, wm_width)?;
        wm_core::embed_bitmap(&mut img, w, w, &bits, &params)?;
        let out = wm_core::imageio::encode_rgb(&img, format, quality.clamp(1, 100) as u8)?;
        unsafe { env.byte_array_from_slice(&out) }
            .map_err(|e| WmError::Encode(format!("byte_array_from_slice: {e}")))
    }));
    match result {
        Ok(Ok(arr)) => arr,
        Ok(Err(e)) => {
            throw(&mut env, &e);
            std::ptr::null_mut()
        }
        Err(_) => {
            throw_msg(&mut env, "[2] internal panic in embedImage".into());
            std::ptr::null_mut()
        }
    }
}

/// Java: static native byte[] extractImage(byte[] image, int algo, long key, int lsbDepth)
/// 返回 PNG 字节
#[no_mangle]
pub extern "system" fn Java_io_hiddenwm_HiddenWm_extractImage(
    mut env: JNIEnv,
    _class: JClass,
    image: jbyteArray,
    algo: jint,
    key: jlong,
    lsb_depth: jint,
) -> jbyteArray {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<jbyteArray, WmError> {
        let img_bytes: Vec<u8> = unsafe { env.convert_byte_array(image) }
            .map_err(|e| WmError::BadParams(format!("read image bytes: {e}")))?;
        let img = wm_core::imageio::decode_rgb(&img_bytes)?;
        let params = build_extract_params(algo, key, lsb_depth)?;
        let (w, h, bits, _) = wm_core::extract_bitmap(&img, &params)?;
        let gray = wm_core::bitmap::bits_to_gray(w, h, &bits);
        let out = wm_core::imageio::encode_rgb(
            &image::DynamicImage::ImageLuma8(gray).to_rgb8(),
            OutputFormat::Png,
            95,
        )?;
        unsafe { env.byte_array_from_slice(&out) }
            .map_err(|e| WmError::Encode(format!("byte_array_from_slice: {e}")))
    }));
    match result {
        Ok(Ok(arr)) => arr,
        Ok(Err(e)) => {
            throw(&mut env, &e);
            std::ptr::null_mut()
        }
        Err(_) => {
            throw_msg(&mut env, "[2] internal panic in extractImage".into());
            std::ptr::null_mut()
        }
    }
}

// ---------- 快路径 API（direct ByteBuffer，零拷贝） ----------

/// Java: static native ByteBuffer embedTextDirect(ByteBuffer image, String text,
///     int algo, double strength, long key, int ecc, int lsbDepth, int format, int quality)
///
/// 输入：direct ByteBuffer（position 必须为 0，limit = 数据长度）
/// 输出：direct ByteBuffer 包装 Rust 分配的缓冲；用完必须调 freeBuffer
#[no_mangle]
pub extern "system" fn Java_io_hiddenwm_HiddenWm_embedTextDirect(
    mut env: JNIEnv,
    _class: JClass,
    image: JByteBuffer,
    text: JString,
    algo: jint,
    strength: jdouble,
    key: jlong,
    ecc: jint,
    lsb_depth: jint,
    format: jint,
    quality: jint,
) -> JByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<JByteBuffer, WmError> {
        // 零拷贝读取输入：直接取 native 内存视图
        let (ptr, len): (*mut u8, usize) = {
            let cap = unsafe { env.get_direct_buffer_capacity(&image) }
                .map_err(|e| WmError::BadParams(format!("not a direct buffer: {e}")))?
                .ok_or_else(|| WmError::BadParams("not a direct buffer".into()))?;
            if cap == 0 {
                return Err(WmError::BadParams("empty direct buffer".into()));
            }
            let addr = unsafe { env.get_direct_buffer_address(&image) }
                .map_err(|e| WmError::BadParams(format!("not a direct buffer: {e}")))?;
            (addr.as_mut_ptr(), addr.len())
        };
        let img_bytes: &[u8] = unsafe { std::slice::from_raw_parts(ptr, len) };

        let text: String = unsafe { env.get_string(&text) }
            .map_err(|e| WmError::BadParams(format!("read text: {e}")))?
            .into();
        let params = build_embed_params(algo, strength, key, ecc, lsb_depth)?;
        let format = format_from_id(format)?;
        let (out, _, _) = do_embed_text(img_bytes, &text, &params, format, quality)?;

        // 输出：Box 化固定地址，包装为 direct ByteBuffer（len == capacity == out.len()）
        let mut boxed = out.into_boxed_slice();
        let ptr = boxed.as_mut_ptr();
        let len = boxed.len();
        std::mem::forget(boxed); // 所有权移交 Java 侧，freeBuffer 时回收
        unsafe { env.new_direct_byte_buffer(ptr, len) }
            .map_err(|e| WmError::Encode(format!("new_direct_byte_buffer: {e}")))
    }));
    match result {
        Ok(Ok(buf)) => buf,
        Ok(Err(e)) => {
            throw(&mut env, &e);
            JByteBuffer::from(jni::objects::JObject::null())
        }
        Err(_) => {
            throw_msg(&mut env, "[2] internal panic in embedTextDirect".into());
            JByteBuffer::from(jni::objects::JObject::null())
        }
    }
}

/// Java: static native void freeBuffer(ByteBuffer buf)
///
/// 释放 embedTextDirect 返回的缓冲。必须传入原 ByteBuffer 对象
/// （不得使用 duplicate/slice 后的副本）。
#[no_mangle]
pub extern "system" fn Java_io_hiddenwm_HiddenWm_freeBuffer(
    mut env: JNIEnv,
    _class: JClass,
    buf: JByteBuffer,
) {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), WmError> {
        let cap = unsafe { env.get_direct_buffer_capacity(&buf) }
            .map_err(|e| WmError::BadParams(format!("not a direct buffer: {e}")))?
            .ok_or_else(|| WmError::BadParams("not a direct buffer".into()))?;
        let addr = unsafe { env.get_direct_buffer_address(&buf) }
            .map_err(|e| WmError::BadParams(format!("not a direct buffer: {e}")))?;
        // 输出缓冲按 len == capacity 精确分配，这里安全回收
        if cap == addr.len() && cap > 0 {
            let ptr = addr.as_mut_ptr();
            unsafe {
                drop(Vec::from_raw_parts(ptr, cap, cap));
            }
        }
        Ok(())
    }));
    match result {
        Ok(()) => {}
        Ok(Err(_)) | Err(_) => {
            // freeBuffer 失败只造成内存泄漏，不影响正确性，静默
        }
    }
}

/// Java: static native String nativeVersion()
#[no_mangle]
pub extern "system" fn Java_io_hiddenwm_HiddenWm_nativeVersion(
    mut env: JNIEnv,
    _class: JClass,
) -> JString {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<JString, WmError> {
        env.new_string(format!("hidden-wm core {VERSION}"))
            .map_err(|e| WmError::Encode(format!("new_string: {e}")))
    }));
    match result {
        Ok(Ok(s)) => s,
        _ => JString::from(jni::objects::JObject::null()),
    }
}
