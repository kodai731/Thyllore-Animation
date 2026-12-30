use std::collections::BTreeMap;

use thyllore_avatar_core::cloth_setup::{
    find_hidden_triangle_indices, mask_mesh_from_skin, merge_mask_meshes,
};
use thyllore_avatar_core::cloth_setup::{HiddenMaskParams, MaskMesh};
use thyllore_avatar_core::cloth_setup::{SubmeshKey, SubmeshRole};
use thyllore_avatar_core::vrchat::SidecarHiddenTriangles;

use crate::asset::AssetStorage;
use crate::ecs::component::AvatarSetupState;
use crate::ecs::resource::{HiddenMaskEdit, MeshMasks};
use crate::ecs::systems::avatar_submesh_role_systems::{
    collect_model_submesh_meshes, skin_geometry_to_model,
};
use crate::ecs::systems::model_load_systems::find_active_model_with;
use crate::ecs::systems::note_edit;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::Skeleton;
use thyllore_vulkan_core::resource::GraphicsResources;
use thyllore_vulkan_core::resource::MeshBuffer;

pub fn compute_hidden_triangles(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    params: &HiddenMaskParams,
) {
    let Some(model_entity) = find_active_model_with::<AvatarSetupState>(world) else {
        msg_warn!("Cannot compute the hidden mask: no model is being edited");
        return;
    };
    let pairs = collect_model_submesh_meshes(world, assets, graphics, model_entity);
    let submesh_roles = world
        .get_component::<AvatarSetupState>(model_entity)
        .map(|state| state.submesh_roles.clone())
        .unwrap_or_default();
    let (skin_submeshes, garment_pairs) = {
        let filter_by_role = |role: SubmeshRole| -> Vec<(SubmeshKey, usize)> {
            pairs
                .iter()
                .filter(|(key, _)| submesh_roles.get(key) == Some(&role))
                .cloned()
                .collect()
        };
        (
            filter_by_role(SubmeshRole::Skin),
            filter_by_role(SubmeshRole::Garment),
        )
    };

    let hidden_triangles: BTreeMap<SubmeshKey, Vec<u32>> = if garment_pairs.is_empty() {
        msg_warn!("No Garment-role submeshes found — the hidden mask is cleared");
        BTreeMap::new()
    } else {
        let garments = build_garment_mask_mesh(&garment_pairs, assets, graphics);
        skin_submeshes
            .iter()
            .filter_map(|(key, mesh_index)| {
                let body = model_space_mask_mesh(key, &graphics.meshes[*mesh_index], assets)?;
                let hidden = find_hidden_triangle_indices(&body, &garments, params);
                Some((key.clone(), hidden))
            })
            .collect()
    };
    let total: usize = hidden_triangles.values().map(Vec::len).sum();

    let Some(state) = world.get_component_mut::<AvatarSetupState>(model_entity) else {
        return;
    };
    if state.hidden_triangles == hidden_triangles {
        msg_info!("The hidden mask is unchanged: {} hidden triangles", total);
        return;
    }

    let previously_hidden: Vec<SubmeshKey> = state.hidden_triangles.keys().cloned().collect();
    let newly_hidden: Vec<SubmeshKey> = hidden_triangles.keys().cloned().collect();
    let meshes_before = mask_targets(&pairs, &newly_hidden, &state.hidden_triangles);
    let meshes = mask_targets(&pairs, &previously_hidden, &hidden_triangles);
    state.hidden_triangles = hidden_triangles;

    msg_info!(
        "Computed {} hidden triangles across {} skin submeshes",
        total,
        skin_submeshes.len()
    );
    note_edit(
        world,
        HiddenMaskEdit::new(meshes_before, meshes.clone(), "Compute hidden mask"),
    );
    push_apply_hidden_triangles(world, meshes);
}

/// Every submesh this mask touches or the other mask touches, with its mask here; a submesh this mask
/// leaves out gets an empty one so its triangles come back.
fn mask_targets(
    pairs: &[(SubmeshKey, usize)],
    hidden_by_other_mask: &[SubmeshKey],
    hidden_triangles: &BTreeMap<SubmeshKey, Vec<u32>>,
) -> MeshMasks {
    pairs
        .iter()
        .filter(|(key, _)| hidden_by_other_mask.contains(key) || hidden_triangles.contains_key(key))
        .map(|(key, mesh_index)| {
            (
                *mesh_index,
                hidden_triangles.get(key).cloned().unwrap_or_default(),
            )
        })
        .collect()
}

fn push_apply_hidden_triangles(world: &mut World, meshes: MeshMasks) {
    if meshes.is_empty() {
        return;
    }
    world
        .resource_mut::<crate::ecs::resource::OutputQueue>()
        .push(crate::ecs::resource::OutputCommand::ApplyHiddenTriangles { meshes });
}

