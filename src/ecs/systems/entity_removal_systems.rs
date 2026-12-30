use crate::ecs::component::{ClipSchedule, StructureLocked};
use crate::ecs::resource::{DetachedEntities, EntityRemovalCommand, EntityRemovalQueue};
use crate::ecs::systems::model_load_systems::{
    attach_entity_trees, check_entity_trees_attachable, collect_entity_trees, deselect_entities,
    detach_entity_trees, find_clips_leaving_with,
};
use crate::ecs::systems::{note_edit, scene_without_history, ClipScheduleEdit};
use crate::ecs::world::{Entity, World};
use crate::ecs::{SceneEdit, SceneEditFamily};
use anyhow::{bail, ensure, Result};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::{HistoryEntry, HistoryGroup};

const REMOVAL_DESCRIPTION: &str = "Delete entities";

/// Asks for `roots` to leave the scene with their children. `App` applies the removal and records it
/// once the frame's commands are dispatched.
pub fn remove_entity_trees(world: &World, roots: &[Entity]) {
    if roots.is_empty() {
        return;
    }

    world
        .resource_mut::<EntityRemovalQueue>()
        .push(EntityRemovalCommand::DeleteEntities {
            roots: roots.to_vec(),
        });
}

/// Detaches the trees under `roots` and records the removal as one edit: the schedules of the entities
/// that stay lose the clips that leave, then the trees leave with what they own.
pub fn apply_entity_tree_removal(scene: &mut SceneEdit, roots: &[Entity]) {
    if let Some(removal) = detach_entity_tree_removal(scene, roots) {
        note_edit(scene.world, removal);
    }
}

/// The removal of `apply_entity_tree_removal`, detached and not yet recorded: for a caller that records
/// it only once the work that follows succeeded, and swaps it back when that work fails.
pub fn detach_entity_tree_removal(
    scene: &mut SceneEdit,
    roots: &[Entity],
) -> Option<HistoryGroup<SceneEditFamily>> {
    let removable_roots: Vec<Entity> = roots
        .iter()
        .copied()
        .filter(|root| scene.world.is_alive(*root))
        .filter(|root| !scene.world.has_component::<StructureLocked>(*root))
        .collect();
    if removable_roots.is_empty() {
        return None;
    }

    let leaving_entities = collect_entity_trees(scene.world, &removable_roots);
    deselect_entities(scene.world, &leaving_entities);

    Some(scene_without_history(scene, |scene| {
        detach_removable_trees(scene, &removable_roots)
    }))
}

fn detach_removable_trees(
    scene: &mut SceneEdit,
    removable_roots: &[Entity],
) -> HistoryGroup<SceneEditFamily> {
    let mut removal = HistoryGroup::new(REMOVAL_DESCRIPTION);
    for schedule_edit in unschedule_leaving_clips(scene.world, removable_roots) {
        removal.push(schedule_edit);
    }
    removal.push(EntityPresence::detach(
        scene,
        removable_roots,
        REMOVAL_DESCRIPTION,
    ));

    removal
}

/// Takes the clips that leave with `roots` out of the schedules of the entities that stay.
fn unschedule_leaving_clips(world: &mut World, roots: &[Entity]) -> Vec<ClipScheduleEdit> {
    let leaving_entities = collect_entity_trees(world, roots);
    let leaving_clip_ids = find_clips_leaving_with(world, &leaving_entities);
    let staying_schedule_entities: Vec<Entity> = world
        .component_entities::<ClipSchedule>()
        .into_iter()
        .filter(|entity| !leaving_entities.contains(entity))
        .collect();

    staying_schedule_entities
        .into_iter()
        .filter_map(|entity| unschedule_clips(world, entity, &leaving_clip_ids))
        .collect()
}

fn unschedule_clips(
    world: &mut World,
    entity: Entity,
    clip_ids: &[SourceClipId],
) -> Option<ClipScheduleEdit> {
    let schedule = world.get_component_mut::<ClipSchedule>(entity)?;
    let plays_any = schedule
        .instances
        .iter()
        .any(|instance| clip_ids.contains(&instance.source_id));
    if !plays_any {
        return None;
    }

    let schedule_before = schedule.clone();
    schedule
        .instances
        .retain(|instance| !clip_ids.contains(&instance.source_id));

    Some(ClipScheduleEdit::new(
        entity,
        schedule_before,
        REMOVAL_DESCRIPTION,
    ))
}

