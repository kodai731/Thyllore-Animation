#!/usr/bin/env bash
# Gives a directory a venv that has pip and keeps the packages of a venv that is already there.
# A distro python without ensurepip (Debian / Ubuntu without python3-venv) cannot seed pip, so uv
# seeds it when uv is installed.

ensure_python_venv_with_pip() {
    local host_python="$1"
    local venv_dir="$2"

    if [[ ! -x "$venv_dir/bin/python" ]]; then
        create_python_venv_with_pip "$host_python" "$venv_dir"
    elif ! "$venv_dir/bin/python" -m pip --version >/dev/null 2>&1; then
        seed_pip_into_venv "$venv_dir"
    fi
}

create_python_venv_with_pip() {
    local host_python="$1"
    local venv_dir="$2"

    if command -v uv >/dev/null 2>&1; then
        uv venv --seed --python "$host_python" "$venv_dir"
    else
        "$host_python" -m venv "$venv_dir"
    fi
}

seed_pip_into_venv() {
    local venv_dir="$1"

    if command -v uv >/dev/null 2>&1; then
        uv pip install --python "$venv_dir/bin/python" pip
    else
        "$venv_dir/bin/python" -m ensurepip --upgrade
    fi
}
