use pyo3::prelude::*;
use pythonize::depythonize;
use strum::VariantArray;
use thyllore_ml_api::python::{anyhow_to_pyerr, depythonize_error_to_pyerr, pythonize_value};

use crate::chain_display::{
    chain_bone_palette as chain_bone_palette_of, parse_attachment,
    root_attachments as root_attachments_of,
};
use crate::chain_gen_bridge::{
    ascii_folded_chain_renames as ascii_folded_chain_renames_of, chain_gen_params,
    chain_of_vertex_group as chain_of_vertex_group_of,
    generate_chains as generate_chains_from_request,
    legacy_chain_renames as legacy_chain_renames_of,
    membership_vertex_group as membership_vertex_group_of,
    submesh_chain_names as submesh_chain_names_of, GenerateChainsRequest, VERTEX_GROUP_NAMES,
};
use thyllore_avatar_core::cloth_setup::default_root_of_submesh;
use thyllore_avatar_core::cloth_setup::SubmeshRole;

#[derive(serde::Serialize)]
struct ChainRoleEntry {
    role: SubmeshRole,
    default_root: &'static str,
}

#[pyfunction]
pub(super) fn chain_roles(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    let entries: Vec<ChainRoleEntry> = SubmeshRole::VARIANTS
        .iter()
        .copied()
        .filter_map(|role| {
            let root = default_root_of_submesh(role)?;
            Some(ChainRoleEntry {
                role,
                default_root: root.unity_name(),
            })
        })
        .collect();
    pythonize_value(py, &entries)
}

/// The root attachments a submesh row can choose: `name` (the sidecar value), `label`,
/// `description` and `bone_palette` (the Blender bone color theme number of its chains).
#[pyfunction]
pub(super) fn root_attachments(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    let entries = root_attachments_of().map_err(anyhow_to_pyerr)?;
    pythonize_value(py, &entries)
}

/// The Blender bone color theme number of a chain generated with `attachment`; `None` is a chain
/// authored by hand.
#[pyfunction]
pub(super) fn chain_bone_palette(attachment: Option<&str>) -> PyResult<u8> {
    let attachment = attachment
        .map(parse_attachment)
        .transpose()
        .map_err(anyhow_to_pyerr)?;
    Ok(chain_bone_palette_of(attachment))
}

/// The vertex groups the addon writes beside the bone weights: `covered`; the membership groups are
/// spelled by `membership_vertex_group`.
#[pyfunction]
pub(super) fn vertex_group_names(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    pythonize_value(py, &VERTEX_GROUP_NAMES)
}

/// The vertex group that holds the vertices the user assigned to the chain.
#[pyfunction]
pub(super) fn membership_vertex_group(chain_name: &str) -> String {
    membership_vertex_group_of(chain_name)
}

/// The chain a membership group belongs to; `None` for any other vertex group.
#[pyfunction]
pub(super) fn chain_of_vertex_group(group_name: &str) -> Option<String> {
    chain_of_vertex_group_of(group_name).map(str::to_string)
}

/// The chain generation settings table: name, label, min, max, format, tooltip and default per row.
#[pyfunction]
pub(super) fn chain_gen_ui_params(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    pythonize_value(py, &chain_gen_params())
}

/// The names among `candidates` that belong to a chain generated on the submesh `target`
/// (`<mesh>/<material>`); the others name chains of other submeshes.
#[pyfunction]
pub(super) fn submesh_chain_names(target: &str, candidates: Vec<String>) -> PyResult<Vec<String>> {
    submesh_chain_names_of(target, &candidates).map_err(anyhow_to_pyerr)
}

/// `(old name, new name)` for the candidates that name a chain of the submesh `target` under the
/// legacy `<role>_<label>_<column>` scheme; renaming them keeps the chains a regenerate reads back.
#[pyfunction]
pub(super) fn legacy_chain_renames(
    target: &str,
    candidates: Vec<String>,
) -> PyResult<Vec<(String, String)>> {
    legacy_chain_renames_of(target, &candidates).map_err(anyhow_to_pyerr)
}

/// `(old name, new name)` for the candidates named for the submesh `target` before non-ASCII names got a
/// digest. Such a name (`_00`) can fit several submeshes: pass only chains known to belong to `target`.
#[pyfunction]
pub(super) fn ascii_folded_chain_renames(
    target: &str,
    candidates: Vec<String>,
) -> PyResult<Vec<(String, String)>> {
    ascii_folded_chain_renames_of(target, &candidates).map_err(anyhow_to_pyerr)
}

/// Positions, the root position and the skins are engine coordinates (Y-up, metres); `skins` are the
/// FitSkin dicts (positions, influences, triangles) and `root_bone` the index of the bone the chains hang
/// from; `target` is `<mesh>/<material>` and names the chains; `settings` maps setting names to values;
/// `tex_coords` is per-vertex UV, empty uses the φ-around-up method; `covered_vertices` are the garment
/// vertices the user marked as covered by the body, empty finds the rings the body supports instead;
/// `body_colliders` are the sidecar colliders in model axes relative to their bones' rest heads (bone
/// index, head, tail, radius), `humanoid_bones` maps Unity role names to bone indices and `bones` are
/// the bone specs; together they give the torso volume the garment can rest on. `given_chains` are the
/// chains the user assigned as `{name, vertices, joints?}` dicts (`joints` are the joint heads followed by the
/// chain tail); the chains named for this submesh replace the split. `root_role` is the Unity role name
/// the root was chosen by, when it was; a root given as a bone takes its role from `humanoid_bones`.
/// `attachment` is `"cap"` or `"ring"`; absent, it follows the root role.
#[pyfunction]
pub(super) fn generate_chains<'py>(
    py: Python<'py>,
    request: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let request: GenerateChainsRequest =
        depythonize(request).map_err(depythonize_error_to_pyerr)?;
    let output = py
        .detach(|| generate_chains_from_request(&request))
        .map_err(anyhow_to_pyerr)?;
    pythonize_value(py, &output)
}
