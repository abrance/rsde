#!/usr/bin/env bash
# ============================================================================
# build-rsagent-package.sh
# 构建 rsagent 安装包 (tar.gz)
#
# 用法:
#   ./scripts/build-rsagent-package.sh [选项]
#
# 选项:
#   --version VERSION    指定版本号 (默认: 从 Cargo.toml workspace 自动读取)
#   --os OS              目标操作系统 (默认: 当前构建机 OS)
#   --arch ARCH          目标架构 (默认: 当前构建机架构)
#   --output-dir DIR     产物输出目录 (默认: ./bin)
#   --staging-dir DIR    临时打包目录 (默认: 自动创建并清理)
#   --skip-build         跳过 cargo build 步骤，直接使用已有的 target/release/rsagent
#   --help               显示帮助信息
#
# 产物:
#   rsagent-{version}-{os}-{arch}.tar.gz
#   rsagent-{version}-{os}-{arch}.tar.gz.sha256
# ============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

# ---- 默认值 ----
VERSION=""
OS=""
ARCH=""
OUTPUT_DIR="$PROJECT_ROOT/bin"
STAGING_DIR=""
SKIP_BUILD=false

# ---- 解析参数 ----
while [[ $# -gt 0 ]]; do
    case "$1" in
        --version)     VERSION="$2";     shift 2 ;;
        --os)          OS="$2";          shift 2 ;;
        --arch)        ARCH="$2";        shift 2 ;;
        --output-dir)  OUTPUT_DIR="$2";  shift 2 ;;
        --staging-dir) STAGING_DIR="$2"; shift 2 ;;
        --skip-build)  SKIP_BUILD=true;  shift ;;
        --help)
            sed -n '/^# 用法:/,/^$/p' "$0" | sed 's/^# //; s/^#$//'
            exit 0
            ;;
        *) echo "未知参数: $1"; exit 1 ;;
    esac
done

# ---- 自动检测缺失参数 ----
if [[ -z "$VERSION" ]]; then
    VERSION="$(grep '^version\s*=' "$PROJECT_ROOT/Cargo.toml" | head -1 | sed 's/.*"\(.*\)".*/\1/')"
    if [[ -z "$VERSION" ]]; then
        echo "错误: 无法自动检测版本号，请通过 --version 指定" >&2
        exit 1
    fi
fi

if [[ -z "$OS" ]]; then
    OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
fi

if [[ -z "$ARCH" ]]; then
    ARCH="$(uname -m)"
    case "$ARCH" in
        x86_64)  ARCH="amd64" ;;
        aarch64) ARCH="arm64" ;;
    esac
fi

# ---- 路径定义 ----
BINARY_NAME="rsagent"
PACKAGE_NAME="rsagent-${VERSION}-${OS}-${ARCH}"
BINARY_SRC="$PROJECT_ROOT/target/release/$BINARY_NAME"
BINARY_DST="bin/$BINARY_NAME"
STAGING_PARENT=""

if [[ -z "$STAGING_DIR" ]]; then
    STAGING_PARENT="$(mktemp -d)"
    STAGING_DIR="$STAGING_PARENT/$PACKAGE_NAME"
else
    STAGING_DIR="$STAGING_DIR/$PACKAGE_NAME"
fi

OUTPUT_FILE="$OUTPUT_DIR/$PACKAGE_NAME.tar.gz"
CHECKSUM_FILE="$OUTPUT_FILE.sha256"

cleanup() {
    if [[ -n "$STAGING_PARENT" && -d "$STAGING_PARENT" ]]; then
        rm -rf "$STAGING_PARENT"
    fi
}
trap cleanup EXIT

# ============================================================================
# 步骤 1: 编译 rsagent 二进制
# ============================================================================
echo "[1/7] 编译 rsagent 二进制..."

if [[ "$SKIP_BUILD" == true ]]; then
    if [[ ! -f "$BINARY_SRC" ]]; then
        echo "错误: --skip-build 指定但 $BINARY_SRC 不存在" >&2
        exit 1
    fi
    echo "    跳过编译，使用已有二进制: $BINARY_SRC"
else
    cd "$PROJECT_ROOT"
    cargo build --release -p rsagent
    echo "    编译完成"
fi

# ============================================================================
# 步骤 2: 生成包内目录结构
# ============================================================================
echo "[2/7] 生成包内目录结构..."

mkdir -p "$STAGING_DIR/bin"
mkdir -p "$STAGING_DIR/scripts"
mkdir -p "$STAGING_DIR/conf"
mkdir -p "$STAGING_DIR/manifest"
echo "    目录结构已创建: $STAGING_DIR"

# ============================================================================
# 步骤 3: 拷贝 rsagent 二进制
# ============================================================================
echo "[3/7] 拷贝二进制文件..."

cp "$BINARY_SRC" "$STAGING_DIR/$BINARY_DST"
chmod +x "$STAGING_DIR/$BINARY_DST"
echo "    已拷贝: $STAGING_DIR/$BINARY_DST"

