use glam::Vec3;
use thyllore_anim_core::{
    scale_animation_clip_translations, scale_editable_clip_translations, scale_spring_setup,
    ConstraintType,
};
use thyllore_file_format_core::fbx::scale_fbx_model;
use thyllore_math_core::scale_translation;
use thyllore_model_core::{
    scale_morph, scale_skeleton, scale_skin, scale_skin_palette, scale_vertex_positions,
};

use crate::asset::AssetStorage;
use crate::ecs::component::{ConstraintSet, ImportedFbx, ImportedModel, SpringBoneSetup};
use crate::ecs::resource::ClipLibrary;
use crate::ecs::systems::find_clip_scheduler;
use crate::ecs::systems::humanoid_rig_systems::find_model_rig;
use crate::ecs::systems::model_load_systems::find_active_model_entity;
use crate::ecs::systems::refresh_after_skeleton_edit;
use crate::ecs::systems::request_bake_scan;
use crate::ecs::systems::scale_pending_bone_edit_translations;
use crate::ecs::world::{Entity, MeshRef, Parent, Transform, World};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::{BoneId, SkeletonId};
use thyllore_vulkan_core::resource::GraphicsResources;

const UNIFORM_SCALE_TOLERANCE: f32 = 1e-4;

/// The one uniform factor an entity scale stands for, or why it cannot be baked.
pub fn uniform_scale_factor(scale: Vec3) -> anyhow::Result<f32> {
    let spread = (scale.x - scale.y).abs().max((scale.x - scale.z).abs());
    if spread > UNIFORM_SCALE_TOLERANCE * scale.x.abs().max(1.0) {
        anyhow::bail!(
            "scale must be uniform to bake into the model, got ({}, {}, {})",
            scale.x,
            scale.y,
            scale.z
        );
    }
    validate_scale_factor(scale.x)?;
    Ok(scale.x)
}

pub fn validate_scale_factor(factor: f32) -> anyhow::Result<()> {
    if !factor.is_finite() || factor <= 0.0 {
        anyhow::bail!("scale factor must be a positive finite number, got {factor}");
    }
    Ok(())
}

/// Bake `factor` into every length of the loaded model and reset the model roots' entity scale to 1;
/// returns the root scales as they were before the reset.
pub fn apply_model_scale(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    factor: f32,
) -> anyhow::Result<Vec<(Entity, Vec3)>> {
    validate_scale_factor(factor)?;
    if assets.meshes.is_empty() && assets.skeletons.is_empty() {
        anyhow::bail!("no model is loaded");
    }

    scale_assets(assets, factor);
    scale_graphics_meshes(graphics, factor);
    scale_world_data(world, factor);
    let previous_root_scales = model_root_scales(world);
    set_model_root_scales(
        world,
        previous_root_scales
            .iter()
            .map(|(root, _)| (*root, Vec3::new(1.0, 1.0, 1.0))),
    );

    request_bake_scan(world);
    let mut scaled_skeleton_ids: Vec<SkeletonId> = assets
        .skeletons
        .values()
        .map(|skeleton_asset| skeleton_asset.skeleton_id)
        .collect();
    scaled_skeleton_ids.sort_unstable();
    for skeleton_id in scaled_skeleton_ids {
        refresh_after_skeleton_edit(world, assets, graphics, skeleton_id);
    }
    Ok(previous_root_scales)
}

fn scale_assets(assets: &mut AssetStorage, factor: f32) {
    for skeleton_asset in assets.skeletons.values_mut() {
        scale_skeleton(&mut skeleton_asset.skeleton, factor);
    }
    for clip_asset in assets.animation_clips.values_mut() {
        scale_animation_clip_translations(&mut clip_asset.clip, factor);
    }
}

fn scale_graphics_meshes(graphics: &mut GraphicsResources, factor: f32) {
    for mesh in &mut graphics.meshes {
        scale_vertex_positions(&mut mesh.vertex_data.vertices, factor);
        scale_vertex_positions(&mut mesh.base_vertices, factor);
        if let Some(skin) = mesh.edit_skin_data() {
            scale_skin(skin, factor);
        }
        scale_skin_palette(mesh.edit_skin_palette(), factor);
        scale_morph(&mut mesh.morph, factor);
    }
}

