#!/usr/bin/env bash
set -euo pipefail

# Local, npm-free checks of the helm feedback ingest:
#
#   curl             -> local workerd (real index.mjs): 401 / 400 / 413 / 204 / 429
#   thyllore-ml-core -> local workerd: queued turns arrive and leave the queue
#   both Workers     -> the key of one does not open the other
#
# The R2 bucket and the rate limiter are stand-ins (see workerd.capnp); the real
# bindings and the bucket's retention are covered by ../deploy.sh helm --env test.

WORKER_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORKERS_DIR="$(cd "$WORKER_DIR/.." && pwd)"
REPO_ROOT="$(cd "$WORKERS_DIR/../../.." && pwd)"
LOCAL_DIR="$WORKERS_DIR/.local"
STORED_TURNS_DIR="$LOCAL_DIR/state/helm/turns"

HELM_PORT="8789"
CURVE_COPILOT_PORT="8790"
HELM_KEY="local-e2e-helm-key"
CURVE_COPILOT_KEY="local-e2e-curve-copilot-key"
HELM_URL="http://127.0.0.1:$HELM_PORT/v1/turns"

source "$WORKERS_DIR/lib_e2e.sh"
e2e_require_tools curl jq gzip cargo

rm -rf "$STORED_TURNS_DIR"
INGEST_TOKEN="$HELM_KEY" e2e_start_worker helm "$HELM_PORT"
INGEST_TOKEN="$CURVE_COPILOT_KEY" FULL_TOKEN_PRIVATE_KEY_PKCS8_B64="unused-by-these-checks" \
    e2e_start_worker curve_copilot "$CURVE_COPILOT_PORT"

input_turn() {
    jq -nc --arg utterance "$1" '{
        schema: "helm_feedback/v1", turn_id: "t", session_id: "s", seq: 0, day: 20261221,
        bundle: "b", engine_version: "0.0.1", settings: {mode: "read_only"}, submitter_id: "u",
        utterance: $utterance, decision: {kind: "unavailable"}, response: "none",
        result: "not_executed"
    }'
}

post_turns() {
    local key="$1"
    gzip -c | e2e_status_of -X POST "$HELM_URL" \
        -H "Authorization: Bearer $key" -H "Content-Encoding: gzip" --data-binary @-
}

count_stored_objects() {
    find "$STORED_TURNS_DIR" -name '*.jsonl' 2>/dev/null | wc -l
}

echo "[e2e] 1. Keys"
e2e_check_status "no key" 401 "$(input_turn play | gzip -c | e2e_status_of -X POST "$HELM_URL" --data-binary @-)"
e2e_check_status "the curve copilot key on the helm worker" 401 "$(input_turn play | post_turns "$CURVE_COPILOT_KEY")"
e2e_check_status "the helm key on the curve copilot worker" 401 "$(printf '' | gzip -c \
    | e2e_status_of -X POST "http://127.0.0.1:$CURVE_COPILOT_PORT/v1/feedback" \
        -H "Authorization: Bearer $HELM_KEY" -H "Content-Encoding: gzip" --data-binary @-)"

echo "[e2e] 2. Shape"
e2e_check_status "not gzip" 400 "$(input_turn play | e2e_status_of -X POST "$HELM_URL" \
    -H "Authorization: Bearer $HELM_KEY" --data-binary @-)"
e2e_check_status "not JSON" 400 "$(echo 'not json' | post_turns "$HELM_KEY")"
e2e_check_status "no turns" 400 "$(printf '' | post_turns "$HELM_KEY")"
e2e_check_status "another schema" 400 "$(input_turn play | jq -c '.schema = "curve_copilot_feedback/v1"' | post_turns "$HELM_KEY")"
e2e_check_status "a missing key" 400 "$(input_turn play | jq -c 'del(.submitter_id)' | post_turns "$HELM_KEY")"
e2e_check_status "an unknown kind" 400 "$(input_turn play | jq -c '.kind = "other"' | post_turns "$HELM_KEY")"
e2e_check_status "an utterance over the limit" 400 "$(input_turn "$(head -c 513 /dev/zero | tr '\0' a)" | post_turns "$HELM_KEY")"

echo "[e2e] 3. Size"
e2e_check_status "a body over the limit" 413 "$(head -c 70000 /dev/urandom | e2e_status_of -X POST "$HELM_URL" \
    -H "Authorization: Bearer $HELM_KEY" -H "Content-Encoding: gzip" --data-binary @-)"
e2e_check_status "a small body that expands over the limit" 413 "$(head -c 300000 /dev/zero | post_turns "$HELM_KEY")"
if [[ "$(count_stored_objects)" != "0" ]]; then
    echo "  FAIL  a refused batch was stored"
    E2E_FAILURES=$((E2E_FAILURES + 1))
fi

echo "[e2e] 4. Queued turns sent by thyllore-ml-core"
(
    cd "$REPO_ROOT"
    THYLLORE_HELM_E2E_ENDPOINT="http://127.0.0.1:$HELM_PORT" THYLLORE_HELM_E2E_INGEST_TOKEN="$HELM_KEY" \
        cargo test -p thyllore-ml-core --lib -- --ignored --exact \
        feedback::helm::sending::tests::queued_turns_reach_a_local_worker >"$LOCAL_DIR/helm_e2e_cargo.log" 2>&1
) || { echo "  FAIL  see $LOCAL_DIR/helm_e2e_cargo.log"; E2E_FAILURES=$((E2E_FAILURES + 1)); }

stored_object="$(find "$STORED_TURNS_DIR" -name '*.jsonl' | head -n1)"
if [[ "$(count_stored_objects)" == "1" ]] \
    && [[ "$stored_object" =~ /turns/[0-9]{8}/[0-9a-f-]{36}\.jsonl$ ]] \
    && jq -es 'length == 2 and all(.[]; .schema == "helm_feedback/v1" and (.submitter_id | length) > 0)' \
        "$stored_object" >/dev/null; then
    echo "  PASS  one object holds both turns with their submitter"
else
    echo "  FAIL  stored objects: $(count_stored_objects) under $STORED_TURNS_DIR"
    E2E_FAILURES=$((E2E_FAILURES + 1))
fi

echo "[e2e] 5. Frequency"
last_status=""
for _ in $(seq 1 12); do
    last_status="$(input_turn play | post_turns "$HELM_KEY")"
done
e2e_check_status "the request after the budget is spent" 429 "$last_status"

e2e_finish
