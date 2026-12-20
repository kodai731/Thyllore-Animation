#!/usr/bin/env bash
# Shared helpers for the local npm-free e2e scripts (<worker>/test_local_e2e.sh).
# Sourced, not executed. Callers must set WORKERS_DIR and LOCAL_DIR.

E2E_WORKERD_PIDS=()

e2e_require_tools() {
    for tool in "$@"; do
        command -v "$tool" >/dev/null 2>&1 || { echo "required tool not found: $tool" >&2; exit 1; }
    done
}

e2e_stop_workers() {
    for pid in "${E2E_WORKERD_PIDS[@]}"; do
        kill "$pid" 2>/dev/null || true
    done
}

# Starts <worker> on <port> with the caller's environment and waits until it answers.
e2e_start_worker() {
    local worker="$1" port="$2"
    local log_file="$LOCAL_DIR/workerd_$worker.log"
    mkdir -p "$LOCAL_DIR"

    echo "[e2e] Starting local workerd for $worker on port $port..."
    bash "$WORKERS_DIR/run_local.sh" "$worker" --port "$port" >"$log_file" 2>&1 &
    E2E_WORKERD_PIDS+=($!)
    trap e2e_stop_workers EXIT

    for _ in $(seq 1 40); do
        if curl -sS -o /dev/null "http://127.0.0.1:$port/" 2>/dev/null; then
            return
        fi
        sleep 0.25
    done
    echo "[e2e] workerd did not become ready; see $log_file" >&2
    exit 1
}

E2E_FAILURES=0

e2e_status_of() {
    curl -sS -o /dev/null -w '%{http_code}' "$@"
}

e2e_check_status() {
    local label="$1" expected="$2" actual="$3"
    if [[ "$actual" == "$expected" ]]; then
        echo "  PASS  $label (HTTP $actual)"
    else
        echo "  FAIL  $label (expected $expected, got $actual)"
        E2E_FAILURES=$((E2E_FAILURES + 1))
    fi
}

e2e_finish() {
    if [[ $E2E_FAILURES -ne 0 ]]; then
        echo "[e2e] $E2E_FAILURES check(s) failed." >&2
        exit 1
    fi
    echo "[e2e] All local checks passed."
}
