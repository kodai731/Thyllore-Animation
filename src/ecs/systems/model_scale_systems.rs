use glam::Vec3;
use thyllore_anim_core::{scale_editable_clip_translations, scale_spring_setup, ConstraintType};
use thyllore_file_format_core::fbx::scale_fbx_model;
use thyllore_math_core::scale_translation;
use thyllore_model_core::{
    scale_morph, scale_skeleton, scale_skin, scale_skin_palette, scale_vertex_positions,
};

use crate::asset::AssetStorage;
use crate::ecs::component::{
    ConstraintSet, ImportedFbx, ImportedModel, ModelLengthScale, SpringBoneSetup,
};
use crate::ecs::resource::{ClipLibrary, ModelScaleEdit};
use crate::ecs::systems::humanoid_rig_systems::find_model_rig;
use crate::ecs::systems::model_load_systems::{
    find_active_model_entity, loaded_model_entities, model_mesh_indices,
};
use crate::ecs::systems::refresh_after_skeleton_edit;
use crate::ecs::systems::request_bake_scan;
use crate::ecs::systems::scale_pending_bone_edit_translations;
use crate::ecs::systems::spring_bone_bake_systems::find_clip_model;
use crate::ecs::systems::without_history;
use crate::ecs::world::{Entity, Transform, World};
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::{BoneId, SkeletonId};
use thyllore_history_core::HistoryEntry;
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

/// The clips a model's file brought and the one its spring bake wrote; a user clip keeps its own lengths.
pub fn collect_model_clip_ids(world: &World, model: Entity) -> Vec<SourceClipId> {
    let mut clip_ids: Vec<SourceClipId> = all_clip_ids(world)
        .into_iter()
        .filter(|clip_id| find_clip_model(world, *clip_id) == Some(model))
        .collect();
    clip_ids.sort_unstable();
    clip_ids
}

fn all_clip_ids(world: &World) -> Vec<SourceClipId> {
    world
        .get_resource::<ClipLibrary>()
        .map(|clip_library| clip_library.all_clip_ids().copied().collect())
        .unwrap_or_default()
}

pub fn model_scale_edit(world: &World, model: Entity, factor: f32) -> ModelScaleEdit {
    ModelScaleEdit {
        model,
        factor,
        clips: collect_model_clip_ids(world, model),
    }
}

/// The uniform factor `model`'s entity scale stands for; exactly 1 for a model at scale 1.
pub fn entity_scale_factor(world: &World, model: Entity) -> anyhow::Result<f32> {
    let Some(entity_scale) = world
        .get_component::<Transform>(model)
        .map(|transform| transform.scale)
    else {
        return Ok(1.0);
    };

    let factor = uniform_scale_factor(entity_scale)?;
    Ok(if is_same_scale(factor, 1.0) {
        1.0
    } else {
        factor
    })
}

fn is_same_scale(a: f32, b: f32) -> bool {
    (a - b).abs() <= UNIFORM_SCALE_TOLERANCE * a.abs().max(b.abs()).max(1.0)
}

/// The factor an FBX export multiplies the edited model's lengths by, since an FBX carries no entity transform.
pub fn exported_length_factor(world: &World) -> anyhow::Result<f32> {
    let Some(model) = find_active_model_entity(world) else {
        anyhow::bail!("select the model to export");
    };

    entity_scale_factor(world, model)
}

/// A clip of another model holds that model's bones and lengths, so the edited model never exports it.
pub fn is_clip_exportable_with_edited_model(world: &World, clip_id: SourceClipId) -> bool {
    let clip_model = find_clip_model(world, clip_id);

    clip_model.is_none() || clip_model == find_active_model_entity(world)
}

/// Bakes the edit's factor into the lengths of its model and clips; returns the entity scale it reset to 1.
pub fn apply_model_scale(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &ModelScaleEdit,
) -> anyhow::Result<Vec3> {
    without_history(world, |world| {
        bake_model_scale(world, assets, graphics, edit)
    })
}

fn bake_model_scale(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &ModelScaleEdit,
) -> anyhow::Result<Vec3> {
    validate_scale_factor(edit.factor)?;
    if !loaded_model_entities(world).contains(&edit.model) {
        anyhow::bail!("model entity {} is not loaded", edit.model);
    }

    scale_pending_bone_edit_translations(
        world,
        &model_skeleton_ids(world, edit.model),
        edit.factor,
    );
    scale_model_lengths(world, assets, graphics, edit);
    accumulate_length_scale(world, edit.model, edit.factor);

    Ok(replace_model_entity_scale(world, edit.model, Vec3::ONE))
}