/// Restore the hidden triangles a sidecar saved: into the model's setup and onto its skin meshes.
pub fn restore_hidden_triangles(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    model_entity: Entity,
    saved: &[SidecarHiddenTriangles],
) {
    if saved.is_empty() {
        return;
    }
    let pairs = collect_model_submesh_meshes(world, assets, graphics, model_entity);

    let mut hidden_triangles: BTreeMap<SubmeshKey, Vec<u32>> = BTreeMap::new();
    let mut meshes: Vec<(usize, Vec<u32>)> = Vec::new();
    for entry in saved {
        let key = SubmeshKey {
            mesh: entry.mesh.clone(),
            material: entry.material.clone(),
        };
        let Some(&(_, mesh_index)) = pairs.iter().find(|(candidate, _)| *candidate == key) else {
            msg_warn!(
                "Avatar sidecar hides triangles of unknown submesh {}/{}",
                key.mesh,
                key.material
            );
            continue;
        };
        let triangle_count = (graphics.meshes[mesh_index].vertex_data.indices.len() / 3) as u32;
        if let Some(&out_of_range) = entry.triangles.iter().find(|&&t| t >= triangle_count) {
            msg_warn!(
                "Avatar sidecar hides triangle {} of {}/{}, which has {} triangles; mask ignored",
                out_of_range,
                key.mesh,
                key.material,
                triangle_count
            );
            continue;
        }
        meshes.push((mesh_index, entry.triangles.clone()));
        hidden_triangles.insert(key, entry.triangles.clone());
    }

    if let Some(state) = world.get_component_mut::<AvatarSetupState>(model_entity) {
        state.hidden_triangles = hidden_triangles;
    }
    push_apply_hidden_triangles(world, meshes);
}

/// The submesh in the model space shared by every skin of its skeleton, or none when it is not skinned.
fn model_space_mask_mesh(
    key: &SubmeshKey,
    mesh: &MeshBuffer,
    assets: &AssetStorage,
) -> Option<MaskMesh> {
    let Some(skin) = mesh.skin_data() else {
        msg_warn!(
            "{}/{} has no skin data — skipped by the hidden mask",
            key.mesh,
            key.material
        );
        return None;
    };
    let Some(skeleton) = assets.get_skeleton_by_skeleton_id(skin.skeleton_id) else {
        msg_warn!(
            "{}/{} is skinned to an unknown skeleton — skipped by the hidden mask",
            key.mesh,
            key.material
        );
        return None;
    };
    let geometry_to_model = skin_geometry_to_model(skeleton, skeleton_root_bone(skeleton));
    Some(mask_mesh_from_skin(
        skin,
        &mesh.vertex_data.indices,
        geometry_to_model,
    ))
}

fn skeleton_root_bone(skeleton: &Skeleton) -> usize {
    skeleton
        .bones
        .iter()
        .position(|bone| bone.parent_id.is_none())
        .unwrap_or(0)
}

fn build_garment_mask_mesh(
    garment_pairs: &[(SubmeshKey, usize)],
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> MaskMesh {
    let meshes: Vec<MaskMesh> = garment_pairs
        .iter()
        .filter_map(|(key, mesh_index)| {
            model_space_mask_mesh(key, &graphics.meshes[*mesh_index], assets)
        })
        .collect();
    merge_mask_meshes(&meshes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(mesh: &str) -> SubmeshKey {
        SubmeshKey {
            mesh: mesh.to_string(),
            material: "mat".to_string(),
        }
    }

    #[test]
    fn mask_targets_clear_submeshes_the_new_mask_leaves_out() {
        let pairs = vec![(key("body"), 0), (key("arm"), 1), (key("hair"), 2)];
        let previously_hidden = vec![key("body"), key("arm")];
        let hidden: BTreeMap<SubmeshKey, Vec<u32>> = [(key("body"), vec![3, 4])].into();

        let targets = mask_targets(&pairs, &previously_hidden, &hidden);

        assert_eq!(targets, vec![(0, vec![3, 4]), (1, Vec::new())]);
    }

    #[test]
    fn a_hidden_mask_edit_queues_the_masks_before_on_undo_and_the_applied_ones_on_redo() {
        use crate::ecs::resource::{OutputCommand, OutputQueue};
        use crate::ecs::SceneEdit;
        use thyllore_history_core::HistoryEntry;

        let mut world = World::new();
        world.insert_resource(OutputQueue::default());
        let mut assets = AssetStorage::default();
        let mut graphics = GraphicsResources::default();
        let before: MeshMasks = vec![(0, Vec::new())];
        let applied: MeshMasks = vec![(0, vec![3, 4])];
        let mut edit = HiddenMaskEdit::new(before.clone(), applied.clone(), "mask");

        let mut scene = SceneEdit::new(&mut world, &mut assets, &mut graphics);
        let is_applicable_without_the_mesh = edit.check(&scene).is_ok();
        edit.swap(&mut scene).expect("undo");
        edit.swap(&mut scene).expect("redo");

        let queued: Vec<MeshMasks> = world
            .resource_mut::<OutputQueue>()
            .take()
            .into_iter()
            .map(|command| match command {
                OutputCommand::ApplyHiddenTriangles { meshes } => meshes,
                other => panic!("unexpected output command {other:?}"),
            })
            .collect();
        assert!(!is_applicable_without_the_mesh);
        assert_eq!(queued, vec![before, applied]);
    }

    #[test]
    fn mask_targets_with_no_garment_clear_every_previous_mask() {
        let pairs = vec![(key("body"), 0), (key("arm"), 1)];
        let previously_hidden = vec![key("arm")];

        let targets = mask_targets(&pairs, &previously_hidden, &BTreeMap::new());

        assert_eq!(targets, vec![(1, Vec::new())]);
    }
}
