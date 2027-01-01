#!/usr/bin/env bash
# Creates a venv that has pip. A distro python without ensurepip (Debian / Ubuntu without
# python3-venv) cannot seed one with `-m venv`, so uv seeds it when uv is installed.

create_python_venv() {
    local host_python="$1"
    local venv_dir="$2"

    if command -v uv >/dev/null 2>&1; then
        uv venv --seed --clear --python "$host_python" "$venv_dir"
    else
        "$host_python" -m venv --clear "$venv_dir"
    fi
}