fn scale_world_data(world: &mut World, factor: f32) {
    for (_, imported_fbx) in world.iter_components_mut::<ImportedFbx>() {
        scale_fbx_model(&mut imported_fbx.fbx_model, factor);
    }
    for (_, imported) in world.iter_components_mut::<ImportedModel>() {
        for node in &mut imported.nodes {
            node.local_transform = scale_translation(&node.local_transform, factor);
        }
    }
    scale_library_clips(world, factor);

    for (_, setup) in world.iter_components_mut::<SpringBoneSetup>() {
        scale_spring_setup(setup, factor);
    }
    for (_, constraint_set) in world.iter_components_mut::<ConstraintSet>() {
        for entry in &mut constraint_set.constraints {
            if let ConstraintType::Position(position) = &mut entry.constraint {
                position.offset *= factor;
            }
        }
    }

    scale_pending_bone_edit_translations(world, factor);
}

/// Humanoid tracks hold normalised values that do not depend on the model's size; every other bone is model space.
fn scale_library_clips(world: &World, factor: f32) {
    let Some(mut clip_library) = world.get_resource_mut::<ClipLibrary>() else {
        return;
    };

    let clip_ids: Vec<SourceClipId> = clip_library.all_clip_ids().copied().collect();
    for clip_id in clip_ids {
        let humanoid_bones = find_humanoid_bones_of_clip(world, &clip_library, clip_id);
        let Some(source) = clip_library.source_clips.get_mut(&clip_id) else {
            continue;
        };

        scale_editable_clip_translations(&mut source.editable_clip, factor, |bone| {
            !humanoid_bones.contains(&bone)
        });
    }
}

/// A clip's bone ids are those of the model that brought it, otherwise of the model that plays it.
fn find_humanoid_bones_of_clip(
    world: &World,
    clip_library: &ClipLibrary,
    clip_id: SourceClipId,
) -> Vec<BoneId> {
    let clip_model = clip_library
        .model_clip_owner(clip_id)
        .or_else(|| find_clip_scheduler(world, clip_id))
        .or_else(|| find_active_model_entity(world));

    clip_model
        .and_then(|model_entity| find_model_rig(world, model_entity))
        .map(|rig| rig.mapping.by_role.values().map(|&b| b as BoneId).collect())
        .unwrap_or_default()
}

/// Entities whose `Transform` scales the loaded meshes: the parents of the mesh entities.
pub fn model_root_entities(world: &World) -> Vec<Entity> {
    let mut roots: Vec<Entity> = world
        .iter_components::<MeshRef>()
        .filter_map(|(entity, _)| world.get_component::<Parent>(entity).map(|parent| parent.0))
        .collect();
    roots.sort_unstable();
    roots.dedup();
    roots
}

/// The entity scale an export has to bake first, or None when the model is already at scale 1.
/// Baking scales every loaded asset by one factor, so model roots of different scales are an error.
pub fn pending_entity_scale(world: &World) -> anyhow::Result<Option<f32>> {
    let mut shared: Option<f32> = None;
    for root in model_root_entities(world) {
        let Some(scale) = world
            .get_component::<Transform>(root)
            .map(|transform| transform.scale)
        else {
            continue;
        };
        let factor = uniform_scale_factor(scale)?;
        match shared {
            None => shared = Some(factor),
            Some(first) if is_same_scale(first, factor) => {}
            Some(first) => anyhow::bail!(
                "model roots have different scales ({first} and {factor}); set them to one scale before baking"
            ),
        }
    }
    Ok(shared.filter(|factor| !is_same_scale(*factor, 1.0)))
}

fn is_same_scale(a: f32, b: f32) -> bool {
    (a - b).abs() <= UNIFORM_SCALE_TOLERANCE * a.abs().max(b.abs()).max(1.0)
}

fn model_root_scales(world: &World) -> Vec<(Entity, Vec3)> {
    model_root_entities(world)
        .into_iter()
        .filter_map(|root| {
            let scale = world.get_component::<Transform>(root)?.scale;
            Some((root, scale))
        })
        .collect()
}

