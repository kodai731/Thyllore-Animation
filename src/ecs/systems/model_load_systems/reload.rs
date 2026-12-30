use std::collections::HashSet;

use anyhow::{bail, ensure, Result};

use super::detach::{attach_entity_trees, check_entity_trees_attachable, detach_model_contents};
use super::release::{collect_descendants, holds_loaded_contents, unschedule_model_clips};
use crate::asset::AssetStorage;
use crate::ecs::component::{ClipSchedule, ClipScheduleRecord, ModelClipRequest, SpringBake};
use crate::ecs::resource::{
    ClipEdit, ClipLibrary, ClipPresence, ClipRevision, ComponentEdit, DetachedEntities,
    EntitySelection, RemovedClip, ResourceEdit,
};
use crate::ecs::systems::spring_bone_bake_systems::release_spring_bake_source;
use crate::ecs::world::{Entity, World};
use crate::ecs::{GpuSceneContext, SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::{HeldBytes, HistoryEntry, HistoryGroup};

const RELOAD_DESCRIPTION: &str = "Reload model";

/// What a load gave a model entity, on the other side of a reload: a swap takes the contents the
/// model holds out of the scene and puts these back under the ids they had.
#[derive(Debug)]
struct ModelContents {
    model_entity: Entity,
    other: Option<DetachedEntities>,
}

impl HistoryEntry<SceneEditFamily> for ModelContents {
    fn description(&self) -> &'static str {
        RELOAD_DESCRIPTION
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        ensure!(
            scene.world.is_alive(self.model_entity),
            "model entity {} left the scene",
            self.model_entity
        );
        let Some(other) = &self.other else {
            bail!("the contents left the history");
        };

        check_entity_trees_attachable(scene, other)
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let Some(other) = self.other.take() else {
            bail!("the contents left the history");
        };

        let current = detach_model_contents(scene, self.model_entity);
        attach_entity_trees(scene, other);
        self.other = Some(current);
        Ok(())
    }

    fn held_bytes(&self) -> HeldBytes {
        self.other
            .as_ref()
            .map(DetachedEntities::held_bytes)
            .unwrap_or_default()
    }

    fn take_detached(&mut self) -> Vec<DetachedEntities> {
        self.other.take().into_iter().collect()
    }
}

/// The reload of a loaded model as one edit: the state the load rewrites outside the contents as it
/// was before (the selection, which loses the entities that leave, first), then the contents the
/// reload replaced.
pub(super) struct ModelReload {
    model_entity: Entity,
    edit: HistoryGroup<SceneEditFamily>,
    /// The clip of the model's bake as the reload found it: a bake whose source the file no longer
    /// brings is discarded by the load, and the undo needs the clip back.
    bake_clip: Option<(SourceClipId, RemovedClip)>,
    /// The user clips as the reload found them: the load binds their tracks to the bones it brings.
    user_clips: Vec<(SourceClipId, ClipRevision)>,
}

/// `None` for a model that holds nothing a load gave it: its load replaces nothing.
pub(super) fn begin_model_reload(world: &World, model_entity: Entity) -> Option<ModelReload> {
    if !holds_loaded_contents(world, model_entity) {
        return None;
    }

    let mut edit = HistoryGroup::new(RELOAD_DESCRIPTION);
    if let Some(selection) = world.get_resource::<EntitySelection>() {
        edit.push(ResourceEdit::holding(selection.clone(), RELOAD_DESCRIPTION));
    }
    for entity in find_staying_schedule_entities(world, model_entity) {
        edit.push(ComponentEdit::<ClipSchedule>::capture(
            world,
            entity,
            RELOAD_DESCRIPTION,
        ));
    }
    edit.push(ComponentEdit::<ClipScheduleRecord>::capture(
        world,
        model_entity,
        RELOAD_DESCRIPTION,
    ));
    edit.push(ComponentEdit::<ModelClipRequest>::capture(
        world,
        model_entity,
        RELOAD_DESCRIPTION,
    ));
    edit.push(ComponentEdit::<SpringBake>::capture(
        world,
        model_entity,
        RELOAD_DESCRIPTION,
    ));

    Some(ModelReload {
        model_entity,
        edit,
        bake_clip: copy_bake_clip(world, model_entity),
        user_clips: copy_user_clips(world),
    })
}