#[derive(Debug, thyllore_history_core::HeldMemory)]
enum PresenceState {
    Attached(Vec<Entity>),
    Detached(DetachedEntities),
    /// The entry left the history and handed its entities over.
    Released,
}

/// Entity trees that are in the scene or held out of it: a swap detaches the attached ones and attaches
/// the detached ones, under the same ids.
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct EntityPresence {
    state: PresenceState,
    description: &'static str,
}

impl EntityPresence {
    /// The trees under `roots` joined the scene; the entry takes them out.
    pub fn attached(roots: Vec<Entity>, description: &'static str) -> Self {
        Self {
            state: PresenceState::Attached(roots),
            description,
        }
    }

    /// Takes the trees under `roots` out of the scene; the entry puts them back.
    pub fn detach(scene: &mut SceneEdit, roots: &[Entity], description: &'static str) -> Self {
        Self {
            state: PresenceState::Detached(detach_entity_trees(scene, roots)),
            description,
        }
    }
}

impl HistoryEntry<SceneEditFamily> for EntityPresence {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        match &self.state {
            PresenceState::Attached(roots) => {
                for root in roots {
                    ensure!(scene.world.is_alive(*root), "entity {root} left the scene");
                }
                Ok(())
            }
            PresenceState::Detached(detached) => check_entity_trees_attachable(scene, detached),
            PresenceState::Released => bail!("the entities left the history"),
        }
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        self.state = match std::mem::replace(&mut self.state, PresenceState::Released) {
            PresenceState::Attached(roots) => {
                PresenceState::Detached(detach_entity_trees(scene, &roots))
            }
            PresenceState::Detached(detached) => {
                PresenceState::Attached(attach_entity_trees(scene, detached))
            }
            PresenceState::Released => bail!("the entities left the history"),
        };
        Ok(())
    }

    fn take_detached(&mut self) -> Vec<DetachedEntities> {
        match std::mem::replace(&mut self.state, PresenceState::Released) {
            PresenceState::Detached(detached) => vec![detached],
            PresenceState::Attached(_) | PresenceState::Released => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::{AssetStorage, MeshAsset};
    use crate::ecs::component::GeneratedGlb;
    use crate::ecs::component::SpringBake;
    use crate::ecs::component::SpringBakeSource;
    use crate::ecs::resource::EditHistory;
    use crate::ecs::resource::{
        ClipLibrary, ClipOrigin, EntitySelection, HistoryCommand, TimelineState,
    };
    use crate::ecs::systems::{
        apply_history_command, clip_library_register_and_activate, clip_schedule_add_instance,
        hierarchy_select,
    };
    use crate::ecs::world::{Children, Name, Parent};
    use crate::ecs::AccelerationState;
    use thyllore_anim_core::editable::EditableAnimationClip;
    use thyllore_vulkan_core::resource::{GraphicsResources, MeshBuffer};

    #[derive(
        Clone,
        Debug,
        PartialEq,
        thyllore_history_core::Unrecorded,
        thyllore_history_core::HeldMemory,
    )]
    #[unrecorded(transient)]
    struct ProbeState(u32);

    #[test]
    fn an_entity_tree_spawned_in_an_edit_scope_leaves_on_undo_and_returns_under_its_ids_on_redo() {
        let mut scene = RemovalScene::new(8);

        let (root, child) =
            crate::ecs::systems::run_edit_scope(&mut scene.world, "add tree", |world| {
                let root = world.spawn();
                world.insert_component(root, Name("root".to_string()));
                world.insert_component(root, crate::ecs::world::GlobalTransform::default());
                let child = world.spawn();
                world.insert_component(child, Name("child".to_string()));
                world.insert_component(child, Parent(root));
                world.add_child(root, child);
                (root, child)
            });
        scene.undo();
        let is_tree_alive_after_undo = scene.world.is_alive(root) || scene.world.is_alive(child);
        scene.redo();

        assert!(!is_tree_alive_after_undo);
        assert_eq!(
            scene
                .world
                .get_component::<Name>(child)
                .map(|n| n.0.as_str()),
            Some("child")
        );
        assert_eq!(
            scene
                .world
                .get_component::<Children>(root)
                .map(|c| c.0.clone()),
            Some(vec![child])
        );
        assert_eq!(
            scene.world.resource::<EditHistory>().undo_descriptions(),
            ["add tree"]
        );
    }

    struct RemovalScene {
        world: World,
        assets: AssetStorage,
        graphics: GraphicsResources,
    }

    impl RemovalScene {
        fn new(max_history: usize) -> Self {
            let mut world = World::new();
            world.insert_resource(EditHistory::new(max_history));
            world.insert_resource(EntityRemovalQueue::default());
            world.insert_resource(ClipLibrary::new());
            world.insert_resource(EntitySelection::default());
            world.insert_resource(TimelineState::default());

            Self {
                world,
                assets: AssetStorage::default(),
                graphics: GraphicsResources::default(),
            }
        }

        fn edit(&mut self) -> SceneEdit<'_> {
            SceneEdit::new(&mut self.world, &mut self.assets, &mut self.graphics)
        }

        fn remove(&mut self, roots: &[Entity]) -> AccelerationState {
            let mut scene = self.edit();
            apply_entity_tree_removal(&mut scene, roots);
            scene.gpu_work.acceleration
        }

        fn undo(&mut self) -> AccelerationState {
            let mut scene = self.edit();
            apply_history_command(&mut scene, HistoryCommand::Undo);
            scene.gpu_work.acceleration
        }

        fn redo(&mut self) {
            apply_history_command(&mut self.edit(), HistoryCommand::Redo);
        }

        fn spawn_child(&mut self, parent: Entity, name: &str) -> Entity {
            self.world
                .entity()
                .with_name(name)
                .with_parent(parent)
                .build()
        }

        fn register_model_clip(&mut self, model: Entity, name: &str) -> SourceClipId {
            let clip_id = self.register_clip(name);
            self.world
                .resource_mut::<ClipLibrary>()
                .adopt_clip_of_model(clip_id, model);
            clip_id
        }

        fn register_clip(&mut self, name: &str) -> SourceClipId {
            clip_library_register_and_activate(
                &mut self.world.resource_mut::<ClipLibrary>(),
                &mut self.assets,
                EditableAnimationClip::new(0, name.to_string()),
            )
        }

        fn schedule_clips(&mut self, entity: Entity, clip_ids: &[SourceClipId]) {
            let mut schedule = ClipSchedule::new();
            for clip_id in clip_ids {
                clip_schedule_add_instance(&mut schedule, *clip_id, 1.0);
            }
            self.world.insert_component(entity, schedule);
        }

        fn scheduled_clip_ids(&self, entity: Entity) -> Vec<SourceClipId> {
            self.world
                .get_component::<ClipSchedule>(entity)
                .expect("schedule")
                .instances
                .iter()
                .map(|instance| instance.source_id)
                .collect()
        }

        fn children_of(&self, parent: Entity) -> Vec<Entity> {
            self.world
                .get_component::<Children>(parent)
                .map(|children| children.0.clone())
                .unwrap_or_default()
        }
    }

    #[test]
    fn a_requested_removal_waits_in_the_queue_and_changes_nothing() {
        let mut scene = RemovalScene::new(8);
        let prop = scene.world.entity().with_name("prop").build();

        remove_entity_trees(&scene.world, &[prop]);
        remove_entity_trees(&scene.world, &[]);

        let queued = scene.world.resource_mut::<EntityRemovalQueue>().take();
        let [EntityRemovalCommand::DeleteEntities { roots }] = queued.as_slice() else {
            panic!("expected one removal, got {queued:?}");
        };
        assert_eq!(roots, &vec![prop]);
        assert!(scene.world.is_alive(prop));
        assert!(!scene.world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn undo_attaches_a_removed_tree_under_its_ids_with_every_component_at_its_place() {
        let mut scene = RemovalScene::new(8);
        let parent = scene.world.entity().with_name("parent").build();
        let first = scene.spawn_child(parent, "first");
        let removed = scene.spawn_child(parent, "removed");
        let last = scene.spawn_child(parent, "last");
        let grandchild = scene.spawn_child(removed, "grandchild");
        scene.world.insert_component(removed, ProbeState(7));
        scene.world.insert_component(grandchild, ProbeState(9));

        scene.remove(&[removed]);
        let children_while_removed = scene.children_of(parent);
        let is_alive_while_removed =
            scene.world.is_alive(removed) || scene.world.is_alive(grandchild);
        scene.undo();

        assert_eq!(children_while_removed, [first, last]);
        assert!(!is_alive_while_removed);
        assert_eq!(scene.children_of(parent), [first, removed, last]);
        assert_eq!(scene.children_of(removed), [grandchild]);
        assert_eq!(
            scene.world.get_component::<ProbeState>(removed),
            Some(&ProbeState(7))
        );
        assert_eq!(
            scene.world.get_component::<ProbeState>(grandchild),
            Some(&ProbeState(9))
        );
        assert_eq!(
            scene.world.get_component::<Parent>(grandchild).map(|p| p.0),
            Some(removed)
        );
        assert_eq!(
            scene
                .world
                .get_component::<Name>(removed)
                .map(|n| n.0.as_str()),
            Some("removed")
        );
    }

    #[test]
    fn undo_gives_removed_entities_their_place_in_the_iteration_order_back() {
        let mut scene = RemovalScene::new(8);
        let first = scene.world.entity().with_name("first").build();
        let second = scene.world.entity().with_name("second").build();
        let third = scene.world.entity().with_name("third").build();
        let fourth = scene.world.entity().with_name("fourth").build();
        let named_entities = |world: &World| -> Vec<Entity> {
            world
                .iter_components::<Name>()
                .map(|(entity, _)| entity)
                .collect()
        };

        scene.remove(&[first, third]);
        scene.undo();

        assert_eq!(named_entities(&scene.world), [first, second, third, fourth]);
    }

    #[test]
    fn a_root_named_with_its_own_child_leaves_and_returns_as_one_tree() {
        let mut scene = RemovalScene::new(8);
        let parent = scene.world.entity().with_name("parent").build();
        let child = scene.spawn_child(parent, "child");

        scene.remove(&[child, parent]);
        scene.undo();

        assert_eq!(scene.children_of(parent), [child]);
        assert!(scene.world.is_alive(parent));
    }

    #[test]
    fn redo_detaches_the_tree_again_and_undo_attaches_it_again() {
        let mut scene = RemovalScene::new(8);
        let prop = scene.world.entity().with_name("prop").build();
        scene.world.insert_component(prop, ProbeState(3));

        scene.remove(&[prop]);
        scene.undo();
        scene.redo();
        let is_alive_after_redo = scene.world.is_alive(prop);
        scene.undo();

        assert!(!is_alive_after_redo);
        assert_eq!(
            scene.world.get_component::<ProbeState>(prop),
            Some(&ProbeState(3))
        );
        assert!(scene.world.resource::<EditHistory>().can_redo());
    }

    #[test]
    fn a_structure_locked_root_stays_and_records_nothing() {
        let mut scene = RemovalScene::new(8);
        let locked = scene.world.entity().with_name("skeleton root").build();
        scene.world.insert_component(locked, StructureLocked);

        scene.remove(&[locked]);

        assert!(scene.world.is_alive(locked));
        assert!(!scene.world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn a_removed_entity_leaves_the_selection() {
        let mut scene = RemovalScene::new(8);
        let prop = scene.world.entity().with_name("prop").build();
        hierarchy_select(&mut scene.world.resource_mut::<EntitySelection>(), prop);

        scene.remove(&[prop]);

        assert_eq!(
            scene.world.resource::<EntitySelection>().selected_entity,
            None
        );
    }

    #[test]
    fn undo_of_a_removal_selects_the_removed_entity_again() {
        let mut scene = RemovalScene::new(8);
        let prop = scene.world.entity().with_name("prop").build();
        hierarchy_select(&mut scene.world.resource_mut::<EntitySelection>(), prop);

        crate::ecs::systems::open_edit_scope(&mut scene.world);
        scene.remove(&[prop]);
        crate::ecs::systems::close_edit_scope(&mut scene.world, REMOVAL_DESCRIPTION);
        scene.undo();
        let selected_after_undo = scene.world.resource::<EntitySelection>().selected_entity;
        scene.redo();

        assert_eq!(selected_after_undo, Some(prop));
        assert_eq!(
            scene.world.resource::<EntitySelection>().selected_entity,
            None
        );
    }

    #[test]
    fn a_removed_model_takes_its_clips_out_of_other_schedules_and_undo_gives_them_back() {
        let mut scene = RemovalScene::new(8);
        let model = scene.world.entity().with_name("model").build();
        let other = scene.world.entity().with_name("other").build();
        let model_clip = scene.register_model_clip(model, "take");
        let user_clip = scene.register_clip("user");
        scene.schedule_clips(model, &[model_clip]);
        scene.schedule_clips(other, &[model_clip, user_clip]);
        scene.world.resource_mut::<TimelineState>().current_clip_id = Some(model_clip);

        scene.remove(&[model]);
        let timeline_clip_while_removed = scene.world.resource::<TimelineState>().current_clip_id;
        let other_clips_while_removed = scene.scheduled_clip_ids(other);
        let is_clip_in_library_while_removed = scene
            .world
            .resource::<ClipLibrary>()
            .get(model_clip)
            .is_some();
        scene.undo();

        assert_eq!(other_clips_while_removed, [user_clip]);
        assert_eq!(timeline_clip_while_removed, None);
        assert_eq!(
            scene.world.resource::<TimelineState>().current_clip_id,
            Some(model_clip)
        );
        assert!(!is_clip_in_library_while_removed);
        assert_eq!(scene.scheduled_clip_ids(other), [model_clip, user_clip]);
        assert_eq!(scene.scheduled_clip_ids(model), [model_clip]);
        assert_eq!(
            scene
                .world
                .resource::<ClipLibrary>()
                .model_clip_owner(model_clip),
            Some(model)
        );
    }

    #[test]
    fn two_models_removed_together_give_a_third_entity_the_clips_of_both_back() {
        let mut scene = RemovalScene::new(8);
        let first_model = scene.world.entity().with_name("first").build();
        let second_model = scene.world.entity().with_name("second").build();
        let player = scene.world.entity().with_name("player").build();
        let first_clip = scene.register_model_clip(first_model, "take");
        let second_clip = scene.register_model_clip(second_model, "take");
        scene.schedule_clips(player, &[first_clip, second_clip]);

        scene.remove(&[first_model, second_model]);
        let player_clips_while_removed = scene.scheduled_clip_ids(player);
        scene.undo();
        let player_clips_after_undo = scene.scheduled_clip_ids(player);
        scene.redo();

        assert!(player_clips_while_removed.is_empty());
        assert_eq!(player_clips_after_undo, [first_clip, second_clip]);
        assert!(scene.scheduled_clip_ids(player).is_empty());
    }

    #[test]
    fn an_untouched_bake_clip_leaves_with_its_model_and_returns_as_a_bake() {
        let mut scene = RemovalScene::new(8);
        let model = scene.world.entity().with_name("model").build();
        let source_clip = scene.register_model_clip(model, "take");
        let baked_clip = scene.register_clip("take (baked)");
        scene
            .world
            .resource_mut::<ClipLibrary>()
            .adopt_bake_clip(baked_clip);
        scene.world.insert_component(
            model,
            SpringBake {
                baked_clip_id: baked_clip,
                source: SpringBakeSource::Clip(source_clip),
                baked_bone_ids: Vec::new(),
            },
        );

        scene.remove(&[model]);
        let is_bake_in_library_while_removed = scene
            .world
            .resource::<ClipLibrary>()
            .get(baked_clip)
            .is_some();
        scene.undo();

        assert!(!is_bake_in_library_while_removed);
        assert_eq!(
            scene.world.resource::<ClipLibrary>().origin(baked_clip),
            ClipOrigin::Bake
        );
        assert!(scene.world.has_component::<SpringBake>(model));
    }

    #[test]
    fn a_removed_mesh_keeps_its_slot_until_undo_puts_it_back() {
        let mut scene = RemovalScene::new(8);
        scene.graphics.meshes.push(MeshBuffer::default());
        scene.graphics.mesh_material_ids.push(0);
        let mesh_asset_id = scene.assets.add_mesh(MeshAsset::default());
        let mesh_entity = scene
            .world
            .entity()
            .with_name("mesh")
            .with_mesh(mesh_asset_id, 0)
            .build();

        let acceleration_after_removal = scene.remove(&[mesh_entity]);
        let is_slot_empty_while_removed = scene.graphics.is_mesh_released(0);
        let is_slot_kept_while_removed = scene.graphics.is_mesh_detached(0);
        let is_asset_held_while_removed = scene.assets.meshes.contains_key(&mesh_asset_id);
        let acceleration_after_undo = scene.undo();

        assert_eq!(acceleration_after_removal, AccelerationState::Stale);
        assert!(is_slot_empty_while_removed);
        assert!(is_slot_kept_while_removed);
        assert!(!is_asset_held_while_removed);
        assert_eq!(acceleration_after_undo, AccelerationState::Stale);
        assert!(!scene.graphics.is_mesh_released(0));
        assert!(scene.assets.meshes.contains_key(&mesh_asset_id));
    }

    #[test]
    fn a_vertex_upload_waiting_for_a_removed_mesh_waits_until_undo_puts_the_mesh_back() {
        let mut scene = RemovalScene::new(8);
        scene.graphics.meshes.push(MeshBuffer::default());
        scene.graphics.mesh_material_ids.push(0);
        let mesh_asset_id = scene.assets.add_mesh(MeshAsset::default());
        let mesh_entity = scene
            .world
            .entity()
            .with_name("mesh")
            .with_mesh(mesh_asset_id, 0)
            .build();

        let uploads_after_removal = {
            let mut edit = scene.edit();
            edit.gpu_work.stale_vertex_meshes.push(0);
            apply_entity_tree_removal(&mut edit, &[mesh_entity]);
            edit.gpu_work.stale_vertex_meshes
        };
        let uploads_after_undo = {
            let mut edit = scene.edit();
            apply_history_command(&mut edit, HistoryCommand::Undo);
            edit.gpu_work.stale_vertex_meshes
        };

        assert!(uploads_after_removal.is_empty());
        assert_eq!(uploads_after_undo, [0]);
    }

    #[test]
    fn the_history_holds_the_heap_memory_of_removed_components_until_undo() {
        let mut scene = RemovalScene::new(8);
        let generated = scene.world.entity().with_name("generated").build();
        scene.world.insert_component(
            generated,
            GeneratedGlb {
                bytes: vec![0; 4096],
            },
        );

        scene.remove(&[generated]);
        let held_while_removed = scene.world.resource::<EditHistory>().held_bytes();
        scene.undo();
        let held_after_undo = scene.world.resource::<EditHistory>().held_bytes();

        assert!(held_while_removed.cpu - held_after_undo.cpu >= 4096);
    }

    #[test]
    fn a_hidden_mask_waiting_for_a_removed_mesh_waits_until_undo_puts_the_mesh_back() {
        let mut scene = RemovalScene::new(8);
        scene.graphics.meshes.push(MeshBuffer::default());
        scene.graphics.mesh_material_ids.push(0);
        let mesh_asset_id = scene.assets.add_mesh(MeshAsset::default());
        let mesh_entity = scene
            .world
            .entity()
            .with_name("mesh")
            .with_mesh(mesh_asset_id, 0)
            .build();
        let mask_of_the_mesh = (0, vec![3, 4]);
        let mask_of_a_staying_mesh = (7, vec![1]);

        let masks_after_removal = {
            let mut edit = scene.edit();
            edit.gpu_work.stale_hidden_masks =
                vec![mask_of_the_mesh.clone(), mask_of_a_staying_mesh.clone()];
            apply_entity_tree_removal(&mut edit, &[mesh_entity]);
            edit.gpu_work.stale_hidden_masks
        };
        let masks_after_undo = {
            let mut edit = scene.edit();
            apply_history_command(&mut edit, HistoryCommand::Undo);
            edit.gpu_work.stale_hidden_masks
        };

        assert_eq!(masks_after_removal, [mask_of_a_staying_mesh]);
        assert_eq!(masks_after_undo, [mask_of_the_mesh]);
    }

    #[test]
    fn a_removal_that_leaves_the_history_hands_its_entities_over() {
        let mut scene = RemovalScene::new(1);
        let first = scene.world.entity().with_name("first").build();
        let second = scene.world.entity().with_name("second").build();

        scene.remove(&[first]);
        let released_while_held = scene
            .world
            .resource_mut::<EditHistory>()
            .take_released_detached();
        scene.remove(&[second]);
        let released = scene
            .world
            .resource_mut::<EditHistory>()
            .take_released_detached();

        assert!(released_while_held.is_empty());
        let [released_first] = released.as_slice() else {
            panic!("expected one released removal, got {released:?}");
        };
        assert_eq!(released_first.root_entities(), [first]);
    }

    #[test]
    fn an_undone_removal_that_leaves_the_history_holds_nothing_out_of_the_scene() {
        let mut scene = RemovalScene::new(8);
        let prop = scene.world.entity().with_name("prop").build();
        let other = scene.world.entity().with_name("other").build();

        scene.remove(&[prop]);
        scene.undo();
        scene.remove(&[other]);

        let released = scene
            .world
            .resource_mut::<EditHistory>()
            .take_released_detached();
        assert!(released.is_empty());
        assert!(scene.world.is_alive(prop));
    }
}
