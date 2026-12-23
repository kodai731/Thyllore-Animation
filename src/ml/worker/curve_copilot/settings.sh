#!/usr/bin/env bash
# Sourced by ../deploy.sh and ../run_local.sh: what only this Worker needs.
# Callers set REPO_ROOT before sourcing.
#
# Deploy secrets:
#   THYLLORE_INGEST_TOKEN   shared bearer token baked into mode B addon builds
#   Ed25519 private key (PKCS8 DER, base64), via EITHER:
#     THYLLORE_FULL_TOKEN_PRIVATE_KEY_PKCS8_B64_FILE   path to the b64 file
#     THYLLORE_FULL_TOKEN_PRIVATE_KEY_PKCS8_B64         the b64 value itself
#   (scripts/gen_license_keypair.sh writes secrets/private_key_pkcs8.b64)
#
# Local run environment:
#   INGEST_TOKEN                            bearer token the local worker accepts
#   FULL_TOKEN_PRIVATE_KEY_PKCS8_B64[_FILE] signing key; must match the public key
#                                           baked into the wheel under test

WORKER_SECRETS_ENV_FILE=".config/curve_copilot_full.env"

resolve_private_key() {
    local default_key_file="$REPO_ROOT/secrets/private_key_pkcs8.b64"
    local key_file="${THYLLORE_FULL_TOKEN_PRIVATE_KEY_PKCS8_B64_FILE:-}"
    if [[ -z "$key_file" && -z "${THYLLORE_FULL_TOKEN_PRIVATE_KEY_PKCS8_B64:-}" && -f "$default_key_file" ]]; then
        key_file="$default_key_file"
    fi

    if [[ -n "$key_file" ]]; then
        if [[ ! -f "$key_file" ]]; then
            echo "private key file not found: $key_file" >&2
            exit 2
        fi
        tr -d '\r\n' <"$key_file"
        return
    fi
    if [[ -n "${THYLLORE_FULL_TOKEN_PRIVATE_KEY_PKCS8_B64:-}" ]]; then
        printf '%s' "$THYLLORE_FULL_TOKEN_PRIVATE_KEY_PKCS8_B64" | tr -d '\r\n'
        return
    fi
    echo "provide THYLLORE_FULL_TOKEN_PRIVATE_KEY_PKCS8_B64_FILE or THYLLORE_FULL_TOKEN_PRIVATE_KEY_PKCS8_B64" >&2
    exit 2
}

worker_secret_bindings() {
    if [[ -z "${THYLLORE_INGEST_TOKEN:-}" ]]; then
        echo "environment variable THYLLORE_INGEST_TOKEN is required" >&2
        exit 2
    fi
    local private_key
    private_key="$(resolve_private_key)" || exit 2

    jq -nc --arg ingest "$THYLLORE_INGEST_TOKEN" --arg privkey "$private_key" '[
        {type: "secret_text", name: "INGEST_TOKEN", text: $ingest},
        {type: "secret_text", name: "FULL_TOKEN_PRIVATE_KEY_PKCS8_B64", text: $privkey}
    ]'
}

# Workers that once shipped the retired mode C licensing still have the
# LicenseSeats Durable Object class registered (migration tag v1); removing
# the class requires an explicit deleted_classes migration. Mode C was
# never released, so the object holds no data and deletion is safe.
worker_retry_metadata() {
    jq -c '. + {migrations: {old_tag: "v1", new_tag: "v2", deleted_classes: ["LicenseSeats"]}}'
}

worker_print_next_steps() {
    local base_url="$1"
    echo "[deploy] Endpoints: POST /v1/feedback  /v1/message"
    echo "[deploy] Bake THYLLORE_FEEDBACK_ENDPOINT into mode B builds:"
    echo "           $base_url/v1/feedback"
}

worker_export_local_env() {
    if [[ -z "${INGEST_TOKEN:-}" ]]; then
        echo "INGEST_TOKEN is required" >&2
        exit 2
    fi
    if [[ -n "${FULL_TOKEN_PRIVATE_KEY_PKCS8_B64_FILE:-}" ]]; then
        FULL_TOKEN_PRIVATE_KEY_PKCS8_B64="$(tr -d '\r\n' <"$FULL_TOKEN_PRIVATE_KEY_PKCS8_B64_FILE")"
    fi
    if [[ -z "${FULL_TOKEN_PRIVATE_KEY_PKCS8_B64:-}" ]]; then
        echo "provide FULL_TOKEN_PRIVATE_KEY_PKCS8_B64_FILE or FULL_TOKEN_PRIVATE_KEY_PKCS8_B64" >&2
        exit 2
    fi
    export INGEST_TOKEN FULL_TOKEN_PRIVATE_KEY_PKCS8_B64
}