/// The model and every scheduled entity the reload leaves in the scene; the schedule of a descendant
/// leaves with it among the contents.
fn find_staying_schedule_entities(world: &World, model_entity: Entity) -> Vec<Entity> {
    let leaving: HashSet<Entity> = collect_descendants(world, model_entity)
        .into_iter()
        .collect();
    let mut schedule_entities: Vec<Entity> = world
        .component_entities::<ClipSchedule>()
        .into_iter()
        .filter(|entity| !leaving.contains(entity))
        .collect();
    if !schedule_entities.contains(&model_entity) {
        schedule_entities.push(model_entity);
    }

    schedule_entities
}

fn copy_bake_clip(world: &World, model_entity: Entity) -> Option<(SourceClipId, RemovedClip)> {
    let baked_clip_id = world
        .get_component::<SpringBake>(model_entity)?
        .baked_clip_id;
    let bake_clip = world
        .get_resource::<ClipLibrary>()?
        .copy_for_history(baked_clip_id)?;

    Some((baked_clip_id, bake_clip))
}

fn copy_user_clips(world: &World) -> Vec<(SourceClipId, ClipRevision)> {
    let Some(library) = world.get_resource::<ClipLibrary>() else {
        return Vec::new();
    };

    library
        .user_clip_ids()
        .into_iter()
        .filter_map(|clip_id| Some((clip_id, library.revision(clip_id)?)))
        .collect()
}

impl ModelReload {
    /// Takes the contents of the last load out of the scene; the clips they held leave every schedule.
    pub(super) unsafe fn detach_contents(
        &mut self,
        gpu: &mut GpuSceneContext,
        world: &mut World,
        assets: &mut AssetStorage,
    ) -> Result<()> {
        gpu.device.wait_idle()?;
        if let Some(mut onion_skin) = gpu.onion_skin.take() {
            onion_skin.destroy(gpu.device);
        }

        self.detach_contents_of(&mut SceneEdit::new(world, assets, gpu.graphics));
        Ok(())
    }

    fn detach_contents_of(&mut self, scene: &mut SceneEdit) {
        release_spring_bake_source(scene.world, self.model_entity);
        let model_clip_ids = scene
            .world
            .get_resource::<ClipLibrary>()
            .map(|library| library.model_clip_ids(self.model_entity))
            .unwrap_or_default();

        let replaced_contents = detach_model_contents(scene, self.model_entity);
        self.edit.push(ModelContents {
            model_entity: self.model_entity,
            other: Some(replaced_contents),
        });
        unschedule_model_clips(scene.world, self.model_entity, &model_clip_ids);
    }

    /// The new contents are in the scene: the reload becomes an entry of the history.
    pub(super) fn record(mut self, world: &World) {
        self.hold_clips_the_load_rewrote(world);

        crate::ecs::systems::note_edit(world, self.edit);
    }

    /// The load gave the model nothing: the scene takes back what the reload replaced.
    pub(super) fn take_back(
        self,
        gpu: &mut GpuSceneContext,
        world: &mut World,
        assets: &mut AssetStorage,
    ) -> Result<()> {
        self.take_back_into(&mut SceneEdit::new(world, assets, gpu.graphics))
    }

    fn take_back_into(mut self, scene: &mut SceneEdit) -> Result<()> {
        self.hold_clips_the_load_rewrote(scene.world);

        self.edit.swap(scene)
    }

