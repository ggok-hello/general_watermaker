#!/usr/bin/env bash
# 本地交叉编译 Linux 产物（Windows/macOS 上装有 Docker 即可，无需本地 Rust）
#
# 用法：
#   ./scripts/cross-build.sh                    # 构建全部三个 Linux 目标
#   ./scripts/cross-build.sh x86_64             # 只构建 glibc x86_64
#   ./scripts/cross-build.sh musl aarch64       # 任意组合
#   ./scripts/cross-build.sh --test             # 额外在容器内跑全量测试（原生 x86_64）
#
# 产物输出到 dist/：
#   dist/linux-x86_64/    glibc 版（主流发行版）
#   dist/linux-musl/      静态版（Alpine / 任意发行版免依赖）
#   dist/linux-aarch64/   ARM64 glibc 版
#
# 缓存：cargo 注册表与工具链持久化在 docker 卷 hiddenwm-cargo / hiddenwm-rustup 中，
#       重置缓存：docker volume rm hiddenwm-cargo hiddenwm-rustup

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

TARGETS=()
RUN_TEST=false
for arg in "$@"; do
    case "$arg" in
        --test) RUN_TEST=true ;;
        x86_64 | musl | aarch64) TARGETS+=("$arg") ;;
        *) echo "未知参数: $arg（支持 x86_64 / musl / aarch64 / --test）"; exit 2 ;;
    esac
done
[ ${#TARGETS[@]} -eq 0 ] && TARGETS=(x86_64 musl aarch64)

# ---------- Docker 预检 ----------
if ! command -v docker >/dev/null 2>&1; then
    echo "错误：未找到 docker，请先安装 Docker Desktop"
    exit 2
fi
if ! docker info >/dev/null 2>&1; then
    echo "错误：Docker 守护进程未运行，请启动 Docker Desktop"
    exit 2
fi

IMAGE=hiddenwm-cross-builder
echo "==> 构建交叉编译镜像 $IMAGE（有缓存时秒级完成）"
docker build -f scripts/docker/Dockerfile.cross -t "$IMAGE" scripts/docker

declare -A TRIPLE=(
    [x86_64]=x86_64-unknown-linux-gnu
    [musl]=x86_64-unknown-linux-musl
    [aarch64]=aarch64-unknown-linux-gnu
)

run_container() {
    docker run --rm \
        -v "$PWD":/work -w /work \
        -v hiddenwm-rustup:/usr/local/rustup \
        -v hiddenwm-cargo:/usr/local/cargo \
        "$IMAGE" "$@"
}

for t in "${TARGETS[@]}"; do
    triple="${TRIPLE[$t]}"
    echo ""
    echo "==> 构建 $triple"
    run_container cargo build --workspace --release --target "$triple"

    dist="dist/linux-$t"
    mkdir -p "$dist"
    rel="target/$triple/release"
    cp "$rel/hidden-wm" "$rel/hidden-wm-server" "$rel/libhidden_wm_jni.so" "$dist/"
    echo "    → $dist/"
done

if $RUN_TEST; then
    echo ""
    echo "==> 容器内原生全量测试（交叉目标产物无法在 x86 宿主机执行，测试只跑原生）"
    run_container cargo test --workspace
fi

echo ""
echo "✅ 完成，产物清单："
ls -lh dist/linux-*/ | grep -v '^total' | grep -v '^$'
