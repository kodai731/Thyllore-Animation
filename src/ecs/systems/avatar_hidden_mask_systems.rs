use std::collections::BTreeMap;

use thyllore_avatar_core::cloth_setup::{
    find_hidden_triangle_indices, mask_mesh_from_skin, merge_mask_meshes,
};
use thyllore_avatar_core::cloth_setup::{HiddenMaskParams, MaskMesh};
use thyllore_avatar_core::cloth_setup::{SubmeshKey, SubmeshRole};
use thyllore_avatar_core::vrchat::SidecarHiddenTriangles;

use crate::asset::AssetStorage;
use crate::ecs::component::AvatarSetupState;
use crate::ecs::systems::avatar_submesh_role_systems::{
    collect_model_submesh_meshes, skin_geometry_to_model,
};
use crate::ecs::systems::model_load_systems::{find_active_model_with, loaded_model_entities};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::Skeleton;
use thyllore_vulkan_core::resource::{GraphicsResources, MeshBuffer};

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

    state.hidden_triangles = hidden_triangles;

    msg_info!(
        "Computed {} hidden triangles across {} skin submeshes",
        total,
        skin_submeshes.len()
    );
}

/// The hidden triangles of mesh slots.
pub type MeshMasks = Vec<(usize, Vec<u32>)>;

/// The mesh slots whose index buffer is asked for the triangles the setup of their model hides, with
/// those triangles.
pub fn find_stale_hidden_masks(
    world: &World,
    assets: &AssetStorage,
    graphics: &mut GraphicsResources,
) -> MeshMasks {
    if !is_any_mask_followed(world, graphics) {
        return Vec::new();
    }

    loaded_model_entities(world)
        .into_iter()
        .flat_map(|model_entity| find_stale_model_masks(world, assets, graphics, model_entity))
        .collect()
}

fn is_any_mask_followed(world: &World, graphics: &GraphicsResources) -> bool {
    let is_hidden_by_a_setup = world
        .iter_components::<AvatarSetupState>()
        .any(|(_, state)| !state.hidden_triangles.is_empty());
    let is_held_by_an_index_buffer = graphics
        .meshes
        .iter()
        .any(|mesh| !mesh.hidden_triangles().is_empty() || mesh.hidden_mask.holds_refusal());

    is_hidden_by_a_setup || is_held_by_an_index_buffer
}

fn find_stale_model_masks(
    world: &World,
    assets: &AssetStorage,
    graphics: &mut GraphicsResources,
    model_entity: Entity,
) -> MeshMasks {
    let state = world.get_component::<AvatarSetupState>(model_entity);
    let no_triangles = Vec::new();

    collect_model_submesh_meshes(world, assets, graphics, model_entity)
        .into_iter()
        .filter_map(|(key, mesh_index)| {
            let hidden_by_setup = state
                .as_ref()
                .and_then(|state| state.hidden_triangles.get(&key))
                .unwrap_or(&no_triangles);
            let mesh = graphics.meshes.get_mut(mesh_index)?;

            mesh.hidden_mask
                .owes(hidden_by_setup)
                .then(|| (mesh_index, hidden_by_setup.clone()))
        })
        .collect()
}

