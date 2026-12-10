#!/usr/bin/env bash
# =============================================================================
# dev-deploy.sh — 本地构建镜像并部署到 xy 测试环境
#
# 用法:
#   ./scripts/dev-deploy.sh --local      # 本地构建 + 直导 K3s + 部署（推荐，最快）
#   ./scripts/dev-deploy.sh              # 构建 + 推送 ghcr.io + 部署
#   ./scripts/dev-deploy.sh --build-only # 仅构建镜像（不部署）
#   ./scripts/dev-deploy.sh --deploy-only <tag>  # 仅部署指定 tag
#   ./scripts/dev-deploy.sh --rollback   # 回滚到上一个版本
#
# 两种部署模式:
#   --local 模式（推荐）:
#     docker build → docker save | k3s ctr import → helm upgrade
#     镜像直导 K3s 的 containerd，不走 registry，速度最快
#
#   默认模式:
#     docker build → docker push ghcr.io → helm upgrade
#     走 ghcr.io registry，适合跨节点部署
# =============================================================================

set -euo pipefail

# ---- 常量 ----
IMAGE_REPO="ghcr.io/abrance/rsde/xy"
NAMESPACE="xy"
RELEASE_NAME="rsde-apiserver"
HELM_CHART="./helm/rsde"
VALUES_FILE="./helm/rsde/values.yaml"

# ---- 颜色 ----
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
CYAN='\033[0;36m'
NC='\033[0m'

log()  { echo -e "${GREEN}[INFO]${NC}  $*"; }
warn() { echo -e "${YELLOW}[WARN]${NC}  $*"; }
err()  { echo -e "${RED}[ERROR]${NC} $*" >&2; }
step() { echo -e "${CYAN}[STEP]${NC}  $*"; }

# ---- 生成 dev tag ----
generate_dev_tag() {
    local branch
    branch=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo "unknown")
    branch=$(echo "$branch" | tr '/' '-')
    local sha
    sha=$(git rev-parse --short=7 HEAD 2>/dev/null || echo "nope")
    echo "dev-${branch}-${sha}"
}

# ---- 前置检查 ----
preflight() {
    local local_mode="${1:-false}"

    for cmd in docker helm kubectl git; do
        if ! command -v "$cmd" &>/dev/null; then
            err "缺少命令: $cmd"
            exit 1
        fi
    done

    if ! kubectl get namespace "$NAMESPACE" &>/dev/null; then
        err "命名空间 $NAMESPACE 不存在或 kubectl 未配置"
        exit 1
    fi

    if [[ "$local_mode" == "true" ]]; then
        if ! command -v k3s &>/dev/null; then
            err "本地模式需要 k3s 命令"
            exit 1
        fi
        if ! sudo k3s ctr -n k8s.io images ls -q &>/dev/null; then
            err "无法访问 K3s containerd，请检查 sudo 权限"
            exit 1
        fi
    fi
}

# ---- 构建镜像 ----
do_build() {
    local tag="$1"
    step "[1/3] 构建镜像: ${IMAGE_REPO}:${tag}"
    docker build -t "${IMAGE_REPO}:${tag}" -f Dockerfile .
    log "镜像构建完成"
}

# ---- 本地直导到 K3s containerd（不走 registry）----
do_local_import() {
    local tag="$1"
    local full_image="${IMAGE_REPO}:${tag}"
    step "[2/3] 直导镜像到 K3s containerd（跳过 registry）"
    docker save "$full_image" | sudo k3s ctr -n k8s.io images import -
    log "镜像已导入 K3s containerd: ${full_image}"

    # 验证导入
    if sudo k3s ctr -n k8s.io images ls -q | grep -q "$full_image"; then
        log "验证通过：镜像已在 K3s 中可见"
    else
        warn "镜像导入可能有问题，请检查 k3s ctr images ls"
    fi
}

# ---- 推送镜像到 ghcr.io ----
do_push() {
    local tag="$1"
    step "[2/3] 推送镜像到 ghcr.io: ${IMAGE_REPO}:${tag}"
    docker push "${IMAGE_REPO}:${tag}"
    log "镜像推送完成"
}

