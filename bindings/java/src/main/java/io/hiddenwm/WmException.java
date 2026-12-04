package io.hiddenwm;

/**
 * 隐藏水印 JNI 异常。
 * 消息格式："[code] 描述"，code 与 CLI 退出码一致：
 * 2=参数错误 3=图像解码失败 4=未找到水印 5=容量不足 6=IO/编码错误
 */
public class WmException extends Exception {
    private final int code;

    public WmException(String message) {
        super(message);
        this.code = parseCode(message);
    }

    /** 从消息前缀 "[code] ..." 解析错误码，解析失败返回 -1 */
    private static int parseCode(String message) {
        if (message != null && message.startsWith("[") && message.length() > 2) {
            int end = message.indexOf(']');
            if (end > 1) {
                try {
                    return Integer.parseInt(message.substring(1, end));
                } catch (NumberFormatException ignored) {
                }
            }
        }
        return -1;
    }

    public int getCode() {
        return code;
    }
}
