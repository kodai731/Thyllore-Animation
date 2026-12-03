use crate::asset::AssetStorage;
use crate::ecs::component::{SpringBoneSetup, WithSpringBone};
use crate::ecs::resource::{SpringBoneMode, SpringBoneState};
use crate::ecs::systems::find_skeleton_owner;
use crate::ecs::world::MeshRef;
use crate::ecs::world::{Animator, Entity, Parent, Transform, World};
use crate::hooks::model_load::LoadedModel;
use thyllore_anim_core::spring_bone::{
    chains_skinned_to, collect_affected_bone_ids, SpringChainId, SpringSpace,
};
use thyllore_anim_core::{BoneId, SkeletonId};
use thyllore_vulkan_core::resource::GraphicsResources;

pub fn is_spring_simulated_bone(world: &World, skeleton_id: SkeletonId, bone_id: BoneId) -> bool {
    let simulation_runs = world
        .get_resource::<SpringBoneState>()
        .is_some_and(|state| state.mode == SpringBoneMode::Realtime);
    if !simulation_runs {
        return false;
    }

    let Some(owner) = find_skeleton_owner(world, skeleton_id) else {
        return false;
    };
    if !world.has_component::<WithSpringBone>(owner) {
        return false;
    }

    world
        .get_component::<SpringBoneSetup>(owner)
        .is_some_and(|setup| collect_affected_bone_ids(setup).contains(&bone_id))
}

/// The uniform scale the entity's ancestry applies to its skeleton; a mirrored axis counts by its magnitude.
pub fn spring_space_for_entity(world: &World, entity: Entity) -> SpringSpace {
    let mut world_scale = 1.0;
    let mut current = Some(entity);
    while let Some(e) = current {
        if let Some(transform) = world.get_component::<Transform>(e) {
            let scale = transform.scale;
            world_scale *= (scale.x.abs() + scale.y.abs() + scale.z.abs()) / 3.0;
        }
        current = world.get_component::<Parent>(e).map(|p| p.0);
    }
    SpringSpace::from_world_scale(world_scale).unwrap_or(SpringSpace::IDENTITY)
}

/// The chains whose joints skin the mesh of `entity`; empty for an entity without a skinned mesh.
pub fn chains_skinned_to_entity(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    setup: &SpringBoneSetup,
    entity: Entity,
) -> Vec<SpringChainId> {
    let Some(mesh_ref) = world.get_component::<MeshRef>(entity) else {
        return Vec::new();
    };
    let Some(mesh_index) = assets
        .get_mesh(mesh_ref.mesh_asset_id)
        .map(|mesh| mesh.graphics_mesh_index)
    else {
        return Vec::new();
    };
    match graphics
        .meshes
        .get(mesh_index)
        .and_then(|mesh| mesh.skin_data())
    {
        Some(skin) => chains_skinned_to(setup, skin),
        None => Vec::new(),
    }
}

pub fn spring_bone_attach_loaded(world: &mut World, _assets: &AssetStorage, loaded: &LoadedModel) {
    let Some(setup) = loaded.load_result.spring_bone_setup.as_ref() else {
        return;
    };
    if !world.has_component::<Animator>(loaded.entity) {
        return;
    }

    world.insert_component(loaded.entity, setup.clone());
    world.insert_component(loaded.entity, WithSpringBone);

    log!(
        "Applied VRMC spring bones to entity {}: {} chains, {} colliders",
        loaded.entity,
        setup.chains.len(),
        setup.colliders.len()
    );
}

crate::model_load_hook!("spring_bone", Rig, spring_bone_attach_loaded);
