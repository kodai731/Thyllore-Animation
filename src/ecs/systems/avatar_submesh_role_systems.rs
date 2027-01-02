use thyllore_avatar_core::cloth_setup::{
    refresh_submesh_roles as refresh_roles_for_keys, SubmeshKey, SubmeshRole,
};

use glam::{Mat4, UVec4, Vec3, Vec4};

use crate::asset::{AssetStorage, MeshAsset};
use crate::ecs::component::{AvatarSetupState, ImportedModel};
use crate::ecs::resource::EntitySelection;
use crate::ecs::systems::avatar_setup_systems::compute_bone_global_transform;
use crate::ecs::systems::hierarchy_systems::{hierarchy_reveal_entity, hierarchy_select};
use crate::ecs::systems::model_load_systems::{
    find_active_model_component, find_active_model_component_mut, find_active_model_entity,
    model_mesh_assets,
};
use crate::ecs::world::{Entity, MeshRef, World};
use thyllore_anim_core::{Skeleton, SkeletonId, SkinData};
use thyllore_avatar_core::cloth_setup::{RootAttachment, SkinSurface};
use thyllore_model_core::BoneId;
use thyllore_vulkan_core::resource::{GraphicsResources, NodeData};

/// Maps a skin's geometry-space positions (`SkinData::base_positions`) into model space at the rest pose.
pub(crate) fn skin_geometry_to_model(skeleton: &Skeleton, bone: usize) -> Mat4 {
    compute_bone_global_transform(skeleton, bone) * skeleton.bones[bone].inverse_bind_pose
}

