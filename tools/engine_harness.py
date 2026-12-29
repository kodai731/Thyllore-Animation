"""Engine launch helpers shared by the tools/ scripts (standard library only)."""

from __future__ import annotations

import os
import shlex
from pathlib import Path

DOOD_IMAGE = "thyllore-screenshot-harness:local"
DEFAULT_HOST_DISPLAY = ":0"
DEFAULT_HOST_XAUTHORITY = "/run/user/1000/gdm/Xauthority"


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def engine_env() -> dict[str, str]:
    env = dict(os.environ)
    candidates = sorted((repo_root() / "vendor" / "onnxruntime").glob("*/lib/libonnxruntime.so"))
    if candidates:
        env.setdefault("ORT_DYLIB_PATH", str(candidates[-1]))
    return env


def resolve_engine_override(override: str) -> Path:
    candidate = Path(override)
    if not candidate.is_absolute():
        candidate = repo_root() / candidate
    candidate = candidate.resolve()

    if not candidate.is_file():
        raise SystemExit(f"THYLLORE_ENGINE points at a missing file: {candidate}")
    if not os.access(candidate, os.X_OK):
        raise SystemExit(f"THYLLORE_ENGINE is not executable: {candidate}")
    return candidate


def engine_path() -> Path:
    override = os.environ.get("THYLLORE_ENGINE", "").strip()
    if override:
        return resolve_engine_override(override)

    for profile in ("release", "debug"):
        candidate = repo_root() / "target" / profile / "thyllore-animation"
        if candidate.is_file():
            return candidate
    raise SystemExit("engine not built: cargo build --bin thyllore-animation")


def linked_worktree_parent_root() -> str | None:
    git_link = repo_root() / ".git"
    if not git_link.is_file():
        return None

    for line in git_link.read_text(encoding="utf-8").splitlines():
        if not line.startswith("gitdir:"):
            continue
        gitdir = Path(line[len("gitdir:"):].strip())
        if not gitdir.is_absolute():
            gitdir = repo_root() / gitdir
        gitdir = gitdir.resolve()
        for ancestor in gitdir.parents:
            if ancestor.name == ".git":
                return str(ancestor.parent)
    return None


def host_display_arguments() -> list[str]:
    display = os.environ.get("DISPLAY") or DEFAULT_HOST_DISPLAY
    xauthority = os.environ.get("XAUTHORITY") or DEFAULT_HOST_XAUTHORITY
    return [
        "-v", "/tmp/.X11-unix:/tmp/.X11-unix",
        "-v", f"{xauthority}:/xauth:ro",
        "-e", "XAUTHORITY=/xauth", "-e", f"DISPLAY={display}",
    ]


def dood_wrap(command: list[str]) -> list[str]:
    root = str(repo_root())
    ort = "vendor/onnxruntime/onnxruntime-linux-x64-1.23.2/lib/libonnxruntime.so"
    inner = f"ORT_DYLIB_PATH={ort} " + shlex.join(command)

    mounts: list[str] = []
    parent_root = linked_worktree_parent_root()
    if parent_root is not None and parent_root != root:
        mounts += ["-v", f"{parent_root}:{parent_root}"]
    mounts += ["-v", f"{root}:{root}"]

    return [
        "docker", "run", "--rm", "--entrypoint", "bash", "--hostname", "kodai-computer",
        *mounts, *host_display_arguments(),
        "-e", "WINIT_X11_SCALE_FACTOR=1",
        "--device", "/dev/dri", "--group-add", "992", "-w", root,
        DOOD_IMAGE, "-c", inner,
    ]


def render_model_scene(model_file: Path) -> str:
    """A scene file holding one model entity that loads `model_file`."""
    return f"""(
    version: 10,
    entities: [
        (
            name: "{Path(model_file).stem}",
            components: {{
                "model_source": (
                    path: "{model_file}",
                ),
            }},
        ),
    ],
)
"""
