# Embedded by selfhost.py inside the complete, terminal-attached install script.
fail() { printf '%s\n' "$*" >&2; exit 1; }

admin() {
    if [ "$(id -u)" = 0 ]; then
        "$@"
    elif command -v sudo >/dev/null; then
        sudo -H "$@"
    else
        fail '安装缺失组件需要管理员权限，请使用具备 sudo 权限的账户。'
    fi
}

python_ok() {
    "$1" -I -c 'import sys,lzma; sys.exit(sys.version_info < (3,8))' >/dev/null 2>&1
}

compose_ok() {
    # Match prepare_docker(): a plugin in ~/.docker may not exist for sudo -H.
    if [ "$system_docker" = yes ]; then
        version=$(sudo -H /usr/bin/docker --host unix:///var/run/docker.sock compose version --short) || return 1
    else
        version=$(docker compose version --short 2>/dev/null) || return 1
    fi
    printf '%s\n' "$version" | grep -Eq '^v?(2\.(1[7-9]|[2-9][0-9]|[1-9][0-9]{2,})|([3-9]|[1-9][0-9]+)\.[0-9]+)([.-]|$)'
}

candidate() {
    LC_ALL=C apt-cache policy "$1" | awk '/Candidate:/ && $2 != "(none)" {print $2; exit}'
}

# Only add Docker's scoped signing key and repository when the configured
# repositories cannot supply a compatible engine/plugin combination.
docker_repo() {
    key=/etc/apt/keyrings/clipbridge-docker.asc
    sources=/etc/apt/sources.list.d/clipbridge-docker.sources
    [ ! -e "$sources" ] || fail '已有 Docker 软件源未提供所需组件，请检查 APT 配置。'
    printf '将添加 Docker 官方 APT 软件源，用于安装和更新缺少的组件。\n'
    if [ ! -d /etc/apt/keyrings ]; then
        admin install -d -m 0755 /etc/apt/keyrings
    fi
    digest=1500c1f56fa9e26b9b8f42452a553675796ade0807cdce11975eb98170b3a570
    if [ ! -e "$key" ]; then
        armor=$(curl -qfsSL --proto '=https' --proto-redir '=https' --max-time 45 "https://download.docker.com/linux/$ID/gpg")
        actual=$(printf '%s\n' "$armor" | sha256sum)
        [ "${actual%% *}" = "$digest" ] || fail 'Docker 软件源签名密钥校验失败，已停止安装。'
        printf '%s\n' "$armor" | admin dd of="$key" conv=excl status=none
        admin chmod 0644 "$key"
    fi
    printf '%s  %s\n' "$digest" "$key" | sha256sum -c --status || fail '已有 Docker 密钥不匹配。'
    arch=$(dpkg --print-architecture)
    printf 'Types: deb\nURIs: https://download.docker.com/linux/%s\nSuites: %s\nComponents: stable\nArchitectures: %s\nSigned-By: %s\n' \
        "$ID" "$VERSION_CODENAME" "$arch" "$key" | admin dd of="$sources" conv=excl status=none
    admin chmod 0644 "$sources"
    admin apt-get update
}

[ "$(uname -s)" = Linux ] || fail '安装脚本仅支持 Linux。'
[ -t 0 ] || fail '请在交互终端运行安装命令。'
[ ! -e "$HOME/ClipBridge" ] && [ ! -L "$HOME/ClipBridge" ] || fail '~/ClipBridge 已存在，未覆盖。'
cd "$HOME"
unset CLIPBRIDGE_DOMAIN COMPOSE_PROJECT_NAME COMPOSE_FILE COMPOSE_ENV_FILES
host=${DOCKER_HOST:-}
have_cli=no
if command -v docker >/dev/null; then
    have_cli=yes
    if [ -z "$host" ] || [ -n "${DOCKER_CONTEXT:-}" ]; then
        host=$(docker context inspect --format '{{.Endpoints.docker.Host}}') || fail '无法确认本机 Docker 上下文。'
    fi
elif [ -n "${DOCKER_CONTEXT:-}" ]; then
    fail '未找到 Docker，无法确认已设置的 Docker 上下文。'
fi
case "$host" in ''|unix:///*) ;; *) fail '请使用本机 Docker，不会操作远程服务。' ;; esac

python=python3
need_python=no
if ! python_ok python3; then
    python=/usr/bin/python3
    if ! python_ok "$python"; then need_python=yes; fi
fi
need_engine=no
need_compose=no
if [ "$have_cli" = no ]; then
    need_engine=yes
elif ! command -v dockerd >/dev/null && [ ! -x /usr/sbin/dockerd ] &&
     ! docker info --format '{{.ServerVersion}}' >/dev/null 2>&1 && [ ! -S "${host#unix://}" ]; then
    need_engine=yes
fi
system_docker=no
case "$host" in
    unix:///var/run/docker.sock|unix:///run/docker.sock)
        # Start an existing daemon before selecting the identity that will
        # read its socket and the corresponding user's Compose plugin.
        if [ "$need_engine" = no ] && [ ! -S "${host#unix://}" ] &&
           ! docker info --format '{{.ServerVersion}}' >/dev/null 2>&1 &&
           command -v systemctl >/dev/null && [ "$(systemctl show docker -p ActiveState --value)" = inactive ]; then
            printf '正在启动本机 Docker 服务。\n'
            admin systemctl start docker || fail '无法启动 Docker，请检查系统服务。'
        fi
        if [ "$have_cli" = yes ] && [ "$(readlink -f "$(command -v docker)")" = /usr/bin/docker ] &&
           [ "$(id -u)" != 0 ] && { [ "$need_engine" = yes ] ||
           { [ -S /var/run/docker.sock ] && [ ! -w /var/run/docker.sock ]; }; }; then
            system_docker=yes
        fi ;;
esac
if [ "$have_cli" = no ] || ! compose_ok; then need_compose=yes; fi

if [ "$need_python" = yes ] || [ "$need_engine" = yes ] || [ "$need_compose" = yes ]; then
    [ -r /etc/os-release ] || fail '无法识别系统，请手动安装 Python 3、Docker 和 Compose。'
    . /etc/os-release
    case "${ID:-}:${VERSION_CODENAME:-}" in
        debian:bookworm|debian:trixie|ubuntu:jammy|ubuntu:noble|ubuntu:resolute) ;;
        *) fail '该系统暂不自动安装依赖。请准备 Python 3.8+、Docker 和 Compose v2.17+ 后重试。' ;;
    esac
    if [ "$need_engine" = yes ] || [ "$need_compose" = yes ]; then
        case "$host" in ''|unix:///var/run/docker.sock|unix:///run/docker.sock) ;;
            *) fail '检测到自定义 Docker 套接字，请在原安装环境中补齐 Docker 和 Compose。' ;;
        esac
    fi
    printf '正在检查软件源并安装缺失组件，使用普通账户时可能需要 sudo。\n'
    admin apt-get update
    set --
    if [ "$need_python" = yes ]; then set -- "$@" python3; fi
    engine=docker.io
    if [ -n "$(candidate docker-ce)" ]; then engine=docker-ce; fi
    if [ "$need_compose" = yes ]; then
        if [ -n "$(candidate docker-compose-plugin)" ]; then
            plugin=docker-compose-plugin
        elif [ -n "$(candidate docker-compose-v2)" ]; then
            plugin=docker-compose-v2
        elif dpkg --compare-versions "$(candidate docker-compose)" ge 2.17; then
            plugin=docker-compose
        else
            docker_repo
            plugin=docker-compose-plugin
            engine=docker-ce
        fi
        set -- "$@" "$plugin"
    fi
    if [ "$need_engine" = yes ]; then
        if [ "$engine" = docker-ce ]; then
            set -- "$@" docker-ce docker-ce-cli containerd.io
        else
            set -- "$@" docker.io
            # Debian 13 splits the CLI out of docker.io as a recommendation.
            if [ -n "$(candidate docker-cli)" ]; then set -- "$@" docker-cli; fi
        fi
    fi
    printf '正在安装 %s\n' "$*"
    admin apt-get -y --no-remove --no-install-recommends install "$@" ||
        fail '安装未完成。请检查软件源、权限和冲突包，脚本不会自动卸载现有软件。'
    hash -r
    python_ok "$python" || fail '需要包含 lzma 的 Python 3.8 或更新版本。'
    compose_ok || fail '未检测到可用的 Docker Compose v2.17 或更新版本。'
fi
if [ "$need_engine" = yes ]; then
    admin systemctl enable --now docker || fail '无法启动 Docker，请检查系统服务。'
fi