/// The submeshes of the model the editor works on, each with its slot in the graphics mesh list.
pub(crate) fn collect_active_submesh_meshes(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> Vec<(SubmeshKey, usize)> {
    find_active_model_entity(world)
        .map(|model_entity| collect_model_submesh_meshes(world, assets, graphics, model_entity))
        .unwrap_or_default()
}

pub(crate) fn collect_model_submesh_meshes(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    model_entity: Entity,
) -> Vec<(SubmeshKey, usize)> {
    let nodes = world
        .get_component::<ImportedModel>(model_entity)
        .map(|imported| imported.nodes.as_slice())
        .unwrap_or_default();

    collect_submesh_meshes(
        &model_mesh_assets(world, assets, model_entity),
        graphics,
        nodes,
    )
}

fn collect_submesh_meshes(
    mesh_assets: &[&MeshAsset],
    graphics: &GraphicsResources,
    nodes: &[NodeData],
) -> Vec<(SubmeshKey, usize)> {
    let mut pairs: Vec<(SubmeshKey, usize)> = mesh_assets
        .iter()
        .map(|mesh_asset| {
            let node_name = mesh_asset
                .node_index
                .and_then(|node_index| nodes.get(node_index))
                .map(|node| node.name.as_str());
            let material_name = find_material_name(graphics, mesh_asset.graphics_mesh_index);
            let key = build_submesh_key(mesh_asset, node_name, material_name);
            (key, mesh_asset.graphics_mesh_index)
        })
        .collect();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    pairs.dedup_by(|a, b| a.0 == b.0);
    pairs
}

fn find_material_name(graphics: &GraphicsResources, graphics_mesh_index: usize) -> Option<&str> {
    let material_id = graphics.mesh_material_ids.get(graphics_mesh_index)?;
    graphics
        .materials
        .get(*material_id)
        .map(|material| material.name.as_str())
}

fn build_submesh_key(
    mesh_asset: &MeshAsset,
    node_name: Option<&str>,
    material_name: Option<&str>,
) -> SubmeshKey {
    SubmeshKey {
        mesh: node_name.unwrap_or(&mesh_asset.name).to_string(),
        material: material_name.unwrap_or_default().to_string(),
    }
}

/// Keeps the roles of the submeshes that are still there and gives the new ones their default role.
pub fn refresh_submesh_roles(state: &mut AvatarSetupState, submeshes: &[(SubmeshKey, usize)]) {
    let keys: Vec<SubmeshKey> = submeshes.iter().map(|(key, _)| key.clone()).collect();
    state.submesh_roles = refresh_roles_for_keys(&state.submesh_roles, &keys);
    state
        .submesh_attachments
        .retain(|key, _| state.submesh_roles.contains_key(key));
}

pub fn set_submesh_role(world: &mut World, key: SubmeshKey, role: SubmeshRole) {
    let assigned = find_active_model_component_mut::<AvatarSetupState>(world)
        .and_then(|state| state.submesh_roles.get_mut(&key));
    let Some(assigned) = assigned else {
        log_warn!(
            "Cannot set submesh role for missing submesh ({}, {})",
            key.mesh,
            key.material
        );
        return;
    };
    *assigned = role;
}

pub fn set_submesh_attachment(
    world: &mut World,
    key: SubmeshKey,
    attachment: Option<RootAttachment>,
) {
    let state = find_active_model_component_mut::<AvatarSetupState>(world)
        .filter(|state| state.submesh_roles.contains_key(&key));
    let Some(state) = state else {
        log_warn!(
            "Cannot set submesh attachment for missing submesh ({}, {})",
            key.mesh,
            key.material
        );
        return;
    };
    match attachment {
        Some(a) => {
            state.submesh_attachments.insert(key, a);
        }
        None => {
            state.submesh_attachments.remove(&key);
        }
    }
}

/// The scene entity that renders the submesh, found through its mesh asset.
pub fn find_submesh_entity(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    key: &SubmeshKey,
) -> Option<Entity> {
    let (_, mesh_index) = collect_active_submesh_meshes(world, assets, graphics)
        .into_iter()
        .find(|(candidate, _)| candidate == key)?;
    let asset_id = assets
        .meshes
        .iter()
        .find(|(_, mesh_asset)| mesh_asset.graphics_mesh_index == mesh_index)
        .map(|(id, _)| *id)?;
    world
        .iter_components::<MeshRef>()
        .find(|(_, mesh_ref)| mesh_ref.mesh_asset_id == asset_id)
        .map(|(entity, _)| entity)
}

pub fn select_submesh_entity(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    key: &SubmeshKey,
) {
    let Some(entity) = find_submesh_entity(world, assets, graphics, key) else {
        log_warn!("No entity renders submesh ({}, {})", key.mesh, key.material);
        return;
    };
    hierarchy_select(&mut world.resource_mut::<EntitySelection>(), entity);
    hierarchy_reveal_entity(world, entity);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::HierarchyState;
    use crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test;

    fn submeshes_of_every_mesh(
        assets: &AssetStorage,
        graphics: &GraphicsResources,
    ) -> Vec<(SubmeshKey, usize)> {
        let mesh_assets: Vec<&MeshAsset> = assets.meshes.values().collect();
        collect_submesh_meshes(&mesh_assets, graphics, &[])
    }

    fn make_mesh_asset(name: &str) -> MeshAsset {
        MeshAsset {
            id: 0,
            name: name.to_string(),
            graphics_mesh_index: 0,
            object_index: 0,
            material_id: None,
            skeleton_id: None,
            node_index: None,
            render_to_gbuffer: true,
        }
    }

    fn key(mesh: &str, material: &str) -> SubmeshKey {
        SubmeshKey {
            mesh: mesh.to_string(),
            material: material.to_string(),
        }
    }

    #[test]
    fn test_build_submesh_key_uses_node_and_material_names() {
        let mesh_asset = make_mesh_asset("test_humanoid_01");

        let submesh_key = build_submesh_key(&mesh_asset, Some("Body"), Some("Skin"));

        assert_eq!(submesh_key, key("Body", "Skin"));
    }

    #[test]
    fn test_build_submesh_key_falls_back_to_mesh_asset_name_without_node() {
        let mesh_asset = make_mesh_asset("test_humanoid_01");

        let submesh_key = build_submesh_key(&mesh_asset, None, Some("Skin"));

        assert_eq!(submesh_key, key("test_humanoid_01", "Skin"));
    }

    #[test]
    fn test_build_submesh_key_leaves_material_empty_without_material() {
        let mesh_asset = make_mesh_asset("test_humanoid_01");

        let submesh_key = build_submesh_key(&mesh_asset, Some("Body"), None);

        assert_eq!(submesh_key, key("Body", ""));
    }

    #[test]
    fn test_build_submesh_key_without_node_and_material() {
        let mesh_asset = make_mesh_asset("test_humanoid_01");

        let submesh_key = build_submesh_key(&mesh_asset, None, None);

        assert_eq!(submesh_key, key("test_humanoid_01", ""));
    }

    #[test]
    fn select_submesh_entity_selects_and_reveals_the_mesh_entity() {
        let mut world = World::new();
        world.insert_resource(HierarchyState::default());
        world.insert_resource(EntitySelection::default());
        let mut assets = AssetStorage::new();
        let graphics = GraphicsResources::default();
        let asset_id = assets.add_mesh(make_mesh_asset("test_humanoid_01"));
        let parent = spawn_loaded_model_for_test(&mut world, "model.fbx");
        let entity = world
            .entity()
            .with_name("test_humanoid_01")
            .with_parent(parent)
            .with_mesh(asset_id, 0)
            .build();

        select_submesh_entity(&mut world, &assets, &graphics, &key("test_humanoid_01", ""));

        assert_eq!(
            world.resource::<EntitySelection>().selected_entity,
            Some(entity)
        );
        assert!(world.resource::<HierarchyState>().scroll_to_selected);
        assert_eq!(
            find_submesh_entity(&world, &assets, &graphics, &key("missing", "")),
            None
        );
    }

    #[test]
    fn test_refresh_submesh_roles_keeps_user_choice() {
        let mut assets = AssetStorage::default();
        assets.add_mesh(make_mesh_asset("Body"));
        assets.add_mesh(make_mesh_asset("Hair"));
        let graphics = GraphicsResources::default();
        let submeshes = submeshes_of_every_mesh(&assets, &graphics);
        let mut state = AvatarSetupState::default();
        refresh_submesh_roles(&mut state, &submeshes);

        state
            .submesh_roles
            .insert(key("Body", ""), SubmeshRole::Accessory);
        refresh_submesh_roles(&mut state, &submeshes);

        assert_eq!(state.submesh_roles.len(), 2);
        assert_eq!(
            state.submesh_roles[&key("Body", "")],
            SubmeshRole::Accessory
        );
    }

    #[test]
    fn test_refresh_submesh_roles_drops_attachments_of_missing_submeshes() {
        let mut assets = AssetStorage::default();
        assets.add_mesh(make_mesh_asset("Hair"));
        let graphics = GraphicsResources::default();
        let mut state = AvatarSetupState::default();
        state
            .submesh_attachments
            .insert(key("Hair", ""), RootAttachment::Ring);
        state
            .submesh_attachments
            .insert(key("OldSkirt", ""), RootAttachment::Ring);

        refresh_submesh_roles(&mut state, &submeshes_of_every_mesh(&assets, &graphics));

        assert_eq!(
            state
                .submesh_attachments
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            vec![key("Hair", "")]
        );
    }

    #[test]
    fn test_set_submesh_attachment_overrides_and_clears() {
        let mut world = World::new();
        let model_entity = spawn_loaded_model_for_test(&mut world, "model.fbx");
        let mut state = AvatarSetupState::default();
        let k = key("Body", "");
        state.submesh_roles.insert(k.clone(), SubmeshRole::Skin);
        world.insert_component(model_entity, state);
        let attachments = |world: &World| {
            world
                .get_component::<AvatarSetupState>(model_entity)
                .expect("avatar setup")
                .submesh_attachments
                .clone()
        };

        set_submesh_attachment(&mut world, k.clone(), Some(RootAttachment::Cap));
        assert_eq!(attachments(&world)[&k], RootAttachment::Cap);

        set_submesh_attachment(&mut world, k.clone(), None);
        assert!(!attachments(&world).contains_key(&k));

        let unknown = key("Missing", "");
        set_submesh_attachment(&mut world, unknown.clone(), Some(RootAttachment::Ring));
        assert!(!attachments(&world).contains_key(&unknown));
    }
}

/// The skin data of every mesh whose submesh role is skin: the body surface colliders and chains fit to.
fn skin_role_mesh_indices(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> Vec<usize> {
    let Some(state) = find_active_model_component::<AvatarSetupState>(world) else {
        return Vec::new();
    };
    let mut skin_meshes: Vec<usize> = collect_active_submesh_meshes(world, assets, graphics)
        .into_iter()
        .filter(|(key, _)| {
            state
                .submesh_roles
                .get(key)
                .is_some_and(|role| *role == SubmeshRole::Skin)
        })
        .map(|(_, mesh_index)| mesh_index)
        .collect();
    skin_meshes.sort_unstable();
    skin_meshes.dedup();
    skin_meshes
}

pub(crate) fn skin_role_skins<'a>(
    world: &World,
    assets: &AssetStorage,
    graphics: &'a GraphicsResources,
    skeleton_id: SkeletonId,
) -> Vec<&'a SkinData> {
    skin_role_mesh_indices(world, assets, graphics)
        .into_iter()
        .filter_map(|mesh_index| graphics.meshes[mesh_index].skin_data())
        .filter(|skin| skin.skeleton_id == skeleton_id)
        .collect()
}

