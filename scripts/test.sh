#!/usr/bin/env bash
# hidden-wm 一键测试脚本（Linux/CI 用）
#
# 用法：
#   ./scripts/test.sh                 # 基础验证：fmt + clippy + 全量测试（debug，速度优先）
#   ./scripts/test.sh --release       # 额外构建 release 产物（四平台部署件）
#   ./scripts/test.sh --bench         # 额外跑一次 criterion 基准冒烟（验证 bench 可运行）
#   ./scripts/test.sh --release --bench
#
# 退出码：0 全部通过；非 0 为首个失败步骤的退出码。

set -euo pipefail

BUILD_RELEASE=false
RUN_BENCH=false
for arg in "$@"; do
    case "$arg" in
        --release) BUILD_RELEASE=true ;;
        --bench)   RUN_BENCH=true ;;
        *) echo "未知参数: $arg（支持 --release / --bench）"; exit 2 ;;
    esac
done

# ---------- 输出辅助 ----------
STEP=0
FAILED=0
step() {
    STEP=$((STEP + 1))
    echo ""
    echo "=========================================="
    echo "[步骤 $STEP] $1"
    echo "=========================================="
}

fail() {
    echo ""
    echo "❌ 验证未全部通过（失败于步骤 $STEP：$1）"
    exit 1
}

trap 'fail "命令执行出错（退出码 $?）"' ERR

# ---------- 0. 环境预检 ----------
step "环境预检"
if ! command -v cargo >/dev/null 2>&1; then
    echo "错误：未找到 cargo。请先安装 Rust 工具链（https://rustup.rs）"
    echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y"
    exit 2
fi
echo "cargo:  $(cargo --version)"
echo "rustc:  $(rustc --version)"
echo "目标:   $(rustc -vV | grep host)"

# 1. 格式检查（不阻塞测试，仅提示；CI 中如需强制可改 set 为独立失败）
step "代码格式检查（cargo fmt --check）"
if cargo fmt --all --check; then
    echo "✓ 格式符合 rustfmt 规范"
else
    echo "⚠ 存在格式偏差（不阻塞测试；执行 cargo fmt --all 修复）"
fi

# 2. 静态检查
step "静态检查（cargo clippy）"
cargo clippy --workspace --all-targets -- -D warnings
echo "✓ clippy 无警告"

# 3. 全量测试（debug 构建：wm-core 单元测试 + 集成测试 + CLI 子进程测试 + gRPC 服务测试）
step "全量测试（cargo test --workspace）"
cargo test --workspace
echo "✓ 全部测试通过"

# 4. release 构建（可选）：产出 CLI / JNI 动态库 / gRPC 服务三件套
if $BUILD_RELEASE; then
    step "release 构建（cargo build --workspace --release）"
    cargo build --workspace --release
    echo "✓ 构建完成，产物位于 target/release/："
    ls -lh target/release/ | grep -E 'hidden-wm|hidden_wm_jni' || true
fi

# 5. 基准冒烟（可选）：仅验证 bench 能运行，不采集完整数据
if $RUN_BENCH; then
    step "基准冒烟（cargo bench，快速档）"
    # criterion 支持 --measurement-time/--warm-up-time 缩短单次运行
    cargo bench -p wm-core -- --measurement-time 2 --warm-up-time 1
    echo "✓ 基准可运行（正式数据请用不带参数的 cargo bench -p wm-core）"
fi

# ---------- 汇总 ----------
echo ""
echo "=========================================="
echo "✅ 验证全部通过（共 $STEP 步）"
echo ""
echo "后续事项："
echo "  1. 正式基准：cargo bench -p wm-core，结果回填 docs/performance.md"
echo "  2. 已知首次构建风险点：reed-solomon 0.3 版本号 / jni 0.21 API 签名 /"
echo "     tonic 0.12 生成代码细节，若编译报错优先排查这三处"
echo "=========================================="
