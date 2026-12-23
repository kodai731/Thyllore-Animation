#!/usr/bin/env bash
# Sourced by launch scripts. Exports where the engine sends helm feedback, read
# from the gitignored .config/helm_feedback.env. Only the two values the engine
# reads are exported, so deploy credentials kept in the same file stay out of
# the engine's environment. A value already in the environment wins.

export_helm_feedback_endpoint() {
    local env_file="$1/.config/helm_feedback.env"
    [[ -r "$env_file" ]] || return 0

    local name value
    for name in THYLLORE_HELM_FEEDBACK_ENDPOINT THYLLORE_HELM_INGEST_TOKEN; do
        [[ -n "${!name:-}" ]] && continue
        # shellcheck disable=SC1090
        value="$(source "$env_file" >/dev/null 2>&1; printf '%s' "${!name:-}")"
        if [[ -n "$value" ]]; then
            export "$name=$value"
        fi
    done
}