fn influences_heaviest_first(indices: UVec4, weights: Vec4) -> Vec<(BoneId, f32)> {
    let mut influences: Vec<(BoneId, f32)> = [
        (indices.x, weights.x),
        (indices.y, weights.y),
        (indices.z, weights.z),
        (indices.w, weights.w),
    ]
    .into_iter()
    .filter(|(_, weight)| *weight > 0.0)
    .collect();
    influences.sort_by(|a, b| b.1.total_cmp(&a.1));
    influences
}

/// The skin role meshes of the skeleton as surfaces in model space, with their bone influences.
pub(crate) fn skin_role_surfaces(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
    geometry_to_model: Mat4,
) -> Vec<SkinSurface> {
    let to_model = |p: &Vec3| (geometry_to_model * p.extend(1.0)).truncate();
    skin_role_mesh_indices(world, assets, graphics)
        .into_iter()
        .map(|mesh_index| &graphics.meshes[mesh_index])
        .filter_map(|mesh| Some((mesh, mesh.skin_data()?)))
        .filter(|(_, skin)| skin.skeleton_id == skeleton_id)
        .map(|(mesh, skin)| SkinSurface {
            positions: skin.base_positions.iter().map(to_model).collect(),
            triangles: mesh
                .vertex_data
                .indices
                .chunks_exact(3)
                .map(|tri| [tri[0], tri[1], tri[2]])
                .collect(),
            influences: skin
                .bone_indices
                .iter()
                .zip(&skin.bone_weights)
                .map(|(indices, weights)| influences_heaviest_first(*indices, *weights))
                .collect(),
        })
        .collect()
}
