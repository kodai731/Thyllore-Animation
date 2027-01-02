# Vendored Python Wheels

This directory holds the Python wheels bundled into the Blender extension ZIP.
The wheels themselves are **not committed** (large, OS-specific) and neither
is `HASHES.txt`. Run
`scripts/collect_wheels.ps1` (or `.sh`) to populate this directory locally
and in CI.

## What gets bundled

| Wheel | Purpose | Source |
|---|---|---|
| `thyllore_ml_core-0.0.1-cp310-abi3-{win_amd64,manylinux_2_*,macosx_*}.whl` | PyO3 wheel for Curve Copilot | `crates/thyllore-ml-core` via maturin |
| `thyllore_avatar_api-0.0.1-cp310-abi3-{win_amd64,manylinux_2_*,macosx_*}.whl` | PyO3 wheel for Avatar Setup | `crates/thyllore-avatar-api` via maturin |

Both wheels are `abi3`, so a single cp310 wheel covers Python 3.10+
(Blender 4.0 = 3.10, 4.2 = 3.11, future = 3.12).

## Reproducible collection

```bash
bash scripts/collect_wheels.sh
```

On Linux the wheels are linked with zig against glibc 2.28 (Blender's minimum),
so the platform tag is `manylinux_2_28` whatever the build host's glibc is.
Building a crate replaces its previous wheel, including one with another tag.
`build_blender_addon.sh/.ps1` accepts every `manylinux_2_*` form
(multi-pattern filter).

## Supply-chain integrity

The build trusts the `maturin build` output for both wheels.
`HASHES.txt` is emitted locally by `collect_wheels` for debugging, but it is
gitignored.

## ABI marker handshake

Both wheels export `__abi_marker__` (sourced from
`crates/thyllore-ml-api/src/abi_marker.rs::ABI_MARKER`). The build script verifies
that this value matches `EXPECTED_ABI_MARKER` in `blender_addon/__init__.py`
**before** producing a ZIP, so a wheel update without an addon update is
caught at build time rather than at user-facing register time.