    /// Adds the clips that stayed in the library and are no longer as the reload found them: the
    /// bake clip a load without its source discarded, and the user clips it bound to other bones.
    fn hold_clips_the_load_rewrote(&mut self, world: &World) {
        let Some(library) = world.get_resource::<ClipLibrary>() else {
            return;
        };

        if let Some((baked_clip_id, bake_clip)) = self.bake_clip.take() {
            if library.get(baked_clip_id).is_none() {
                self.edit.push(ClipPresence::removed(
                    baked_clip_id,
                    bake_clip,
                    RELOAD_DESCRIPTION,
                ));
            }
        }
        for (clip_id, clip_before) in std::mem::take(&mut self.user_clips) {
            let is_rewritten = library
                .get(clip_id)
                .is_some_and(|clip| *clip != clip_before.clip);
            if is_rewritten {
                self.edit
                    .push(ClipEdit::new(clip_id, clip_before, RELOAD_DESCRIPTION));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::SkeletonAsset;
    use crate::ecs::component::{ImportedModel, SpringBakeSource};
    use crate::ecs::resource::EditHistory;
    use crate::ecs::resource::{HistoryCommand, TimelineState};
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::systems::{clip_library_register_and_activate, clip_schedule_add_instance};
    use crate::ecs::world::Children;
    use thyllore_anim_core::editable::{EditableAnimationClip, SourceClipId};
    use thyllore_anim_core::SkeletonId;
    use thyllore_model_core::Skeleton;
    use thyllore_vulkan_core::resource::GraphicsResources;

    #[derive(Clone, Debug, PartialEq, thyllore_history_core::Unrecorded)]
    #[unrecorded(transient)]
    struct KeptByModel(u32);

    struct ReloadScene {
        world: World,
        assets: AssetStorage,
        graphics: GraphicsResources,
        model: Entity,
        other_model: Entity,
    }

    /// What one load gave the model.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct LoadedContents {
        mesh_entity: Entity,
        skeleton_id: SkeletonId,
        clip_id: SourceClipId,
    }

    impl ReloadScene {
        fn new() -> Self {
            let mut world = World::new();
            world.insert_resource(EditHistory::new(8));
            world.insert_resource(ClipLibrary::new());
            world.insert_resource(EntitySelection::default());
            world.insert_resource(TimelineState::default());
            let model = world.entity().with_name("model").build();
            let other_model = world.entity().with_name("other").build();
            world.insert_component(model, KeptByModel(3));

            Self {
                world,
                assets: AssetStorage::default(),
                graphics: GraphicsResources::default(),
                model,
                other_model,
            }
        }

        fn edit(&mut self) -> SceneEdit<'_> {
            SceneEdit::new(&mut self.world, &mut self.assets, &mut self.graphics)
        }

        /// Attaches what a load of the model's file brings; both models play its clip.
        fn load_contents(&mut self, skeleton_id: SkeletonId) -> LoadedContents {
            let mesh_entity = self
                .world
                .entity()
                .with_name("mesh")
                .with_parent(self.model)
                .build();
            self.assets.add_skeleton(SkeletonAsset {
                id: 0,
                skeleton_id,
                skeleton: Skeleton::default(),
            });
            self.world.insert_component(
                self.model,
                ImportedModel {
                    nodes: Vec::new(),
                    skeleton_ids: vec![skeleton_id],
                    has_skinned_meshes: false,
                    imported_humanoid: None,
                },
            );

            let clip_id = clip_library_register_and_activate(
                &mut self.world.resource_mut::<ClipLibrary>(),
                &mut self.assets,
                EditableAnimationClip::new(0, "take".to_string()),
            );
            self.world
                .resource_mut::<ClipLibrary>()
                .adopt_clip_of_model(clip_id, self.model);
            for entity in [self.model, self.other_model] {
                let mut schedule = self
                    .world
                    .get_component::<ClipSchedule>(entity)
                    .cloned()
                    .unwrap_or_else(ClipSchedule::new);
                clip_schedule_add_instance(&mut schedule, clip_id, 1.0);
                self.world.insert_component(entity, schedule);
            }

            LoadedContents {
                mesh_entity,
                skeleton_id,
                clip_id,
            }
        }

        fn begin_reload(&mut self) -> ModelReload {
            let mut reload = begin_model_reload(&self.world, self.model).expect("loaded model");
            reload.detach_contents_of(&mut self.edit());
            reload
        }

        fn reload(&mut self, skeleton_id: SkeletonId) -> LoadedContents {
            let reload = self.begin_reload();
            let reloaded = self.load_contents(skeleton_id);
            reload.record(&self.world);
            reloaded
        }

        fn apply(&mut self, command: HistoryCommand) {
            apply_history(&mut self.world, &mut self.assets, command);
        }

        fn scheduled_clip_ids(&self, entity: Entity) -> Vec<SourceClipId> {
            self.world
                .get_component::<ClipSchedule>(entity)
                .map(|schedule| {
                    schedule
                        .instances
                        .iter()
                        .map(|instance| instance.source_id)
                        .collect()
                })
                .unwrap_or_default()
        }

        fn has_contents(&self, contents: &LoadedContents) -> bool {
            let holds_mesh = self
                .world
                .get_component::<Children>(self.model)
                .is_some_and(|children| children.0 == [contents.mesh_entity]);
            let names_skeleton = self
                .world
                .get_component::<ImportedModel>(self.model)
                .is_some_and(|imported| imported.skeleton_ids == [contents.skeleton_id]);
            let holds_skeleton = self
                .assets
                .get_skeleton_by_skeleton_id(contents.skeleton_id)
                .is_some();
            let owns_clip = self
                .world
                .resource::<ClipLibrary>()
                .model_clip_owner(contents.clip_id)
                == Some(self.model);

            holds_mesh && names_skeleton && holds_skeleton && owns_clip
        }

        fn holds_nothing_of(&self, contents: &LoadedContents) -> bool {
            !self.world.is_alive(contents.mesh_entity)
                && self
                    .assets
                    .get_skeleton_by_skeleton_id(contents.skeleton_id)
                    .is_none()
                && self
                    .world
                    .resource::<ClipLibrary>()
                    .get(contents.clip_id)
                    .is_none()
        }
    }

    #[test]
    fn a_model_without_contents_begins_no_reload() {
        let scene = ReloadScene::new();

        assert!(begin_model_reload(&scene.world, scene.model).is_none());
    }

    #[test]
    fn a_reload_takes_the_contents_out_and_keeps_the_other_components_of_the_model() {
        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);

        let reload = scene.begin_reload();

        assert!(scene.holds_nothing_of(&first));
        assert!(!scene.world.has_component::<Children>(scene.model));
        assert!(!scene.world.has_component::<ImportedModel>(scene.model));
        assert!(scene.scheduled_clip_ids(scene.other_model).is_empty());
        assert!(!scene.world.has_component::<ClipSchedule>(scene.model));
        assert_eq!(
            scene.world.get_component::<KeptByModel>(scene.model),
            Some(&KeptByModel(3))
        );
        reload
            .take_back_into(&mut scene.edit())
            .expect("contents return");
    }

