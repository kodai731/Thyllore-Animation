#!/usr/bin/env bash
set -euo pipefail

# Deploys one of the Workers under src/ml/worker/ to Cloudflare using only
# curl + jq (no npm, no wrangler). Reads non-secret config from the Worker's
# wrangler.toml as the single source of truth; secrets come from the
# environment and are never printed or written to disk unencrypted. What only
# one Worker needs (its secrets, its env file) is in <worker>/settings.sh.
#
# Required environment (loaded automatically from the gitignored env file the
# Worker's settings.sh names when it exists, else from the caller's environment):
#   CF_API_TOKEN            Cloudflare API token (scopes: Workers Scripts:Edit,
#                           Workers R2 Storage:Edit, Account Settings:Read)
#   CF_ACCOUNT_ID           Cloudflare account id
#   the secrets listed in <worker>/settings.sh

WORKERS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$WORKERS_DIR/../../.." && pwd)"
API_BASE="https://api.cloudflare.com/client/v4"

WORKER=""
SKIP_BUCKET=0
DRY_RUN=0
ENVIRONMENT="prod"

list_workers() {
    local settings
    for settings in "$WORKERS_DIR"/*/settings.sh; do
        echo "  $(basename "$(dirname "$settings")")"
    done
}

usage() {
    cat <<EOF
Usage: $0 <worker> [options]

Deploys src/ml/worker/<worker>/src/index.mjs to Cloudflare via the REST API
(curl only). <worker> is a directory beside this script:
$(list_workers)

Options:
  --env prod|test  Target environment (default: prod). "test" appends a "-test"
                   suffix to both the worker name and the R2 bucket, keeping the
                   test data fully separate from production.
  --skip-bucket    Do not attempt to create the R2 bucket
  --dry-run        Build and validate everything but do not call the upload API
  -h, --help       Show this help
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --env)
            case "$2" in
                prod|test) ENVIRONMENT="$2" ;;
                *) echo "invalid env: $2 (expected prod or test)" >&2; exit 2 ;;
            esac
            shift 2
            ;;
        --skip-bucket) SKIP_BUCKET=1; shift ;;
        --dry-run)     DRY_RUN=1; shift ;;
        -h|--help)     usage; exit 0 ;;
        -*) echo "unknown arg: $1" >&2; usage >&2; exit 2 ;;
        *)
            if [[ -n "$WORKER" ]]; then
                echo "more than one worker given: $WORKER, $1" >&2
                exit 2
            fi
            WORKER="$1"
            shift
            ;;
    esac
done

WORKER_DIR="$WORKERS_DIR/$WORKER"
if [[ -z "$WORKER" || ! -f "$WORKER_DIR/settings.sh" ]]; then
    echo "name the worker to deploy:" >&2
    list_workers >&2
    exit 2
fi
WRANGLER_TOML="$WORKER_DIR/wrangler.toml"
# shellcheck disable=SC1091
source "$WORKER_DIR/settings.sh"

SECRETS_ENV_FILE="$REPO_ROOT/$WORKER_SECRETS_ENV_FILE"
if [[ -f "$SECRETS_ENV_FILE" ]]; then
    set -a
    # shellcheck disable=SC1090
    source "$SECRETS_ENV_FILE"
    set +a
    echo "[deploy] Loaded secrets from $WORKER_SECRETS_ENV_FILE"
fi

for tool in curl jq; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "required tool not found: $tool" >&2
        exit 1
    fi
done

require_env() {
    local name="$1"
    if [[ -z "${!name:-}" ]]; then
        echo "environment variable $name is required" >&2
        exit 2
    fi
}

require_env CF_API_TOKEN
require_env CF_ACCOUNT_ID
toml_scalar() {
    local key="$1"
    sed -n -E "s/^${key}[[:space:]]*=[[:space:]]*\"([^\"]*)\".*/\1/p" "$WRANGLER_TOML" | head -n1
}

