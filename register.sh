#!/bin/sh
# Local administrator entry point. No credential or fingerprint arguments.
set -eu
cd "$(dirname "$0")"
if [ "${1:-}" = --sudo-docker ]; then
    shift
    run_docker() { sudo -H /usr/bin/docker --host unix:///var/run/docker.sock "$@"; }
else
    run_docker() { docker "$@"; }
fi
mode=file
if [ "$#" -eq 0 ]; then
    if [ -t 0 ] && [ -t 1 ] && [ -z "${CI:-}" ]; then
        mode=terminal
    fi
elif [ "$#" -eq 1 ] && [ "$1" = --approve ]; then
    mode=approve
elif [ "$#" -ne 1 ] || [ "$1" != --file ]; then
    echo '用法 sh register.sh [--file | --approve]' >&2
    exit 1
fi
[ ! -L windows.id ] || { echo '登记文件不能是符号链接。' >&2; exit 1; }
# Retain the old single-file mount for upgrades. Empty means no legacy owner.
if [ ! -e windows.id ]; then
    (umask 022; set -C; : > windows.id)
fi
[ -f windows.id ] || exit 1
if [ "$mode" = file ]; then
    [ ! -L connection.txt ] || { echo '连接地址文件不能是符号链接。' >&2; exit 1; }
    # Generated files have no trailing newline. Never replace notes or a list of links.
    if [ -e connection.txt ] && { [ ! -f connection.txt ] ||
        [ "$(wc -l <connection.txt)" -ne 0 ] ||
        ! LC_ALL=C grep -IEq '^https://[a-zA-Z0-9.-]+(:[0-9]+)?/#cb-connect=[a-zA-Z0-9_-]{43}$' connection.txt; }; then
        echo '已有其他同名文件，请先移走 connection.txt。' >&2
        exit 1
    fi
fi
run_docker compose -f compose.yaml up -d bridge
if [ "$mode" = approve ]; then
    run_docker compose -f compose.yaml exec -T bridge node enrollment.mjs
    exit
fi
# Buffer until issuance succeeds. Keep the address out of argv and shell tracing.
umask 077
tmp=$(mktemp ./connection.txt.XXXXXXXX)
trap 'rm -f "$tmp"' EXIT
run_docker compose -f compose.yaml exec -T bridge node enrollment.mjs issue >"$tmp"
if [ ! -s "$tmp" ]; then
    printf '已有电脑登记，未生成新地址。需要换机时请运行 sh register.sh --approve。\n'
elif [ "$mode" = terminal ]; then
    printf '\n剪桥已启动，请复制下方专属地址（15 分钟内有效，仅可使用一次）\n\n'
    cat <"$tmp"
    printf '\n\n在 Windows 剪桥中点击「粘贴专属地址」→「连接」。请勿分享此地址。\n'
else
    mv -f "$tmp" connection.txt
    printf '专属连接地址已生成，请在 15 分钟内将 connection.txt 的内容粘贴到剪桥。请勿分享。\n'
fi