pub fn set_model_root_scales(world: &mut World, scales: impl IntoIterator<Item = (Entity, Vec3)>) {
    for (root, scale) in scales {
        if let Some(transform) = world.get_component_mut::<Transform>(root) {
            transform.scale = scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_scale_accepts_equal_components_and_rejects_the_rest() {
        assert_eq!(
            uniform_scale_factor(Vec3::new(0.01, 0.01, 0.01)).unwrap(),
            0.01
        );
        assert!(uniform_scale_factor(Vec3::new(1.0, 2.0, 1.0)).is_err());
        assert!(uniform_scale_factor(Vec3::new(0.0, 0.0, 0.0)).is_err());
        assert!(uniform_scale_factor(Vec3::new(-1.0, -1.0, -1.0)).is_err());
    }

    #[test]
    fn pending_entity_scale_reads_the_mesh_parent_and_ignores_scale_one() {
        let mut world = World::new();
        let root = world
            .entity()
            .with_name("model")
            .with_transform(Transform::default())
            .build();
        world
            .entity()
            .with_name("mesh")
            .with_parent(root)
            .with_mesh(0, 0)
            .build();

        assert_eq!(pending_entity_scale(&world).unwrap(), None);

        world.get_component_mut::<Transform>(root).unwrap().scale = Vec3::new(0.01, 0.01, 0.01);
        assert_eq!(pending_entity_scale(&world).unwrap(), Some(0.01));

        world.get_component_mut::<Transform>(root).unwrap().scale = Vec3::new(1.0, 2.0, 1.0);
        assert!(pending_entity_scale(&world).is_err());
    }

    #[test]
    fn pending_entity_scale_rejects_model_roots_of_different_scales() {
        let mut world = World::new();
        for (name, scale) in [("a", 1.0), ("b", 2.0)] {
            let root = world
                .entity()
                .with_name(name)
                .with_transform(Transform {
                    scale: Vec3::new(scale, scale, scale),
                    ..Default::default()
                })
                .build();
            world
                .entity()
                .with_name("mesh")
                .with_parent(root)
                .with_mesh(0, 0)
                .build();
        }

        assert!(pending_entity_scale(&world).is_err());
    }

    #[test]
    fn humanoid_tracks_keep_their_values_while_no_model_is_the_one_being_edited() {
        use crate::ecs::systems::humanoid_rig_systems::{
            copy_test_humanoid_fixture, sync_humanoid_rig, test_humanoid_world,
        };
        use crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test;
        use thyllore_anim_core::editable::{
            curve_add_keyframe, EditableAnimationClip, PropertyType, SourceClip,
        };

        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, assets) = test_humanoid_world(&fbx_path);
        sync_humanoid_rig(&mut world, &assets);
        let humanoid_model = find_active_model_entity(&world).expect("the fixture holds a model");
        let role_bones: Vec<BoneId> = find_model_rig(&world, humanoid_model)
            .expect("the fixture is a humanoid")
            .mapping
            .by_role
            .values()
            .map(|&bone| bone as BoneId)
            .collect();
        let humanoid_bone = role_bones[0];
        let model_space_bone = role_bones.iter().max().expect("a role bone") + 1;

        let clip_id: SourceClipId = 1;
        let mut clip = EditableAnimationClip::new(clip_id, "model clip".to_string());
        for bone_id in [humanoid_bone, model_space_bone] {
            let track = clip.add_track(bone_id, format!("bone {bone_id}"));
            curve_add_keyframe(track.get_curve_mut(PropertyType::TranslationX), 0.0, 1.0);
        }
        let mut library = ClipLibrary::new();
        library
            .source_clips
            .insert(clip_id, SourceClip::new(clip_id, clip));
        library.adopt_clip_of_model(clip_id, humanoid_model);
        world.insert_resource(library);

        spawn_loaded_model_for_test(&mut world, "prop.fbx");
        assert!(find_active_model_entity(&world).is_none());

        scale_library_clips(&world, 0.01);

        let library = world.resource::<ClipLibrary>();
        let clip = library.get(clip_id).expect("the clip stays in the library");
        let translation_x = |bone_id: BoneId| {
            clip.get_track(bone_id)
                .expect("the track stays")
                .translation_x
                .keyframes[0]
                .value
        };
        assert_eq!(translation_x(humanoid_bone), 1.0);
        assert_eq!(translation_x(model_space_bone), 0.01);
    }

    #[test]
    fn apply_without_a_model_is_an_error() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        let mut graphics = GraphicsResources::default();
        assert!(apply_model_scale(&mut world, &mut assets, &mut graphics, 2.0).is_err());
    }
}