# ============================================================================
# 步骤 4: 写入生命周期脚本
# ============================================================================
echo "[4/7] 写入生命周期脚本..."

# --- install.sh ---
cat > "$STAGING_DIR/scripts/install.sh" << 'SCRIPT'
#!/usr/bin/env bash
# ============================================================================
# rsagent install.sh — 默认生命周期脚本：安装 rsagent
#
# 用法:
#   ./scripts/install.sh [--config /path/to/rsagent.toml] [--install-root /opt/rsagent]
#
# 职责:
#   1. 安放 rsagent 可执行文件到 /usr/local/bin
#   2. 落盘配置文件（如果目标路径不存在）
#   3. 创建 systemd 服务单元
#   4. 启动 rsagent 服务
# ============================================================================

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PACKAGE_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
BIN_SRC="$PACKAGE_DIR/bin/rsagent"

INSTALL_ROOT="/opt/rsagent"
CONFIG_DST="/etc/rsagent/rsagent.toml"
SYSTEMD_UNIT="/etc/systemd/system/rsagent.service"
USER_CONFIG=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --config)       USER_CONFIG="$2";       shift 2 ;;
        --install-root) INSTALL_ROOT="$2";      shift 2 ;;
        --help)
            echo "用法: $0 [--config PATH] [--install-root PATH]"
            exit 0
            ;;
        *) echo "未知参数: $1"; exit 1 ;;
    esac
done

# 1. 安放可执行文件
echo "安装 rsagent 到 /usr/local/bin/rsagent ..."
install -m 0755 -d /usr/local/bin
install -m 0755 "$BIN_SRC" /usr/local/bin/rsagent

# 2. 落盘配置文件
CONFIG_SRC="${USER_CONFIG:-$PACKAGE_DIR/conf/rsagent.example.toml}"
if [[ ! -f "$CONFIG_DST" ]]; then
    echo "创建配置文件 $CONFIG_DST ..."
    install -m 0755 -d "$(dirname "$CONFIG_DST")"
    cp "$CONFIG_SRC" "$CONFIG_DST"
    echo "  请编辑 $CONFIG_DST 填写正确的 nodemanage_sync_url 和 agent_id"
else
    echo "配置文件 $CONFIG_DST 已存在，跳过"
fi

# 3. 创建 systemd 服务单元
if [[ ! -f "$SYSTEMD_UNIT" ]]; then
    echo "创建 systemd 服务单元 $SYSTEMD_UNIT ..."
    cat > "$SYSTEMD_UNIT" << 'UNIT'
[Unit]
Description=RSDE Node Agent
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=/usr/local/bin/rsagent --config /etc/rsagent/rsagent.toml
Restart=always
RestartSec=10
User=root

[Install]
WantedBy=multi-user.target
UNIT
    systemctl daemon-reload
fi

# 4. 启动服务
echo "启动 rsagent 服务 ..."
systemctl enable rsagent
systemctl start rsagent
echo "rsagent 安装完成"
SCRIPT
chmod +x "$STAGING_DIR/scripts/install.sh"

# --- restart.sh ---
cat > "$STAGING_DIR/scripts/restart.sh" << 'SCRIPT'
#!/usr/bin/env bash
# ============================================================================
# rsagent restart.sh — 默认生命周期脚本：重启 rsagent
#
# 用法:
#   ./scripts/restart.sh
#
# 职责:
#   重启 rsagent systemd 服务，保留现有配置和数据。
# ============================================================================

set -euo pipefail

echo "重启 rsagent 服务 ..."
if systemctl is-active --quiet rsagent 2>/dev/null; then
    systemctl restart rsagent
    echo "rsagent 已重启"
else
    echo "rsagent 服务未运行，尝试启动 ..."
    systemctl start rsagent || {
        echo "错误: 无法启动 rsagent，请检查配置" >&2
        exit 1
    }
    echo "rsagent 已启动"
fi
systemctl status rsagent --no-pager 2>&1 | head -5
SCRIPT
chmod +x "$STAGING_DIR/scripts/restart.sh"

# --- uninstall.sh ---
cat > "$STAGING_DIR/scripts/uninstall.sh" << 'SCRIPT'
#!/usr/bin/env bash
# ============================================================================
# rsagent uninstall.sh — 默认生命周期脚本：卸载 rsagent
#
# 用法:
#   ./scripts/uninstall.sh [--purge]
#
# 选项:
#   --purge  同时删除配置、日志和数据目录
#
# 职责:
#   1. 停止 rsagent 服务
#   2. 删除 systemd 服务单元
#   3. 删除可执行文件
#   4. 可选清理配置和数据 (--purge)
# ============================================================================

set -euo pipefail

PURGE=false
if [[ "${1:-}" == "--purge" ]]; then
    PURGE=true
fi

# 1. 停止并禁用服务
echo "停止 rsagent 服务 ..."
systemctl stop rsagent 2>/dev/null || true
systemctl disable rsagent 2>/dev/null || true

