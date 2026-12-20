#!/usr/bin/env bash
set -euo pipefail

# Runs src/ml/worker/<worker>/src/index.mjs in a local workerd instance so the
# exact production code path can be tested without npm or wrangler. The workerd
# binary is the standalone GitHub release (the npm 'workerd' package merely
# wraps it); it is downloaded with curl and pinned by SHA256, so the only
# trusted artifact is one Cloudflare binary.
#
# The environment a Worker needs is listed in <worker>/settings.sh, and what
# stands in for its Cloudflare-only bindings in <worker>/workerd.capnp.

WORKERS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$WORKERS_DIR/../../.." && pwd)"
LOCAL_DIR="$WORKERS_DIR/.local"
PORT="8787"
WORKER=""

WORKERD_VERSION="v1.20260710.1"
WORKERD_GZ_SHA256="4189eaeed663d09b81b41ea0555a7a9fb2ab92e09adf990a4353b4b306e97338"
WORKERD_BINARY_SHA256="801175112d8efcce94f03bd4fd71dcd47cadad9431dbd69edf604e8ff2560f83"

usage() {
    cat <<EOF
Usage: $0 <worker> [--port N]

Serves src/ml/worker/<worker>/src/index.mjs locally with workerd (foreground).

Options:
  --port N    HTTP port (default: $PORT)
  -h, --help  Show this help
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --port)    PORT="$2"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        -*) echo "unknown arg: $1" >&2; usage >&2; exit 2 ;;
        *)  WORKER="$1"; shift ;;
    esac
done

WORKER_DIR="$WORKERS_DIR/$WORKER"
if [[ -z "$WORKER" || ! -f "$WORKER_DIR/settings.sh" ]]; then
    echo "name a worker directory beside this script" >&2
    usage >&2
    exit 2
fi
# shellcheck disable=SC1091
source "$WORKER_DIR/settings.sh"

if [[ "$(uname -s)-$(uname -m)" != "Linux-x86_64" ]]; then
    echo "run_local.sh pins the linux-x86_64 workerd build; on other platforms" >&2
    echo "download the matching workerd-<os>-<arch>.gz from" >&2
    echo "  https://github.com/cloudflare/workerd/releases/tag/$WORKERD_VERSION" >&2
    echo "and set its sha256 pins in this script." >&2
    exit 1
fi

worker_export_local_env

ensure_workerd() {
    local binary="$LOCAL_DIR/workerd"
    if [[ -x "$binary" ]] \
        && [[ "$(sha256sum "$binary" | awk '{print $1}')" == "$WORKERD_BINARY_SHA256" ]]; then
        printf '%s' "$binary"
        return
    fi

    mkdir -p "$LOCAL_DIR"
    local url="https://github.com/cloudflare/workerd/releases/download/$WORKERD_VERSION/workerd-linux-64.gz"
    local archive="$LOCAL_DIR/workerd.gz"
    echo "[run_local] Downloading workerd $WORKERD_VERSION..." >&2
    curl -sSL --retry 3 -o "$archive" "$url"

    local gz_sha
    gz_sha="$(sha256sum "$archive" | awk '{print $1}')"
    if [[ "$gz_sha" != "$WORKERD_GZ_SHA256" ]]; then
        echo "[run_local] workerd archive sha256 mismatch:" >&2
        echo "  expected $WORKERD_GZ_SHA256" >&2
        echo "  got      $gz_sha" >&2
        rm -f "$archive"
        exit 1
    fi

    gunzip -kf "$archive"
    chmod +x "$binary"
    rm -f "$archive"

    local bin_sha
    bin_sha="$(sha256sum "$binary" | awk '{print $1}')"
    if [[ "$bin_sha" != "$WORKERD_BINARY_SHA256" ]]; then
        echo "[run_local] workerd binary sha256 mismatch after extract" >&2
        exit 1
    fi
    printf '%s' "$binary"
}

WORKERD_BIN="$(ensure_workerd)"

LOCAL_STATE_DIRECTORY="$LOCAL_DIR/state/$WORKER"
mkdir -p "$LOCAL_STATE_DIRECTORY"

LOCAL_CAPNP="$WORKER_DIR/.workerd.local.capnp"
sed -e "s/SOCKET_ADDRESS/127.0.0.1:$PORT/" -e "s|LOCAL_STATE_DIRECTORY|$LOCAL_STATE_DIRECTORY|" \
    "$WORKER_DIR/workerd.capnp" >"$LOCAL_CAPNP"
trap 'rm -f "$LOCAL_CAPNP"' EXIT

echo "[run_local] Serving $WORKER on http://127.0.0.1:$PORT (Ctrl-C to stop)"
cd "$WORKER_DIR"
exec "$WORKERD_BIN" serve "$LOCAL_CAPNP"
