use anyhow::{anyhow, ensure, Result};

use crate::ecs::resource::{ClipLibrary, RemovedClip};
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::HistoryEntry;

#[derive(Debug)]
enum ClipPresenceState {
    Present,
    Absent(RemovedClip),
}

/// The creation of a clip: takes the clip out of the library and puts it back under the same id.
#[derive(Debug)]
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
            state: ClipPresenceState::Absent(removed),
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
            ClipPresenceState::Absent(_) => ensure!(
                !is_in_library,
                "the library already holds a clip {}",
                self.clip_id
            ),
        }
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let mut library = scene.world.resource_mut::<ClipLibrary>();

        self.state = match std::mem::replace(&mut self.state, ClipPresenceState::Present) {
            ClipPresenceState::Present => {
                let removed = library
                    .remove(self.clip_id)
                    .ok_or_else(|| anyhow!("clip {} is not in the library", self.clip_id))?;
                ClipPresenceState::Absent(removed)
            }
            ClipPresenceState::Absent(removed) => {
                library.restore(self.clip_id, removed);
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
}