toml_r2_field() {
    local field="$1"
    awk -F'"' -v field="$field" '
        /^\[\[r2_buckets\]\]/ { in_block = 1; next }
        /^\[/ { in_block = 0 }
        in_block && $0 ~ ("^" field "[[:space:]]*=") { print $2; exit }
    ' "$WRANGLER_TOML"
}

build_ratelimit_bindings() {
    awk '
        function emit() {
            if (name != "") {
                printf "%s{\"type\":\"ratelimit\",\"name\":\"%s\",\"namespace_id\":\"%s\",\"simple\":{\"limit\":%s,\"period\":%s}}", separator, name, namespace_id, limit, period
                separator = ","
            }
            name = ""
        }
        function value_of(line) {
            sub(/^[^=]*=[[:space:]]*/, "", line)
            gsub(/"|[[:space:]]+$/, "", line)
            return line
        }
        /^\[\[ratelimits\]\]/      { emit(); in_block = 1; next }
        /^\[ratelimits\.simple\]/  { next }
        /^\[/                       { in_block = 0 }
        in_block && /^name[[:space:]]*=/          { name = value_of($0) }
        in_block && /^namespace_id[[:space:]]*=/  { namespace_id = value_of($0) }
        in_block && /^limit[[:space:]]*=/         { limit = value_of($0) }
        in_block && /^period[[:space:]]*=/        { period = value_of($0) }
        BEGIN { printf "[" }
        END   { emit(); printf "]" }
    ' "$WRANGLER_TOML"
}

build_var_bindings() {
    local vars_array="[]"
    local in_vars=0 line key value
    while IFS= read -r line || [[ -n "$line" ]]; do
        case "$line" in
            '[vars]') in_vars=1; continue ;;
            '['*)     in_vars=0 ;;
        esac
        if [[ $in_vars -eq 1 && "$line" =~ ^([A-Za-z_][A-Za-z0-9_]*)[[:space:]]*=[[:space:]]*\"(.*)\"[[:space:]]*$ ]]; then
            key="${BASH_REMATCH[1]}"
            value="${BASH_REMATCH[2]}"
            vars_array="$(jq -c --arg n "$key" --arg t "$value" \
                '. + [{type: "plain_text", name: $n, text: $t}]' <<<"$vars_array")"
        fi
    done <"$WRANGLER_TOML"
    printf '%s' "$vars_array"
}

SCRIPT_NAME="$(toml_scalar name)"
COMPAT_DATE="$(toml_scalar compatibility_date)"
R2_BINDING="$(toml_r2_field binding)"
BUCKET_NAME="$(toml_r2_field bucket_name)"
MODULE_NAME="index.mjs"
SCRIPT_PATH="$WORKER_DIR/src/$MODULE_NAME"

for value in SCRIPT_NAME COMPAT_DATE R2_BINDING BUCKET_NAME; do
    if [[ -z "${!value}" ]]; then
        echo "failed to read $value from $WRANGLER_TOML" >&2
        exit 1
    fi
done
if [[ ! -f "$SCRIPT_PATH" ]]; then
    echo "worker module not found: $SCRIPT_PATH" >&2
    exit 1
fi

if [[ "$ENVIRONMENT" == "test" ]]; then
    SCRIPT_NAME="${SCRIPT_NAME}-test"
    BUCKET_NAME="${BUCKET_NAME}-test"
fi

cf_api() {
    local method="$1" path="$2" data="${3:-}"
    local args=(-sS -X "$method" "$API_BASE$path"
        -H "Authorization: Bearer $CF_API_TOKEN")
    if [[ -n "$data" ]]; then
        args+=(-H "Content-Type: application/json" --data "$data")
    fi
    curl "${args[@]}"
}

fail_on_api_error() {
    local response="$1" action="$2"
    if [[ "$(jq -r '.success' <<<"$response")" != "true" ]]; then
        echo "Cloudflare API error during $action:" >&2
        jq -r '.errors // [] | .[] | "  [\(.code)] \(.message)"' <<<"$response" >&2
        exit 1
    fi
}

echo "[deploy] Env: $ENVIRONMENT  worker: $SCRIPT_NAME  bucket: $BUCKET_NAME  compat: $COMPAT_DATE"

VAR_BINDINGS="$(build_var_bindings)"
RATELIMIT_BINDINGS="$(build_ratelimit_bindings)"
SECRET_BINDINGS="$(worker_secret_bindings)"
METADATA="$(jq -nc \
    --arg main "$MODULE_NAME" \
    --arg compat "$COMPAT_DATE" \
    --arg r2name "$R2_BINDING" \
    --arg bucket "$BUCKET_NAME" \
    --argjson vars "$VAR_BINDINGS" \
    --argjson ratelimits "$RATELIMIT_BINDINGS" \
    --argjson secrets "$SECRET_BINDINGS" \
    '{
        main_module: $main,
        compatibility_date: $compat,
        bindings: (
            [{type: "r2_bucket", name: $r2name, bucket_name: $bucket}]
            + $vars
            + $ratelimits
            + $secrets
        )
    }')"

echo "[deploy] Bindings (secret values hidden):"
jq -r '.bindings[] | if .type | startswith("secret") then "  \(.type)  \(.name)  <hidden>" else "  \(.type)  \(.name)  \(.bucket_name // .class_name // .text // (.simple | tojson))" end' <<<"$METADATA"

if [[ $DRY_RUN -eq 1 ]]; then
    echo "[deploy] --dry-run: config valid, no Cloudflare API calls made."
    exit 0
fi

echo "[deploy] Verifying API token..."
token_check="$(cf_api GET "/accounts/$CF_ACCOUNT_ID/tokens/verify")"
fail_on_api_error "$token_check" "token verification"

if [[ $SKIP_BUCKET -eq 0 ]]; then
    echo "[deploy] Ensuring R2 bucket '$BUCKET_NAME' exists..."
    bucket_response="$(cf_api POST "/accounts/$CF_ACCOUNT_ID/r2/buckets" \
        "$(jq -nc --arg name "$BUCKET_NAME" '{name: $name}')")"
    if [[ "$(jq -r '.success' <<<"$bucket_response")" != "true" ]]; then
        if jq -e '.errors // [] | any(.code == 10004)' <<<"$bucket_response" >/dev/null; then
            echo "[deploy] Bucket already exists, continuing."
        else
            fail_on_api_error "$bucket_response" "R2 bucket creation"
        fi
    else
        echo "[deploy] Bucket created."
    fi

    if [[ -n "${WORKER_R2_RETENTION_DAYS:-}" ]]; then
        echo "[deploy] Setting the bucket to delete objects after $WORKER_R2_RETENTION_DAYS days..."
        lifecycle_response="$(cf_api PUT "/accounts/$CF_ACCOUNT_ID/r2/buckets/$BUCKET_NAME/lifecycle" \
            "$(jq -nc --argjson seconds "$((WORKER_R2_RETENTION_DAYS * 86400))" '{rules: [{
                id: "retention",
                enabled: true,
                conditions: {prefix: ""},
                deleteObjectsTransition: {condition: {type: "Age", maxAge: $seconds}}
            }]}')")"
        fail_on_api_error "$lifecycle_response" "R2 lifecycle rule"
    fi