# ---- Helm 部署 ----
do_deploy() {
    local tag="$1"
    local pull_policy="${2:-Always}"
    step "[3/3] Helm 部署到 ${NAMESPACE}（tag: ${tag}, pullPolicy: ${pull_policy}）"

    helm upgrade "$RELEASE_NAME" "$HELM_CHART" \
        --namespace "$NAMESPACE" \
        --values "$VALUES_FILE" \
        --reuse-values \
        --set "image.tag=${tag}" \
        --set "image.pullPolicy=${pull_policy}" \
        --wait \
        --timeout 3m

    log "部署完成！"
    echo ""
    log "当前 Pod 状态:"
    kubectl get pods -n "$NAMESPACE" -l app.kubernetes.io/name=rsde-apiserver -o wide
    echo ""
    log "查看日志: kubectl logs -f -n $NAMESPACE -l app.kubernetes.io/name=rsde-apiserver"
    log "回滚命令: $0 --rollback"
}

# ---- 回滚 ----
do_rollback() {
    log "回滚 ${RELEASE_NAME}..."
    helm rollback "$RELEASE_NAME" -n "$NAMESPACE"
    log "回滚完成！"
    kubectl get pods -n "$NAMESPACE" -l app.kubernetes.io/name=rsde-apiserver -o wide
}

# ---- 帮助 ----
show_help() {
    cat <<'EOF'
用法:
  ./scripts/dev-deploy.sh --local          本地构建 + 直导 K3s + 部署（推荐，最快）
  ./scripts/dev-deploy.sh                  构建 + 推送 ghcr.io + 部署
  ./scripts/dev-deploy.sh --build-only     仅构建镜像（不部署）
  ./scripts/dev-deploy.sh --deploy-only TAG  仅部署指定 tag
  ./scripts/dev-deploy.sh --rollback       回滚到上一个版本
  ./scripts/dev-deploy.sh --tag TAG        使用指定 tag（可与其他选项组合）

选项:
  --local        使用 docker save | k3s ctr import 直导镜像，不走 registry
  --build-only   只构建 Docker 镜像，不推送不部署
  --deploy-only  只部署（推送已有镜像 + helm upgrade），需提供 tag
  --rollback     回滚 Helm release 到上一个版本
  --tag TAG      覆盖自动生成的 dev tag
  -h, --help     显示此帮助
EOF
}

# ---- 主流程 ----
main() {
    local mode="full"
    local local_mode="false"
    local custom_tag=""

    while [[ $# -gt 0 ]]; do
        case "$1" in
            --local)       local_mode="true";   shift ;;
            --build-only)  mode="build-only";   shift ;;
            --deploy-only) mode="deploy-only";  shift; custom_tag="${1:-}"; [[ -n "$custom_tag" ]] && shift ;;
            --rollback)    mode="rollback";     shift ;;
            --tag)         custom_tag="${2:-}"; shift 2 ;;
            -h|--help)     show_help; exit 0 ;;
            *) err "未知参数: $1"; show_help; exit 1 ;;
        esac
    done

    preflight "$local_mode"

    case "$mode" in
        full)
            local tag="${custom_tag:-$(generate_dev_tag)}"
            if [[ "$local_mode" == "true" ]]; then
                log "本地直导部署 | tag: ${tag}"
                do_build "$tag"
                do_local_import "$tag"
                do_deploy "$tag" "Never"
            else
                log "Registry 部署 | tag: ${tag}"
                do_build "$tag"
                do_push "$tag"
                do_deploy "$tag" "Always"
            fi
            ;;
        build-only)
            local tag="${custom_tag:-$(generate_dev_tag)}"
            log "仅构建 | tag: ${tag}"
            do_build "$tag"
            echo ""
            log "构建完成，后续可用以下命令部署:"
            echo "  Registry 模式: $0 --deploy-only ${tag}"
            echo "  本地直导模式:  $0 --local --deploy-only ${tag}"
            ;;
        deploy-only)
            if [[ -z "$custom_tag" ]]; then
                err "请指定 tag: $0 --deploy-only <tag>"
                exit 1
            fi
            if [[ "$local_mode" == "true" ]]; then
                do_local_import "$custom_tag"
                do_deploy "$custom_tag" "Never"
            else
                do_push "$custom_tag"
                do_deploy "$custom_tag" "Always"
            fi
            ;;
        rollback)
            do_rollback
            ;;
    esac
}

main "$@"
