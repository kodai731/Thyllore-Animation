#!/usr/bin/env bash
set -euo pipefail

# End-to-end test of the production mode B path, entirely local and npm-free:
#
#   local workerd (real index.mjs)  --Ed25519 full_token-->  wheel verify
#
# Requires: curl, jq, gzip, and maturin (from .venv-collect-wheels) + python3.
# One Ed25519 keypair is shared between both sides: the wheel is built with the
# public key baked in, the local workerd signs full tokens with the private
# key — the exact chain production relies on.
#
# R2 is not bound locally (workerd's r2Bucket binding needs a simulator service),
# so R2 writes are out of scope here; they are covered by the
# -test bucket via deploy.sh --env test. Mode C (private) never contacts the
# worker, so there is no mode C e2e.

WORKER_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKERS_DIR="$(cd "$WORKER_DIR/.." && pwd)"
REPO_ROOT="$(cd "$WORKERS_DIR/../../.." && pwd)"
LOCAL_DIR="$WORKERS_DIR/.local"
PORT="8788"

MATURIN="$REPO_ROOT/.venv-collect-wheels/bin/maturin"
PRIV_PKCS8_FILE="$LOCAL_DIR/e2e_priv_pkcs8.b64"
PUB_RAW_FILE="$LOCAL_DIR/e2e_pub_raw.b64"

INGEST_TOKEN="local-e2e-ingest-token"
export INGEST_TOKEN

source "$WORKERS_DIR/lib_e2e.sh"
source "$REPO_ROOT/scripts/lib/python_venv.sh"

e2e_generate_keypair_if_missing() {
    if [[ -f "$PRIV_PKCS8_FILE" && -f "$PUB_RAW_FILE" ]]; then
        echo "[e2e] Reusing cached keypair in $LOCAL_DIR"
        return
    fi
    echo "[e2e] Generating Ed25519 keypair..."
    mkdir -p "$LOCAL_DIR"
    python3 - "$PRIV_PKCS8_FILE" "$PUB_RAW_FILE" <<'PY'
import base64
import sys
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

priv = Ed25519PrivateKey.generate()
pkcs8 = priv.private_bytes(
    encoding=serialization.Encoding.DER,
    format=serialization.PrivateFormat.PKCS8,
    encryption_algorithm=serialization.NoEncryption(),
)
pub_raw = priv.public_key().public_bytes(
    encoding=serialization.Encoding.Raw,
    format=serialization.PublicFormat.Raw,
)
open(sys.argv[1], "w").write(base64.b64encode(pkcs8).decode())
open(sys.argv[2], "w").write(base64.b64encode(pub_raw).decode())
PY
}

e2e_build_and_install_wheel() {
    local pub_b64 wheel
    pub_b64="$(cat "$PUB_RAW_FILE")"

    echo "[e2e] Building wheel with the E2E public key baked in..."
    rm -f "$LOCAL_DIR"/wheels/thyllore_ml_core-*.whl 2>/dev/null || true
    mkdir -p "$LOCAL_DIR/wheels"
    (
        cd "$REPO_ROOT/crates/thyllore-ml-core"
        THYLLORE_FULL_TOKEN_PUBKEY_B64="$pub_b64" \
            "$MATURIN" build --release --features python --out "$LOCAL_DIR/wheels" >/dev/null
    )

    if [[ ! -d "$LOCAL_DIR/venv" ]]; then
        echo "[e2e] Creating test venv..."
        create_python_venv_with_pip python3 "$LOCAL_DIR/venv"
        "$LOCAL_DIR/venv/bin/pip" install --quiet numpy
    fi
    wheel="$(ls "$LOCAL_DIR"/wheels/thyllore_ml_core-*.whl | head -n1)"
    "$LOCAL_DIR/venv/bin/pip" install --quiet --force-reinstall --no-deps "$wheel"
}

e2e_require_tools curl jq gzip
if [[ ! -x "$MATURIN" ]]; then
    echo "maturin not found at $MATURIN (run scripts/collect_wheels.sh once)" >&2
    exit 1
fi
e2e_generate_keypair_if_missing
e2e_build_and_install_wheel
FULL_TOKEN_PRIVATE_KEY_PKCS8_B64_FILE="$PRIV_PKCS8_FILE" e2e_start_worker curve_copilot "$PORT"

WORKER_URL="http://127.0.0.1:$PORT"

echo "[e2e] Running endpoint smoke checks (local, R2 paths skipped)..."
THYLLORE_INGEST_TOKEN="$INGEST_TOKEN" bash "$WORKER_DIR/smoke.sh" --skip-r2 "$WORKER_URL"

echo "[e2e] Obtaining a full token from the local worker..."
token="$(printf '' | gzip -c | curl -sS -X POST "$WORKER_URL/v1/feedback" \
    -H "Authorization: Bearer $INGEST_TOKEN" \
    -H "Content-Encoding: gzip" \
    -H "X-Schema-Version: curve_copilot_feedback/v1" \
    --data-binary @- | jq -r '.full_token')"
if [[ -z "$token" || "$token" == "null" ]]; then
    echo "[e2e] FAIL: local worker did not return a full token" >&2
    exit 1
fi

echo "[e2e] Verifying the worker-signed token keeps ctx64 in the wheel..."
"$LOCAL_DIR/venv/bin/python" - "$token" <<'PY'
import sys
import thyllore_ml_core as tml

token = sys.argv[1]
full_ctx = tml.effective_context_length(token)
degraded = tml.effective_context_length("garbage-token")
assert full_ctx == 64, f"expected ctx64 for worker token, got {full_ctx}"
assert degraded == 32, f"expected ctx32 for garbage token, got {degraded}"
print(f"[e2e] PASS: worker token -> ctx{full_ctx}, garbage -> ctx{degraded}")
PY

echo "[e2e] All local same-path checks passed."