fi

upload_worker() {
    local metadata="$1" meta_file response
    meta_file="$(mktemp)"
    chmod 600 "$meta_file"
    printf '%s' "$metadata" >"$meta_file"
    response="$(curl -sS -X PUT \
        "$API_BASE/accounts/$CF_ACCOUNT_ID/workers/scripts/$SCRIPT_NAME" \
        -H "Authorization: Bearer $CF_API_TOKEN" \
        -F "metadata=@$meta_file;type=application/json" \
        -F "$MODULE_NAME=@$SCRIPT_PATH;filename=$MODULE_NAME;type=application/javascript+module")"
    rm -f "$meta_file"
    printf '%s' "$response"
}

echo "[deploy] Uploading worker script..."
upload_response="$(upload_worker "$METADATA")"
if [[ "$(jq -r '.success' <<<"$upload_response")" != "true" ]] && declare -F worker_retry_metadata >/dev/null; then
    echo "[deploy] Plain upload failed:" >&2
    jq -r '.errors // [] | .[] | "  [\(.code)] \(.message)"' <<<"$upload_response" >&2
    echo "[deploy] Retrying with the metadata this worker's settings.sh asks for..."
    upload_response="$(upload_worker "$(worker_retry_metadata <<<"$METADATA")")"
fi
fail_on_api_error "$upload_response" "worker upload"
echo "[deploy] Worker uploaded."

echo "[deploy] Enabling workers.dev route..."
subdomain_enable="$(cf_api POST \
    "/accounts/$CF_ACCOUNT_ID/workers/scripts/$SCRIPT_NAME/subdomain" \
    "$(jq -nc '{enabled: true}')")"
fail_on_api_error "$subdomain_enable" "workers.dev route enable"

account_subdomain="$(cf_api GET "/accounts/$CF_ACCOUNT_ID/workers/subdomain")"
fail_on_api_error "$account_subdomain" "account subdomain lookup"
SUBDOMAIN="$(jq -r '.result.subdomain' <<<"$account_subdomain")"

echo
echo "[deploy] Deployed: https://$SCRIPT_NAME.$SUBDOMAIN.workers.dev"
worker_print_next_steps "https://$SCRIPT_NAME.$SUBDOMAIN.workers.dev"