/// Restore the hidden triangles a sidecar saved into the model's setup.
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
        hidden_triangles.insert(key, entry.triangles.clone());
    }

    if let Some(state) = world.get_component_mut::<AvatarSetupState>(model_entity) {
        state.hidden_triangles = hidden_triangles;
    }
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
    use crate::asset::MeshAsset;
    use crate::ecs::component::ModelSource;
    use crate::ecs::world::Children;

    const MESH_SLOT: usize = 0;
    const TAKEN_BY_DEVICE: Result<(), ()> = Ok(());

    struct MaskedModel {
        world: World,
        assets: AssetStorage,
        graphics: GraphicsResources,
        model_entity: Entity,
    }

    impl MaskedModel {
        fn new() -> Self {
            let mut world = World::new();
            let mut assets = AssetStorage::default();
            let mut graphics = GraphicsResources::default();
            graphics.meshes.push(MeshBuffer::default());
            graphics.mesh_material_ids.push(0);
            let mesh_asset_id = assets.add_mesh(MeshAsset {
                name: "body".to_string(),
                graphics_mesh_index: MESH_SLOT,
                ..MeshAsset::default()
            });
            let mesh_entity = world.entity().with_mesh(mesh_asset_id, 0).build();
            let model_entity = world.spawn();
            world.insert_component(model_entity, ModelSource::new("model.glb"));
            world.insert_component(model_entity, Children(vec![mesh_entity]));
            world.insert_component(model_entity, AvatarSetupState::default());

            Self {
                world,
                assets,
                graphics,
                model_entity,
            }
        }

        fn hide_in_setup(&mut self, triangles: &[u32]) {
            let (key, _) = collect_model_submesh_meshes(
                &self.world,
                &self.assets,
                &self.graphics,
                self.model_entity,
            )
            .remove(0);
            let state = self
                .world
                .get_component_mut::<AvatarSetupState>(self.model_entity)
                .expect("avatar setup");
            state.hidden_triangles = [(key, triangles.to_vec())].into();
        }

        fn stale_masks(&mut self) -> MeshMasks {
            find_stale_hidden_masks(&self.world, &self.assets, &mut self.graphics)
        }

        fn hide_in_index_buffer(&mut self, triangles: &[u32]) {
            self.graphics.meshes[MESH_SLOT]
                .hidden_mask
                .settle(triangles.to_vec(), &TAKEN_BY_DEVICE);
        }

        fn refuse_in_index_buffer(&mut self, triangles: &[u32]) {
            self.graphics.meshes[MESH_SLOT]
                .hidden_mask
                .refuse(triangles.to_vec());
        }
    }

    #[test]
    fn a_mesh_that_draws_triangles_its_setup_hides_is_stale() {
        let mut model = MaskedModel::new();

        model.hide_in_setup(&[3, 4]);

        assert_eq!(model.stale_masks(), [(MESH_SLOT, vec![3, 4])]);
    }

    #[test]
    fn a_mask_the_device_refused_is_stale_again_once_the_setup_hides_other_triangles() {
        let mut model = MaskedModel::new();
        model.hide_in_setup(&[3, 4]);
        model.refuse_in_index_buffer(&[3, 4]);
        let stale_after_the_refusal = model.stale_masks();

        model.hide_in_setup(&[5]);

        assert!(stale_after_the_refusal.is_empty());
        assert_eq!(model.stale_masks(), [(MESH_SLOT, vec![5])]);
    }

    #[test]
    fn a_refused_mask_is_stale_again_once_the_setup_returned_to_what_the_mesh_hides() {
        let mut model = MaskedModel::new();
        model.hide_in_setup(&[3, 4]);
        model.refuse_in_index_buffer(&[3, 4]);

        model.hide_in_setup(&[]);
        let stale_with_the_applied_mask = model.stale_masks();
        model.hide_in_setup(&[3, 4]);

        assert!(stale_with_the_applied_mask.is_empty());
        assert_eq!(model.stale_masks(), [(MESH_SLOT, vec![3, 4])]);
    }

    #[test]
    fn a_mesh_that_hides_what_its_setup_hides_is_current() {
        let mut model = MaskedModel::new();
        model.hide_in_setup(&[3, 4]);

        model.hide_in_index_buffer(&[3, 4]);

        assert!(model.stale_masks().is_empty());
    }

    #[test]
    fn a_mesh_that_hides_triangles_its_setup_no_longer_hides_gets_them_back() {
        let mut model = MaskedModel::new();
        model.hide_in_index_buffer(&[3, 4]);
        let stale_with_the_setup = model.stale_masks();

        model
            .world
            .remove_component::<AvatarSetupState>(model.model_entity);
        let stale_without_a_setup = model.stale_masks();

        assert_eq!(stale_with_the_setup, [(MESH_SLOT, Vec::new())]);
        assert_eq!(stale_without_a_setup, [(MESH_SLOT, Vec::new())]);
    }
}
