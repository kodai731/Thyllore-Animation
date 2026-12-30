use anyhow::{anyhow, ensure, Result};

use crate::ecs::resource::{BakedHumanoidClips, ClipLibrary, RemovedClip, TimelineState};
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::HistoryEntry;

#[derive(Debug, thyllore_history_core::HeldMemory)]
enum ClipPresenceState {
    Present,
    Absent {
        clip: RemovedClip,
        was_shown_in_timeline: bool,
    },
}

/// The creation of a clip: takes the clip out of the library and puts it back under the same id.
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct ClipPresence {
    clip_id: SourceClipId,
    state: ClipPresenceState,
    description: &'static str,
}

impl ClipPresence {
    pub fn added(clip_id: SourceClipId, description: &'static str) -> Self {
        Self {
            clip_id,
            state: ClipPresenceState::Present,
            description,
        }
    }

    /// The clip left the library; the entry holds it.
    pub fn removed(clip_id: SourceClipId, removed: RemovedClip, description: &'static str) -> Self {
        Self {
            clip_id,
            state: ClipPresenceState::Absent {
                clip: removed,
                was_shown_in_timeline: false,
            },
            description,
        }
    }

    pub fn clip_id(&self) -> SourceClipId {
        self.clip_id
    }
}

impl HistoryEntry<SceneEditFamily> for ClipPresence {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        let is_in_library = scene
            .world
            .resource::<ClipLibrary>()
            .get(self.clip_id)
            .is_some();

        match self.state {
            ClipPresenceState::Present => {
                ensure!(is_in_library, "clip {} is not in the library", self.clip_id)
            }
            ClipPresenceState::Absent { .. } => ensure!(
                !is_in_library,
                "the library already holds a clip {}",
                self.clip_id
            ),
        }
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let mut library = scene.world.resource_mut::<ClipLibrary>();
        let mut timeline = scene.world.get_resource_mut::<TimelineState>();

        self.state = match std::mem::replace(&mut self.state, ClipPresenceState::Present) {
            ClipPresenceState::Present => {
                let clip = library
                    .remove(self.clip_id)
                    .ok_or_else(|| anyhow!("clip {} is not in the library", self.clip_id))?;
                let was_shown_in_timeline = timeline
                    .as_mut()
                    .is_some_and(|timeline| timeline.stop_showing_clip(self.clip_id));
                if let Some(mut baked_clips) = scene.world.get_resource_mut::<BakedHumanoidClips>()
                {
                    baked_clips.release_source(self.clip_id, scene.assets);
                }

                ClipPresenceState::Absent {
                    clip,
                    was_shown_in_timeline,
                }
            }
            ClipPresenceState::Absent {
                clip,
                was_shown_in_timeline,
            } => {
                library.restore(self.clip_id, clip);
                if let Some(timeline) = timeline.as_mut().filter(|_| was_shown_in_timeline) {
                    timeline.current_clip_id.get_or_insert(self.clip_id);
                }

                ClipPresenceState::Present
            }
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetStorage;
    use crate::ecs::resource::{EditHistory, HistoryCommand};
    use crate::ecs::systems::clip_library_register_and_activate;
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::world::World;
    use thyllore_anim_core::editable::EditableAnimationClip;

    #[test]
    fn undo_takes_an_added_clip_out_of_the_library_and_redo_puts_it_back_under_its_id() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        let mut library = ClipLibrary::new();
        let clip_id = clip_library_register_and_activate(
            &mut library,
            &mut assets,
            EditableAnimationClip::new(0, "added".to_string()),
        );
        world.insert_resource(library);
        world
            .resource_mut::<EditHistory>()
            .record(ClipPresence::added(clip_id, "add clip"));

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let is_in_library_after_undo = world.resource::<ClipLibrary>().get(clip_id).is_some();
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert!(!is_in_library_after_undo);
        assert_eq!(
            world
                .resource::<ClipLibrary>()
                .get(clip_id)
                .map(|clip| clip.name.as_str()),
            Some("added")
        );
        assert!(world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn undo_of_the_clip_the_timeline_shows_clears_the_timeline_and_redo_shows_the_clip_again() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        let mut library = ClipLibrary::new();
        let clip_id = clip_library_register_and_activate(
            &mut library,
            &mut assets,
            EditableAnimationClip::new(0, "baked".to_string()),
        );
        world.insert_resource(library);
        world.insert_resource(TimelineState {
            current_clip_id: Some(clip_id),
            ..TimelineState::new()
        });
        world
            .resource_mut::<EditHistory>()
            .record(ClipPresence::added(clip_id, "bake"));

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let shown_after_undo = world.resource::<TimelineState>().current_clip_id;
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(shown_after_undo, None);
        assert_eq!(
            world.resource::<TimelineState>().current_clip_id,
            Some(clip_id)
        );
    }

    #[test]
    fn undo_of_an_added_clip_releases_what_was_baked_from_it() {
        use crate::asset::AnimationClipAsset;
        use crate::ecs::resource::BakedHumanoidClip;
        use thyllore_anim_core::editable::clip_to_animation;

        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        let mut library = ClipLibrary::new();
        let clip_id = clip_library_register_and_activate(
            &mut library,
            &mut assets,
            EditableAnimationClip::new(0, "resampled".to_string()),
        );
        world.insert_resource(library);
        let baked_clip = EditableAnimationClip::new(0, "baked".to_string());
        let baked_asset_id = assets.add_animation_clip(AnimationClipAsset {
            id: 0,
            clip: clip_to_animation(&baked_clip),
        });
        let model_entity = world.spawn();
        let mut baked_clips = BakedHumanoidClips::default();
        baked_clips.by_key.insert(
            (clip_id, model_entity),
            BakedHumanoidClip {
                fps: 30,
                asset_id: baked_asset_id,
                clip: baked_clip,
            },
        );
        world.insert_resource(baked_clips);
        world
            .resource_mut::<EditHistory>()
            .record(ClipPresence::added(clip_id, "resample"));

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        assert!(world.resource::<BakedHumanoidClips>().by_key.is_empty());
        assert!(!assets.animation_clips.contains_key(&baked_asset_id));
    }
}
