use crate::asset::AssetStorage;
use crate::ecs::component::{
    AvatarSetupState, MaterialTextureState, ModelExpressionLibrary, WithSpringBone,
};
use crate::ecs::systems::avatar_hidden_mask_systems::restore_hidden_triangles;
use crate::ecs::systems::avatar_setup_systems::{
    find_active_avatar_setup, find_model_path, find_spring_bone_setup,
};
use crate::ecs::systems::find_mesh_morph;
use crate::ecs::systems::model_load_systems::{
    find_active_model_component, find_active_model_entity, model_sidecar_base,
};
use crate::ecs::systems::spring_bone_edit_systems::reset_spring_bone_state;
use crate::ecs::systems::spring_bone_systems::spring_space_for_entity;
use crate::ecs::systems::{find_active_skeleton, find_model_skeleton};
use crate::ecs::world::{Animator, Children, Entity, World};
use std::collections::BTreeMap;
use std::path::Path;
use thyllore_anim_core::Skeleton;
use thyllore_avatar_core::cloth_setup::SubmeshKey;
use thyllore_avatar_core::humanoid::BoneInput;
use thyllore_avatar_core::vrchat::{
    build_sidecar, count_viseme_channels, read_sidecar_json, sidecar_path, write_sidecar_json,
    AvatarSidecar, SidecarInput, SidecarSubmeshRole,
};
use thyllore_vulkan_core::resource::GraphicsResources;

/// The sidecar's role and attachment of a submesh the loaded model has; another submesh is ignored.
fn restore_submesh_role(state: &mut AvatarSetupState, role: &SidecarSubmeshRole) {
    let key = SubmeshKey {
        mesh: role.mesh.clone(),
        material: role.material.clone(),
    };
    let Some(assigned) = state.submesh_roles.get_mut(&key) else {
        return;
    };
    *assigned = role.role;
    match role.attachment {
        Some(attachment) => {
            state.submesh_attachments.insert(key, attachment);
        }
        None => {
            state.submesh_attachments.remove(&key);
        }
    }
}
use thyllore_avatar_core::vrchat::{
    build_sidecar_spring, rest_frames_from_globals, spring_setup_from_sidecar, BoneRestFrame,
    SidecarSpring,
};
use thyllore_model_core::MeshMorph;

/// Each bone's rest frame in the sidecar's model space, taken at the model's current scale.
pub(crate) fn current_rest_frames(
    world: &World,
    model_entity: Entity,
    skeleton: &Skeleton,
    bones: &[BoneInput],
) -> anyhow::Result<Vec<BoneRestFrame>> {
    let rest_globals = thyllore_anim_core::compute_pose_global_transforms(
        skeleton,
        &thyllore_anim_core::create_pose_from_rest(skeleton),
    );
    rest_frames_from_globals(
        &rest_globals,
        bones,
        spring_space_for_entity(world, model_entity).world_scale(),
    )
}

/// Restore the setup an earlier export wrote beside the model's file: submesh roles, the hidden skin
/// triangles and spring bones.
pub(crate) fn apply_avatar_sidecar(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    model_entity: Entity,
) {
    let path = sidecar_path(&model_sidecar_base(world, model_entity));
    if !path.exists() {
        return;
    }
    let sidecar = match read_sidecar_json(&path) {
        Ok(sidecar) => sidecar,
        Err(error) => {
            msg_warn!("Ignoring avatar sidecar {}: {}", path.display(), error);
            return;
        }
    };

    let Some(state) = world.get_component_mut::<AvatarSetupState>(model_entity) else {
        return;
    };
    for role in &sidecar.submesh_roles {
        restore_submesh_role(state, role);
    }
    let bones = state.bones.clone();
    restore_hidden_triangles(
        world,
        assets,
        graphics,
        model_entity,
        &sidecar.hidden_triangles,
    );

    let Some(skeleton) = find_model_skeleton(world, assets, model_entity) else {
        return;
    };
    let frames = match current_rest_frames(world, model_entity, skeleton, &bones) {
        Ok(frames) => frames,
        Err(error) => {
            msg_error!(
                "Avatar sidecar {}: spring bones not restored: {error:#}",
                path.display()
            );
            return;
        }
    };
    let spring_setup = spring_setup_from_sidecar(&sidecar.spring, &bones, &frames);

    let chain_count = spring_setup.chains.len();
    let collider_count = spring_setup.colliders.len();
    if chain_count > 0 || collider_count > 0 {
        if !world.has_component::<Animator>(model_entity) {
            msg_warn!("Avatar sidecar has spring bones but the model is not animated");
            return;
        }
        world.insert_component(model_entity, spring_setup);
        world.insert_component(model_entity, WithSpringBone);
        reset_spring_bone_state(world);
    }
    msg_info!(
        "Applied avatar sidecar {}: {} submesh roles, {} spring chains, {} colliders",
        path.display(),
        sidecar.submesh_roles.len(),
        chain_count,
        collider_count
    );
}