    #[test]
    fn undo_of_a_reload_gives_the_replaced_contents_back_under_their_ids() {
        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);
        let reloaded = scene.reload(2);

        scene.apply(HistoryCommand::Undo);

        assert!(scene.has_contents(&first));
        assert!(scene.holds_nothing_of(&reloaded));
        assert_eq!(scene.scheduled_clip_ids(scene.model), [first.clip_id]);
        assert_eq!(scene.scheduled_clip_ids(scene.other_model), [first.clip_id]);
    }

    #[test]
    fn undo_of_a_reload_selects_the_mesh_that_was_selected_before_it() {
        use crate::ecs::systems::hierarchy_systems::hierarchy_select;

        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);
        hierarchy_select(
            &mut scene.world.resource_mut::<EntitySelection>(),
            first.mesh_entity,
        );
        scene.reload(2);
        let selected_after_reload = scene.world.resource::<EntitySelection>().selected_entity;

        scene.apply(HistoryCommand::Undo);

        assert_eq!(selected_after_reload, None);
        assert_eq!(
            scene.world.resource::<EntitySelection>().selected_entity,
            Some(first.mesh_entity)
        );
    }

    #[test]
    fn redo_of_a_reload_gives_the_reloaded_contents_back_under_their_ids() {
        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);
        let reloaded = scene.reload(2);
        let schedule_after_reload = scene.scheduled_clip_ids(scene.model);

        scene.apply(HistoryCommand::Undo);
        scene.apply(HistoryCommand::Redo);

        assert!(scene.has_contents(&reloaded));
        assert!(scene.holds_nothing_of(&first));
        assert_eq!(scene.scheduled_clip_ids(scene.model), schedule_after_reload);
        assert_eq!(
            scene.scheduled_clip_ids(scene.other_model),
            [reloaded.clip_id]
        );
    }

    #[test]
    fn a_reload_that_attaches_nothing_gives_the_replaced_contents_back() {
        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);
        let reload = scene.begin_reload();

        reload
            .take_back_into(&mut scene.edit())
            .expect("contents return");

        assert!(scene.has_contents(&first));
        assert_eq!(scene.scheduled_clip_ids(scene.model), [first.clip_id]);
        assert_eq!(scene.scheduled_clip_ids(scene.other_model), [first.clip_id]);
        assert!(!scene.world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn undo_of_a_reload_that_discarded_the_bake_gives_the_baked_clip_back_under_its_id() {
        use crate::ecs::systems::spring_bone_bake_systems::discard_spring_bake;

        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);
        let baked_clip_id = bake_model_clip(&mut scene, first.clip_id);

        let reload = scene.begin_reload();
        scene.load_contents(2);
        discard_spring_bake(&mut scene.world, scene.model);
        reload.record(&scene.world);
        let is_baked_clip_held_after_reload = scene
            .world
            .resource::<ClipLibrary>()
            .get(baked_clip_id)
            .is_some();
        scene.apply(HistoryCommand::Undo);

        assert!(!is_baked_clip_held_after_reload);
        assert_eq!(
            scene
                .world
                .resource::<ClipLibrary>()
                .get(baked_clip_id)
                .map(|clip| clip.name.as_str()),
            Some("take (baked)")
        );
        assert_eq!(
            scene
                .world
                .get_component::<SpringBake>(scene.model)
                .map(|bake| bake.baked_clip_id),
            Some(baked_clip_id)
        );
    }

    #[test]
    fn undo_of_a_reload_gives_a_bake_the_source_it_had() {
        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);
        let bake_before_reload = SpringBake {
            baked_clip_id: first.clip_id + 100,
            source: SpringBakeSource::Clip(first.clip_id),
            baked_bone_ids: Vec::new(),
        };
        scene
            .world
            .insert_component(scene.model, bake_before_reload.clone());
        scene.reload(2);
        let source_after_reload = scene
            .world
            .get_component::<SpringBake>(scene.model)
            .map(|bake| bake.source.clone());

        scene.apply(HistoryCommand::Undo);

        assert_ne!(source_after_reload, Some(bake_before_reload.source.clone()));
        assert_eq!(
            scene
                .world
                .get_component::<SpringBake>(scene.model)
                .map(|bake| bake.source.clone()),
            Some(bake_before_reload.source)
        );
    }

    #[test]
    fn undo_of_a_reload_gives_a_scheduled_descendant_back_with_its_schedule() {
        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);
        let mut descendant_schedule = ClipSchedule::new();
        clip_schedule_add_instance(&mut descendant_schedule, first.clip_id, 1.0);
        scene
            .world
            .insert_component(first.mesh_entity, descendant_schedule);
        scene.reload(2);

        scene.apply(HistoryCommand::Undo);

        assert!(scene.has_contents(&first));
        assert_eq!(scene.scheduled_clip_ids(first.mesh_entity), [first.clip_id]);
    }

    fn bake_model_clip(scene: &mut ReloadScene, source_clip_id: SourceClipId) -> SourceClipId {
        let baked_clip_id = clip_library_register_and_activate(
            &mut scene.world.resource_mut::<ClipLibrary>(),
            &mut scene.assets,
            EditableAnimationClip::new(0, "take (baked)".to_string()),
        );
        scene.world.insert_component(
            scene.model,
            SpringBake {
                baked_clip_id,
                source: SpringBakeSource::Clip(source_clip_id),
                baked_bone_ids: Vec::new(),
            },
        );

        baked_clip_id
    }

    #[test]
    fn a_failed_reload_that_discarded_the_bake_gives_the_baked_clip_back() {
        use crate::ecs::systems::spring_bone_bake_systems::discard_spring_bake;

        let mut scene = ReloadScene::new();
        let first = scene.load_contents(1);
        let baked_clip_id = bake_model_clip(&mut scene, first.clip_id);

        let reload = scene.begin_reload();
        discard_spring_bake(&mut scene.world, scene.model);
        reload
            .take_back_into(&mut scene.edit())
            .expect("contents return");

        assert!(scene
            .world
            .resource::<ClipLibrary>()
            .get(baked_clip_id)
            .is_some());
        assert_eq!(
            scene
                .world
                .get_component::<SpringBake>(scene.model)
                .map(|bake| bake.baked_clip_id),
            Some(baked_clip_id)
        );
    }

    fn register_user_clip(scene: &mut ReloadScene, duration: f32) -> SourceClipId {
        let mut clip = EditableAnimationClip::new(0, "user".to_string());
        clip.duration = duration;

        clip_library_register_and_activate(
            &mut scene.world.resource_mut::<ClipLibrary>(),
            &mut scene.assets,
            clip,
        )
    }

    fn rebind_user_clip(scene: &mut ReloadScene, clip_id: SourceClipId, duration: f32) {
        let mut library = scene.world.resource_mut::<ClipLibrary>();
        let clip = library.rebind_mut(clip_id).expect("user clip");

        clip.duration = duration;
    }

    fn user_clip_duration(scene: &ReloadScene, clip_id: SourceClipId) -> Option<f32> {
        scene
            .world
            .resource::<ClipLibrary>()
            .get(clip_id)
            .map(|clip| clip.duration)
    }

    #[test]
    fn undo_and_redo_of_a_reload_trade_the_user_clip_the_load_rebound() {
        let mut scene = ReloadScene::new();
        scene.load_contents(1);
        let user_clip_id = register_user_clip(&mut scene, 1.0);

        let reload = scene.begin_reload();
        scene.load_contents(2);
        rebind_user_clip(&mut scene, user_clip_id, 2.0);
        reload.record(&scene.world);
        scene.apply(HistoryCommand::Undo);
        let duration_after_undo = user_clip_duration(&scene, user_clip_id);
        scene.apply(HistoryCommand::Redo);

        assert_eq!(duration_after_undo, Some(1.0));
        assert_eq!(user_clip_duration(&scene, user_clip_id), Some(2.0));
    }

    #[test]
    fn a_failed_reload_gives_the_user_clip_the_load_rebound_back() {
        let mut scene = ReloadScene::new();
        scene.load_contents(1);
        let user_clip_id = register_user_clip(&mut scene, 1.0);

        let reload = scene.begin_reload();
        rebind_user_clip(&mut scene, user_clip_id, 2.0);
        reload
            .take_back_into(&mut scene.edit())
            .expect("contents return");

        assert_eq!(user_clip_duration(&scene, user_clip_id), Some(1.0));
    }
}
