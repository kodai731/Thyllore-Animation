#!/usr/bin/env bash
# Sourced by ../deploy.sh and ../run_local.sh: what only this Worker needs.
#
# Deploy secret:
#   THYLLORE_HELM_INGEST_TOKEN   bearer token the engine sends; it only lets a
#                                client write to this Worker
#
# Local run environment:
#   INGEST_TOKEN                 bearer token the local worker accepts

WORKER_SECRETS_ENV_FILE=".config/helm_feedback.env"
WORKER_R2_RETENTION_DAYS=90

worker_secret_bindings() {
    if [[ -z "${THYLLORE_HELM_INGEST_TOKEN:-}" ]]; then
        echo "environment variable THYLLORE_HELM_INGEST_TOKEN is required" >&2
        exit 2
    fi
    jq -nc --arg ingest "$THYLLORE_HELM_INGEST_TOKEN" \
        '[{type: "secret_text", name: "INGEST_TOKEN", text: $ingest}]'
}

worker_print_next_steps() {
    local base_url="$1"
    echo "[deploy] Endpoint: POST /v1/turns"
    echo "[deploy] Set THYLLORE_HELM_FEEDBACK_ENDPOINT in $WORKER_SECRETS_ENV_FILE to:"
    echo "           $base_url"
}

worker_export_local_env() {
    if [[ -z "${INGEST_TOKEN:-}" ]]; then
        echo "INGEST_TOKEN is required" >&2
        exit 2
    fi
    export INGEST_TOKEN
}