# 2. 删除 systemd 单元
SYSTEMD_UNIT="/etc/systemd/system/rsagent.service"
if [[ -f "$SYSTEMD_UNIT" ]]; then
    echo "删除 systemd 单元 $SYSTEMD_UNIT ..."
    rm -f "$SYSTEMD_UNIT"
    systemctl daemon-reload
fi

# 3. 删除可执行文件
BIN_PATH="/usr/local/bin/rsagent"
if [[ -f "$BIN_PATH" ]]; then
    echo "删除 $BIN_PATH ..."
    rm -f "$BIN_PATH"
fi

# 4. 根据 --purge 决定是否删除配置和数据
if [[ "$PURGE" == true ]]; then
    CONFIG_DIR="/etc/rsagent"
    DATA_DIR="/var/lib/rsagent"
    LOG_DIR="/var/log/rsagent"

    [[ -d "$CONFIG_DIR" ]] && { echo "删除配置目录 $CONFIG_DIR ..."; rm -rf "$CONFIG_DIR"; }
    [[ -d "$DATA_DIR" ]]  && { echo "删除数据目录 $DATA_DIR ...";  rm -rf "$DATA_DIR"; }
    [[ -d "$LOG_DIR" ]]   && { echo "删除日志目录 $LOG_DIR ...";   rm -rf "$LOG_DIR";  }
else
    echo "保留配置 (/etc/rsagent) 和数据 (/var/lib/rsagent)"
    echo "如需完整清理请使用: $0 --purge"
fi

echo "rsagent 卸载完成"
SCRIPT
chmod +x "$STAGING_DIR/scripts/uninstall.sh"

echo "    已写入 3 个生命周期脚本"

# ============================================================================
# 步骤 5: 写入 conf/rsagent.example.toml
# ============================================================================
echo "[5/7] 写入默认配置示例..."

cat > "$STAGING_DIR/conf/rsagent.example.toml" << TOML
# rsagent 运行时配置示例
#
# 该配置文件由 AgentRuntimeConfig 结构体定义 (common/config/src/rsagent.rs)
# 启动方式: rsagent --config /path/to/rsagent.toml

# nodemanage 同步接口地址，rsagent 通过该 URL 与 nodemanage 通信。
nodemanage_sync_url = "http://127.0.0.1:3000/api/nm/v1/agents/sync"

# agent 标识符。设为 __AUTO_PROVISION__ 表示首次同步时由 nodemanage 自动分配。
agent_id = "__AUTO_PROVISION__"

# 节点标识符（可选）。首次同步后由 nodemanage 回填。
# node_id = "node-xxxxx"

# rsagent 数据目录，用于持久化身份标识、缓存等。
data_dir = "/var/lib/rsagent"

# 与 nodemanage 同步间隔，单位秒。默认 60。
sync_interval_secs = 60
TOML

echo "    已写入: conf/rsagent.example.toml"

# ============================================================================
# 步骤 6: 生成 manifest/version.json
# ============================================================================
echo "[6/7] 生成版本自述文件..."

GIT_COMMIT=""
if command -v git &>/dev/null && git -C "$PROJECT_ROOT" rev-parse --is-inside-work-tree &>/dev/null; then
    GIT_COMMIT="$(git -C "$PROJECT_ROOT" rev-parse HEAD 2>/dev/null || true)"
fi

BUILD_TIME="$(date -u +"%Y-%m-%dT%H:%M:%SZ")"

cat > "$STAGING_DIR/manifest/version.json" << JSON
{
  "name": "rsagent",
  "version": "$VERSION",
  "os_family": "$OS",
  "arch": "$ARCH",
  "build_time": "$BUILD_TIME",
  "git_commit": "$GIT_COMMIT",
  "included_scripts": [
    "install.sh",
    "restart.sh",
    "uninstall.sh"
  ]
}
JSON

echo "    已写入: manifest/version.json"

# ============================================================================
# 步骤 7: 打包并计算 checksum
# ============================================================================
echo "[7/7] 打包为 tar.gz ..."

mkdir -p "$OUTPUT_DIR"

cd "$(dirname "$STAGING_DIR")"
tar czf "$OUTPUT_FILE" "$(basename "$STAGING_DIR")"

cd "$OUTPUT_DIR"
sha256sum "$(basename "$OUTPUT_FILE")" > "$CHECKSUM_FILE"

echo ""
echo "============================================================================"
echo "  rsagent 安装包构建完成"
echo "============================================================================"
echo "  包文件:      $OUTPUT_FILE"
echo "  包大小:      $(du -h "$OUTPUT_FILE" | cut -f1)"
echo "  校验文件:    $CHECKSUM_FILE"
echo "  SHA256:      $(cut -d' ' -f1 "$CHECKSUM_FILE")"
echo "  版本:        $VERSION"
echo "  平台:        ${OS}/${ARCH}"
echo "  构建时间:    $BUILD_TIME"
echo "  Git Commit:  ${GIT_COMMIT:-N/A}"
echo "============================================================================"