/// A baked model scale: holds the edit that takes the model to the other side of the bake.
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct RecordedModelScale {
    edit_to_other: ModelScaleEdit,
    /// The model entity's scale on the other side of the bake.
    entity_scale: Vec3,
    description: &'static str,
}

impl RecordedModelScale {
    pub fn new(
        applied: &ModelScaleEdit,
        entity_scale_before: Vec3,
        description: &'static str,
    ) -> Self {
        Self {
            edit_to_other: applied.inverse(),
            entity_scale: entity_scale_before,
            description,
        }
    }

    pub fn model(&self) -> Entity {
        self.edit_to_other.model
    }
}

impl HistoryEntry<SceneEditFamily> for RecordedModelScale {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> anyhow::Result<()> {
        anyhow::ensure!(
            loaded_model_entities(scene.world).contains(&self.model()),
            "model entity {} is not loaded",
            self.model()
        );
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> anyhow::Result<()> {
        let entity_scale_before_swap = apply_model_scale(
            scene.world,
            scene.assets,
            scene.graphics,
            &self.edit_to_other,
        )?;
        set_model_entity_scale(scene.world, self.model(), self.entity_scale);

        self.entity_scale = entity_scale_before_swap;
        self.edit_to_other = self.edit_to_other.inverse();
        scene
            .gpu_work
            .stale_vertex_meshes
            .extend(model_mesh_indices(scene.world, scene.assets, self.model()));
        Ok(())
    }
}

/// Bakes the length scale a model entity holds into what its load just brought; returns whether it scaled.
/// A clip that stayed across the load already holds the scale, so only the clips of this load take it.
pub fn scale_loaded_model_lengths(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    model: Entity,
) -> bool {
    let Some(factor) = world
        .get_component::<ModelLengthScale>(model)
        .map(|length_scale| length_scale.factor)
    else {
        return false;
    };

    let edit = ModelScaleEdit {
        model,
        factor,
        clips: collect_brought_clip_ids(world, model),
    };
    scale_model_lengths(world, assets, graphics, &edit);
    true
}

fn collect_brought_clip_ids(world: &World, model: Entity) -> Vec<SourceClipId> {
    let Some(clip_library) = world.get_resource::<ClipLibrary>() else {
        return Vec::new();
    };

    let mut clip_ids: Vec<SourceClipId> = clip_library
        .all_clip_ids()
        .copied()
        .filter(|clip_id| clip_library.model_clip_owner(*clip_id) == Some(model))
        .collect();
    clip_ids.sort_unstable();
    clip_ids
}

fn scale_model_lengths(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &ModelScaleEdit,
) {
    let skeleton_ids = model_skeleton_ids(world, edit.model);

    scale_skeletons(assets, &skeleton_ids, edit.factor);
    scale_model_meshes(world, assets, graphics, edit);
    scale_model_components(world, edit);
    scale_clips(world, edit);

    request_bake_scan(world);
    for skeleton_id in skeleton_ids {
        refresh_after_skeleton_edit(world, assets, graphics, skeleton_id);
    }
}

fn accumulate_length_scale(world: &mut World, model: Entity, factor: f32) {
    let baked_factor = factor
        * world
            .get_component::<ModelLengthScale>(model)
            .map_or(1.0, |length_scale| length_scale.factor);

    if is_same_scale(baked_factor, 1.0) {
        world.remove_component::<ModelLengthScale>(model);
    } else {
        world.insert_component(
            model,
            ModelLengthScale {
                factor: baked_factor,
            },
        );
    }
}

fn model_skeleton_ids(world: &World, model: Entity) -> Vec<SkeletonId> {
    let mut skeleton_ids = world
        .get_component::<ImportedModel>(model)
        .map(|imported| imported.skeleton_ids.clone())
        .unwrap_or_default();
    skeleton_ids.sort_unstable();
    skeleton_ids
}

fn scale_skeletons(assets: &mut AssetStorage, skeleton_ids: &[SkeletonId], factor: f32) {
    let model_skeletons = assets
        .skeletons
        .values_mut()
        .filter(|skeleton_asset| skeleton_ids.contains(&skeleton_asset.skeleton_id));

    for skeleton_asset in model_skeletons {
        scale_skeleton(&mut skeleton_asset.skeleton, factor);
    }
}

fn scale_model_meshes(
    world: &World,
    assets: &AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &ModelScaleEdit,
) {
    for mesh_index in model_mesh_indices(world, assets, edit.model) {
        let Some(mesh) = graphics.meshes.get_mut(mesh_index) else {
            continue;
        };

        scale_vertex_positions(&mut mesh.vertex_data.vertices, edit.factor);
        scale_vertex_positions(&mut mesh.base_vertices, edit.factor);
        if let Some(skin) = mesh.edit_skin_data() {
            scale_skin(skin, edit.factor);
        }
        scale_skin_palette(mesh.edit_skin_palette(), edit.factor);
        scale_morph(&mut mesh.morph, edit.factor);
    }
}

fn scale_model_components(world: &mut World, edit: &ModelScaleEdit) {
    if let Some(imported_fbx) = world.get_component_mut::<ImportedFbx>(edit.model) {
        scale_fbx_model(&mut imported_fbx.fbx_model, edit.factor);
    }
    if let Some(imported) = world.get_component_mut::<ImportedModel>(edit.model) {
        for node in &mut imported.nodes {
            node.local_transform = scale_translation(&node.local_transform, edit.factor);
        }
    }
    if let Some(setup) = world.get_component_mut::<SpringBoneSetup>(edit.model) {
        scale_spring_setup(setup, edit.factor);
    }
    if let Some(constraint_set) = world.get_component_mut::<ConstraintSet>(edit.model) {
        scale_position_constraint_offsets(constraint_set, edit.factor);
    }
}

fn scale_position_constraint_offsets(constraint_set: &mut ConstraintSet, factor: f32) {
    for entry in &mut constraint_set.constraints {
        if let ConstraintType::Position(position) = &mut entry.constraint {
            position.offset *= factor;
        }
    }
}

/// Humanoid tracks hold normalised values that do not depend on the model's size; every other bone is model space.
fn scale_clips(world: &World, edit: &ModelScaleEdit) {
    let Some(mut clip_library) = world.get_resource_mut::<ClipLibrary>() else {
        return;
    };
    let humanoid_bones = humanoid_bones_of(world, edit.model);

    for clip_id in &edit.clips {
        let Some(clip) = clip_library.rebind_mut(*clip_id) else {
            continue;
        };

        scale_editable_clip_translations(clip, edit.factor, |bone| !humanoid_bones.contains(&bone));
    }
}

fn humanoid_bones_of(world: &World, model: Entity) -> Vec<BoneId> {
    find_model_rig(world, model)
        .map(|rig| rig.mapping.by_role.values().map(|&b| b as BoneId).collect())
        .unwrap_or_default()
}

fn set_model_entity_scale(world: &mut World, model: Entity, entity_scale: Vec3) {
    replace_model_entity_scale(world, model, entity_scale);
}

fn replace_model_entity_scale(world: &mut World, model: Entity, entity_scale: Vec3) -> Vec3 {
    world
        .get_component_mut::<Transform>(model)
        .map_or(Vec3::ONE, |transform| {
            std::mem::replace(&mut transform.scale, entity_scale)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::{MeshAsset, SkeletonAsset};
    use crate::ecs::component::{ClipSchedule, PendingTransformEdit, SpringBake, SpringBakeSource};
    use crate::ecs::resource::{EntitySelection, RunningSpringSimulation, SpringBoneState};
    use crate::ecs::systems::bone_entity_systems::spawn_skeleton_bones_for_test;
    use crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test;
    use crate::ecs::systems::{
        clip_library_register_and_activate, clip_library_sync_playable_assets,
        clip_schedule_add_instance, find_bone_entity,
    };
    use glam::Mat4;
    use thyllore_anim_core::editable::{curve_add_keyframe, EditableAnimationClip, PropertyType};
    use thyllore_anim_core::spring_bone::SpringSimulation;
    use thyllore_anim_core::Skeleton;
    use thyllore_exporter_core::fbx::{scale_fbx_export_copy, FbxExportCopy};
    use thyllore_model_core::Vertex;
    use thyllore_vulkan_core::resource::MeshBuffer;

    const ROOT_BONE: BoneId = 0;
    const LENGTH_BEFORE: f32 = 2.0;

    struct TestModel {
        entity: Entity,
        skeleton_id: SkeletonId,
        mesh_index: usize,
        brought_clip: SourceClipId,
    }

    struct TestScene {
        world: World,
        assets: AssetStorage,
        graphics: GraphicsResources,
    }

    impl TestScene {
        fn new() -> Self {
            let mut world = World::new();
            world.insert_resource(ClipLibrary::new());
            world.insert_resource(EntitySelection::default());

            Self {
                world,
                assets: AssetStorage::new(),
                graphics: GraphicsResources::default(),
            }
        }

        /// Returns the meshes the swap left to upload.
        fn swap(&mut self, recorded: &mut RecordedModelScale) -> Vec<usize> {
            let mut scene_edit =
                SceneEdit::new(&mut self.world, &mut self.assets, &mut self.graphics);
            recorded.check(&scene_edit).expect("the model is loaded");
            recorded.swap(&mut scene_edit).expect("the bake is taken");

            scene_edit.gpu_work.stale_vertex_meshes
        }

        fn spawn_model(&mut self, skeleton_id: SkeletonId, entity_scale: f32) -> TestModel {
            let entity = spawn_loaded_model_for_test(&mut self.world, "model.fbx");
            self.world.insert_component(
                entity,
                Transform {
                    scale: Vec3::splat(entity_scale),
                    ..Default::default()
                },
            );

            self.add_skeleton(entity, skeleton_id);
            let mesh_index = self.add_mesh(entity);
            let brought_clip = self.register_clip();
            self.world
                .resource_mut::<ClipLibrary>()
                .adopt_clip_of_model(brought_clip, entity);

            TestModel {
                entity,
                skeleton_id,
                mesh_index,
                brought_clip,
            }
        }

        fn add_skeleton(&mut self, model: Entity, skeleton_id: SkeletonId) {
            let mut skeleton = Skeleton::new("skeleton");
            skeleton.id = skeleton_id;
            let root_bone = skeleton.add_bone("root", None);
            skeleton
                .get_bone_mut(root_bone)
                .expect("the bone was just added")
                .local_transform = Mat4::from_translation(Vec3::X * LENGTH_BEFORE);
            self.assets.add_skeleton(SkeletonAsset {
                id: 0,
                skeleton_id,
                skeleton,
            });

            self.world.insert_component(
                model,
                ImportedModel {
                    skeleton_ids: vec![skeleton_id],
                    ..Default::default()
                },
            );
            spawn_skeleton_bones_for_test(&mut self.world, &self.assets, model, &[skeleton_id]);
            let bone_entity = find_bone_entity(&self.world, skeleton_id, ROOT_BONE)
                .expect("the bone entity was spawned");
            self.world.insert_component(
                bone_entity,
                PendingTransformEdit(Transform {
                    translation: Vec3::X * LENGTH_BEFORE,
                    ..Default::default()
                }),
            );
        }

        fn add_mesh(&mut self, model: Entity) -> usize {
            let mut mesh = MeshBuffer::default();
            mesh.vertex_data.vertices = vec![Vertex {
                pos: Vec3::X * LENGTH_BEFORE,
                ..Default::default()
            }];
            let mesh_index = self.graphics.meshes.len();
            self.graphics.meshes.push(mesh);

            let mesh_asset_id = self.assets.add_mesh(MeshAsset {
                graphics_mesh_index: mesh_index,
                ..Default::default()
            });
            self.world
                .entity()
                .with_name("mesh")
                .with_parent(model)
                .with_mesh(mesh_asset_id, 0)
                .build();
            mesh_index
        }

        fn register_clip(&mut self) -> SourceClipId {
            let mut clip = EditableAnimationClip::new(0, "clip".to_string());
            let track = clip.add_track(ROOT_BONE, "root".to_string());
            curve_add_keyframe(
                track.get_curve_mut(PropertyType::TranslationX),
                0.0,
                LENGTH_BEFORE,
            );

            clip_library_register_and_activate(
                &mut self.world.resource_mut::<ClipLibrary>(),
                &mut self.assets,
                clip,
            )
        }

        fn schedule_clips(&mut self, model: Entity, clip_ids: &[SourceClipId]) {
            let mut schedule = ClipSchedule::new();
            for clip_id in clip_ids {
                clip_schedule_add_instance(&mut schedule, *clip_id, 1.0);
            }
            self.world.insert_component(model, schedule);
        }

        fn select(&mut self, entity: Entity) {
            self.world.resource_mut::<EntitySelection>().selected_entity = Some(entity);
        }

        fn bake_entity_scale(&mut self, model: &TestModel) -> Vec3 {
            let factor =
                entity_scale_factor(&self.world, model.entity).expect("the scale is uniform");
            let edit = model_scale_edit(&self.world, model.entity, factor);

            let entity_scale_before =
                apply_model_scale(&mut self.world, &mut self.assets, &mut self.graphics, &edit)
                    .expect("the model is loaded");
            self.sync_playable_assets();
            entity_scale_before
        }

        fn sync_playable_assets(&mut self) {
            clip_library_sync_playable_assets(
                &mut self.world.resource_mut::<ClipLibrary>(),
                &mut self.assets,
            );
        }

        fn lengths_of(&self, model: &TestModel) -> ModelLengths {
            let bone_entity = find_bone_entity(&self.world, model.skeleton_id, ROOT_BONE)
                .expect("the bone keeps an entity");

            ModelLengths {
                entity_scale: self
                    .world
                    .get_component::<Transform>(model.entity)
                    .expect("the model has a transform")
                    .scale
                    .x,
                bone: self
                    .assets
                    .get_skeleton_by_skeleton_id(model.skeleton_id)
                    .and_then(|skeleton| skeleton.get_bone(ROOT_BONE))
                    .expect("the skeleton keeps its bone")
                    .local_transform
                    .w_axis
                    .x,
                vertex: self.graphics.meshes[model.mesh_index].vertex_data.vertices[0]
                    .pos
                    .x,
                pending_edit: self
                    .world
                    .get_component::<PendingTransformEdit>(bone_entity)
                    .expect("the bone keeps its pending edit")
                    .0
                    .translation
                    .x,
                clip_key: self.clip_key(model.brought_clip),
                playable_clip_key: self.playable_clip_key(model.brought_clip),
            }
        }

        fn clip_key(&self, clip_id: SourceClipId) -> f32 {
            self.world
                .resource::<ClipLibrary>()
                .get(clip_id)
                .and_then(|clip| clip.get_track(ROOT_BONE))
                .expect("the clip keeps its track")
                .translation_x
                .keyframes[0]
                .value
        }

        fn playable_clip_key(&self, clip_id: SourceClipId) -> f32 {
            let asset_id = self
                .world
                .resource::<ClipLibrary>()
                .get_asset_id_for_source(clip_id)
                .expect("the clip has a playable asset");

            self.assets.animation_clips[&asset_id].clip.channels[&ROOT_BONE].translation[0]
                .value
                .x
        }
    }

    #[derive(Debug, PartialEq)]
    struct ModelLengths {
        entity_scale: f32,
        bone: f32,
        vertex: f32,
        pending_edit: f32,
        clip_key: f32,
        playable_clip_key: f32,
    }

    impl ModelLengths {
        fn uniform(entity_scale: f32, length: f32) -> Self {
            Self {
                entity_scale,
                bone: length,
                vertex: length,
                pending_edit: length,
                clip_key: length,
                playable_clip_key: length,
            }
        }
    }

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
    fn entity_scale_factor_reads_the_model_entity_and_is_exactly_one_at_scale_one() {
        let mut scene = TestScene::new();
        let model = scene.spawn_model(0, 1.0).entity;

        assert_eq!(entity_scale_factor(&scene.world, model).unwrap(), 1.0);

        let mut set_entity_scale = |scale: Vec3| {
            scene
                .world
                .get_component_mut::<Transform>(model)
                .unwrap()
                .scale = scale;
            entity_scale_factor(&scene.world, model)
        };
        assert_eq!(set_entity_scale(Vec3::splat(0.01)).unwrap(), 0.01);
        assert_eq!(
            set_entity_scale(Vec3::splat(1.0 + UNIFORM_SCALE_TOLERANCE / 2.0)).unwrap(),
            1.0
        );
        assert!(set_entity_scale(Vec3::new(1.0, 2.0, 1.0)).is_err());
    }

    #[test]
    fn entity_scale_factor_of_a_model_ignores_the_scale_of_another_model() {
        let mut scene = TestScene::new();
        let unscaled = scene.spawn_model(0, 1.0).entity;
        let doubled = scene.spawn_model(1, 2.0).entity;

        assert_eq!(entity_scale_factor(&scene.world, unscaled).unwrap(), 1.0);
        assert_eq!(entity_scale_factor(&scene.world, doubled).unwrap(), 2.0);
    }

    #[test]
    fn baking_one_model_leaves_the_other_model_as_it_was() {
        let mut scene = TestScene::new();
        let baked = scene.spawn_model(0, 0.5);
        let other = scene.spawn_model(1, 3.0);

        let entity_scale_before = scene.bake_entity_scale(&baked);

        assert_eq!(entity_scale_before, Vec3::splat(0.5));
        assert_eq!(
            scene.lengths_of(&baked),
            ModelLengths::uniform(1.0, LENGTH_BEFORE * 0.5)
        );
        assert_eq!(
            scene.lengths_of(&other),
            ModelLengths::uniform(3.0, LENGTH_BEFORE)
        );
    }

    #[test]
    fn swapping_a_recorded_bake_takes_it_back_and_swapping_again_bakes_it_again() {
        let mut scene = TestScene::new();
        let baked = scene.spawn_model(0, 0.5);
        let other = scene.spawn_model(1, 3.0);
        let edit = model_scale_edit(&scene.world, baked.entity, 0.5);
        let entity_scale_before = apply_model_scale(
            &mut scene.world,
            &mut scene.assets,
            &mut scene.graphics,
            &edit,
        )
        .unwrap();
        let mut recorded = RecordedModelScale::new(&edit, entity_scale_before, "Apply model scale");

        let stale_meshes_of_undo = scene.swap(&mut recorded);
        scene.sync_playable_assets();
        let lengths_after_undo = scene.lengths_of(&baked);
        scene.swap(&mut recorded);
        scene.sync_playable_assets();

        assert_eq!(
            lengths_after_undo,
            ModelLengths::uniform(0.5, LENGTH_BEFORE)
        );
        assert_eq!(
            scene.lengths_of(&baked),
            ModelLengths::uniform(1.0, LENGTH_BEFORE * 0.5)
        );
        assert_eq!(
            scene.lengths_of(&other),
            ModelLengths::uniform(3.0, LENGTH_BEFORE)
        );
        assert_eq!(stale_meshes_of_undo, vec![baked.mesh_index]);
    }

    #[test]
    fn user_clip_a_model_plays_is_not_one_of_its_clips() {
        let mut scene = TestScene::new();
        let model = scene.spawn_model(0, 1.0);
        let other = scene.spawn_model(1, 1.0);
        let user_clip = scene.register_clip();
        scene.schedule_clips(model.entity, &[user_clip, other.brought_clip]);

        assert_eq!(
            collect_model_clip_ids(&scene.world, model.entity),
            vec![model.brought_clip]
        );
    }

    #[test]
    fn bake_leaves_a_user_clip_the_model_plays_in_its_own_lengths() {
        let mut scene = TestScene::new();
        let baked = scene.spawn_model(0, 0.5);
        let user_clip = scene.register_clip();
        scene.schedule_clips(baked.entity, &[baked.brought_clip, user_clip]);

        scene.bake_entity_scale(&baked);

        assert_eq!(scene.clip_key(baked.brought_clip), LENGTH_BEFORE * 0.5);
        assert_eq!(scene.clip_key(user_clip), LENGTH_BEFORE);
    }

    #[test]
    fn spring_baked_clip_is_a_clip_of_its_model_whichever_model_plays_it() {
        let mut scene = TestScene::new();
        let baked_model = scene.spawn_model(0, 1.0);
        let other = scene.spawn_model(1, 1.0);
        let baked_clip = scene.register_clip();
        scene.world.insert_component(
            baked_model.entity,
            SpringBake {
                baked_clip_id: baked_clip,
                source: SpringBakeSource::Clip(baked_model.brought_clip),
                baked_bone_ids: vec![ROOT_BONE],
            },
        );

        assert_eq!(
            collect_model_clip_ids(&scene.world, baked_model.entity),
            vec![baked_model.brought_clip, baked_clip]
        );

        scene.schedule_clips(other.entity, &[baked_clip]);
        assert_eq!(
            collect_model_clip_ids(&scene.world, other.entity),
            vec![other.brought_clip]
        );
    }

    fn held_length_scale(scene: &TestScene, model: &TestModel) -> Option<f32> {
        scene
            .world
            .get_component::<ModelLengthScale>(model.entity)
            .map(|length_scale| length_scale.factor)
    }

    #[test]
    fn model_entity_holds_the_factor_its_bakes_add_up_to_and_none_once_they_are_taken_back() {
        let mut scene = TestScene::new();
        let baked = scene.spawn_model(0, 0.5);
        let edit = model_scale_edit(&scene.world, baked.entity, 0.5);
        let mut apply = |edit: &ModelScaleEdit| {
            apply_model_scale(
                &mut scene.world,
                &mut scene.assets,
                &mut scene.graphics,
                edit,
            )
            .expect("the model is loaded");
            held_length_scale(&scene, &baked)
        };

        assert_eq!(apply(&edit), Some(0.5));
        assert_eq!(apply(&edit), Some(0.25));
        assert_eq!(apply(&edit.inverse()), Some(0.5));
        assert_eq!(apply(&edit.inverse()), None);
    }

    #[test]
    fn loaded_model_takes_the_scale_its_entity_holds_and_a_clip_that_stayed_keeps_its_lengths() {
        let mut scene = TestScene::new();
        let reloaded = scene.spawn_model(0, 1.0);
        let other = scene.spawn_model(1, 1.0);
        let stayed_baked_clip = scene.register_clip();
        scene.world.insert_component(
            reloaded.entity,
            SpringBake {
                baked_clip_id: stayed_baked_clip,
                source: SpringBakeSource::Clip(reloaded.brought_clip),
                baked_bone_ids: vec![ROOT_BONE],
            },
        );
        scene
            .world
            .insert_component(reloaded.entity, ModelLengthScale { factor: 0.5 });

        let has_scaled_reloaded = scale_loaded_model_lengths(
            &mut scene.world,
            &mut scene.assets,
            &mut scene.graphics,
            reloaded.entity,
        );
        let has_scaled_other = scale_loaded_model_lengths(
            &mut scene.world,
            &mut scene.assets,
            &mut scene.graphics,
            other.entity,
        );
        scene.sync_playable_assets();

        assert!(has_scaled_reloaded);
        assert!(!has_scaled_other);
        assert_eq!(
            scene.lengths_of(&reloaded),
            ModelLengths {
                pending_edit: LENGTH_BEFORE,
                ..ModelLengths::uniform(1.0, LENGTH_BEFORE * 0.5)
            }
        );
        assert_eq!(scene.clip_key(stayed_baked_clip), LENGTH_BEFORE);
        assert_eq!(held_length_scale(&scene, &reloaded), Some(0.5));
        assert_eq!(
            scene.lengths_of(&other),
            ModelLengths::uniform(1.0, LENGTH_BEFORE)
        );
    }

    #[test]
    fn loaded_model_taking_its_scale_leaves_the_running_springs_and_bones_of_another_model() {
        let mut scene = TestScene::new();
        let reloaded = scene.spawn_model(0, 1.0);
        let other = scene.spawn_model(1, 1.0);
        let running_simulation = RunningSpringSimulation {
            setup: SpringBoneSetup::default(),
            simulation: SpringSimulation {
                chain_states: Vec::new(),
                collider_shrinks: Vec::new(),
                max_delta_time: 0.0,
                frame_count: 3,
            },
        };
        let mut spring_state = SpringBoneState::default();
        for model in [&reloaded, &other] {
            spring_state
                .simulations
                .insert(model.entity, running_simulation.clone());
        }
        scene.world.insert_resource(spring_state);
        scene
            .world
            .insert_component(reloaded.entity, ModelLengthScale { factor: 0.5 });
        let bone_of = |scene: &TestScene, model: &TestModel| {
            find_bone_entity(&scene.world, model.skeleton_id, ROOT_BONE)
        };
        let other_bone_before = bone_of(&scene, &other);

        scale_loaded_model_lengths(
            &mut scene.world,
            &mut scene.assets,
            &mut scene.graphics,
            reloaded.entity,
        );

        let simulations = &scene.world.resource::<SpringBoneState>().simulations;
        assert!(!simulations.contains_key(&reloaded.entity));
        assert!(simulations.contains_key(&other.entity));
        assert!(other_bone_before.is_some());
        assert_eq!(bone_of(&scene, &other), other_bone_before);
    }

    #[test]
    fn exported_length_factor_is_the_entity_scale_of_the_model_being_edited() {
        let mut scene = TestScene::new();
        let halved = scene.spawn_model(0, 0.5);
        scene.spawn_model(1, 3.0);

        assert!(exported_length_factor(&scene.world).is_err());

        scene.select(halved.entity);
        assert_eq!(exported_length_factor(&scene.world).unwrap(), 0.5);
    }

    #[test]
    fn edited_model_exports_its_own_clips_and_user_clips_and_never_a_clip_of_another_model() {
        let mut scene = TestScene::new();
        let edited = scene.spawn_model(0, 0.5);
        let other = scene.spawn_model(1, 3.0);
        let user_clip = scene.register_clip();
        scene.select(edited.entity);

        assert!(is_clip_exportable_with_edited_model(
            &scene.world,
            edited.brought_clip
        ));
        assert!(is_clip_exportable_with_edited_model(
            &scene.world,
            user_clip
        ));
        assert!(!is_clip_exportable_with_edited_model(
            &scene.world,
            other.brought_clip
        ));
    }

    #[test]
    fn scaling_an_export_copy_leaves_the_lengths_of_the_scene() {
        let mut scene = TestScene::new();
        let model = scene.spawn_model(0, 0.5);
        let user_clip = scene.register_clip();
        let lengths_before = scene.lengths_of(&model);

        for clip_id in [model.brought_clip, user_clip] {
            let mut copy = FbxExportCopy {
                fbx_model: None,
                skeleton: scene
                    .assets
                    .get_skeleton_by_skeleton_id(model.skeleton_id)
                    .cloned()
                    .expect("the model has a skeleton"),
                bone_clip: scene.world.resource::<ClipLibrary>().get(clip_id).cloned(),
            };
            scale_fbx_export_copy(&mut copy, 0.5);
        }

        assert_eq!(scene.lengths_of(&model), lengths_before);
        assert_eq!(scene.clip_key(user_clip), LENGTH_BEFORE);
    }

    #[test]
    fn humanoid_tracks_keep_their_values_while_other_bones_follow_the_scale() {
        use crate::ecs::systems::humanoid_rig_systems::{
            copy_test_humanoid_fixture, sync_humanoid_rig, test_humanoid_world,
        };

        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, mut assets) = test_humanoid_world(&fbx_path);
        sync_humanoid_rig(&mut world, &assets);
        let humanoid_model = find_active_model_entity(&world).expect("the fixture holds a model");
        let role_bones = humanoid_bones_of(&world, humanoid_model);
        let humanoid_bone = role_bones[0];
        let model_space_bone = role_bones.iter().max().expect("a role bone") + 1;

        let mut clip = EditableAnimationClip::new(0, "model clip".to_string());
        for bone_id in [humanoid_bone, model_space_bone] {
            let track = clip.add_track(bone_id, format!("bone {bone_id}"));
            curve_add_keyframe(track.get_curve_mut(PropertyType::TranslationX), 0.0, 1.0);
        }
        let mut library = ClipLibrary::new();
        let clip_id = clip_library_register_and_activate(&mut library, &mut assets, clip);
        world.insert_resource(library);

        let edit = ModelScaleEdit {
            model: humanoid_model,
            factor: 0.01,
            clips: vec![clip_id],
        };
        scale_clips(&world, &edit);
        clip_library_sync_playable_assets(&mut world.resource_mut::<ClipLibrary>(), &mut assets);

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

        let asset_id = library
            .get_asset_id_for_source(clip_id)
            .expect("the clip has a playable asset");
        let playable_translation_x = |bone_id: BoneId| {
            assets.animation_clips[&asset_id].clip.channels[&bone_id].translation[0]
                .value
                .x
        };
        assert_eq!(playable_translation_x(humanoid_bone), 1.0);
        assert_eq!(playable_translation_x(model_space_bone), 0.01);
    }

    #[test]
    fn apply_to_an_entity_that_is_not_a_loaded_model_is_an_error() {
        let mut scene = TestScene::new();
        let edit = ModelScaleEdit {
            model: scene.world.spawn(),
            factor: 2.0,
            clips: Vec::new(),
        };

        let applied = apply_model_scale(
            &mut scene.world,
            &mut scene.assets,
            &mut scene.graphics,
            &edit,
        );

        assert!(applied.is_err());
    }
}