pub fn export_avatar_sidecar(world: &World, assets: &AssetStorage, graphics: &GraphicsResources) {
    let Some(model_path) = find_model_path(world) else {
        msg_error!("Cannot export avatar sidecar: no model loaded");
        return;
    };
    export_avatar_sidecar_beside(world, assets, graphics, Path::new(&model_path));
}

/// Write the sidecar next to `model_path`, the FBX the setup belongs to.
pub fn export_avatar_sidecar_beside(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    model_path: &Path,
) {
    let path = sidecar_path(model_path);
    let sidecar = match build_avatar_sidecar(world, assets, graphics) {
        Ok(sidecar) => sidecar,
        Err(error) => {
            msg_error!(
                "Failed to export avatar sidecar {}: {error:#}",
                path.display()
            );
            return;
        }
    };
    match write_sidecar_json(&path, &sidecar) {
        Ok(()) => msg_info!("Exported avatar sidecar to {}", path.display()),
        Err(error) => msg_error!(
            "Failed to export avatar sidecar {}: {}",
            path.display(),
            error
        ),
    }
}

fn build_avatar_sidecar(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> anyhow::Result<AvatarSidecar> {
    let model_entity = find_active_model_entity(world)
        .ok_or_else(|| anyhow::anyhow!("no model is being edited"))?;
    let state = find_active_avatar_setup(world)
        .ok_or_else(|| anyhow::anyhow!("the model has no avatar setup"))?;
    let default_library = ModelExpressionLibrary::default();
    let library_state =
        find_active_model_component::<ModelExpressionLibrary>(world).unwrap_or(&default_library);

    let expression_morph = find_expression_morph(world, assets, graphics);
    let channel_names: Vec<String> = expression_morph
        .map(|morph| {
            morph
                .channels
                .iter()
                .map(|channel| channel.name.clone())
                .collect()
        })
        .unwrap_or_default();
    let spring = match (
        find_spring_bone_setup(world),
        find_active_skeleton(world, assets),
    ) {
        (Some(setup), Some(skeleton)) => {
            let frames = current_rest_frames(world, model_entity, skeleton, &state.bones)?;
            build_sidecar_spring(setup, &state.bones, &frames)
        }
        _ => SidecarSpring::default(),
    };
    let materials: BTreeMap<String, String> =
        find_active_model_component::<MaterialTextureState>(world)
            .map(|textures| textures.slots.as_slice())
            .unwrap_or_default()
            .iter()
            .filter_map(|slot| {
                slot.texture
                    .as_ref()
                    .map(|texture| (slot.material.clone(), texture.clone()))
            })
            .collect();

    Ok(build_sidecar(SidecarInput {
        mapping: &state.mapping,
        bones: &state.bones,
        channel_names: &channel_names,
        expression_mesh_name: expression_morph.map(|morph| morph.source_mesh.as_str()),
        library: &library_state.library,
        spring: &spring,
        materials: &materials,
        stats: &state.stats,
        submesh_roles: &state.submesh_roles,
        submesh_attachments: &state.submesh_attachments,
        hidden_triangles: &state.hidden_triangles,
    }))
}

/// The mesh of the active model that carries the most expression channels.
pub(crate) fn find_expression_morph_entity(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> Option<Entity> {
    let model_entity = find_active_model_entity(world)?;

    world
        .get_component::<Children>(model_entity)?
        .0
        .iter()
        .filter_map(|&entity| {
            find_mesh_morph(world, entity, assets, graphics).map(|morph| (entity, morph))
        })
        .filter(|(_, morph)| !morph.channels.is_empty())
        .max_by_key(|(_, morph)| {
            let channel_names = morph.channel_names();
            (count_viseme_channels(&channel_names), channel_names.len())
        })
        .map(|(entity, _)| entity)
}

pub(crate) fn find_expression_morph<'a>(
    world: &World,
    assets: &AssetStorage,
    graphics: &'a GraphicsResources,
) -> Option<&'a MeshMorph> {
    let entity = find_expression_morph_entity(world, assets, graphics)?;
    find_mesh_morph(world, entity, assets, graphics)
}
