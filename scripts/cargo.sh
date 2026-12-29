#!/usr/bin/env bash
# 在 Git Bash 里运行 cargo：先加载 MSVC 开发者环境（vcvars64.bat）。
#
# 为什么需要：Git Bash 的 PATH 里 /usr/bin/link.exe（GNU link）排在 MSVC link.exe 前面，
# 且默认没有 LIB/INCLUDE 环境；直接 `cargo build` 会报
#   linking with `link.exe` failed ... link: extra operand
# 本脚本按标准安装位置自动寻找 vcvars64.bat（不写死机器路径），找不到就显式报错退出。
#
# 用法：scripts/cargo.sh build --workspace
#       scripts/cargo.sh test --workspace
#       scripts/cargo.sh clippy --workspace --all-targets -- -D warnings
#       scripts/cargo.sh fmt --all -- --check
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

find_vcvars() {
    if [[ -n "${VCVARS64:-}" && -f "${VCVARS64}" ]]; then
        printf '%s\n' "${VCVARS64}"
        return 0
    fi
    local pf86="${ProgramFiles_x86:-/c/Program Files (x86)}"
    local pf="${ProgramFiles:-/c/Program Files}"
    local c
    for c in "$pf86"/Microsoft\ Visual\ Studio/*/*/VC/Auxiliary/Build/vcvars64.bat \
             "$pf"/Microsoft\ Visual\ Studio/*/*/VC/Auxiliary/Build/vcvars64.bat \
             "$pf86"/Microsoft\ Visual\ Studio/*/VC/Auxiliary/Build/vcvars64.bat; do
        if [[ -f "$c" ]]; then
            printf '%s\n' "$c"
            return 0
        fi
    done
    return 1
}

VCVARS="$(find_vcvars || true)"
if [[ -z "$VCVARS" ]]; then
    echo "[cargo.sh] 找不到 vcvars64.bat；请设置 VCVARS64=<完整路径> 后重试" >&2
    exit 2
fi

# 把 MSYS 路径转成 Windows 路径给 cmd 用
winpath() {
    if command -v cygpath >/dev/null 2>&1; then
        cygpath -w "$1"
    else
        printf '%s\n' "$1"
    fi
}

TMPDIR_WIN="$(winpath "$(mktemp -d)")"
BAT="$TMPDIR_WIN\\cargo-run.bat"
{
    printf '@echo off\r\n'
    printf 'call "%s" >nul\r\n' "$(winpath "$VCVARS")"
    printf 'cd /d "%s"\r\n' "$(winpath "$ROOT")"
    printf 'cargo'
    for a in "$@"; do
        # 转义批处理里的双引号：参数里的 " 变成 \"
        local_esc="${a//\"/\\\"}"
        printf ' "%s"' "$local_esc"
    done
    printf '\r\n'
} > "$(cygpath -u "$BAT")"

export MSYS2_ARG_CONV_EXCL='*'
rc=0
cmd /c "$BAT" || rc=$?
rm -rf "$(cygpath -u "$TMPDIR_WIN")"
exit $rc
