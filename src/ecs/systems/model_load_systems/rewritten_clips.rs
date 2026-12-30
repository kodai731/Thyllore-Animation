use crate::ecs::resource::{ClipEdit, ClipLibrary, ClipRevision};
use crate::ecs::world::World;
use thyllore_anim_core::editable::SourceClipId;

/// The user clips as a load found them: the load binds their tracks to the bones it brings.
pub(super) struct UserClipsBeforeLoad(Vec<(SourceClipId, ClipRevision)>);

impl UserClipsBeforeLoad {
    pub(super) fn copy(world: &World) -> Self {
        let Some(library) = world.get_resource::<ClipLibrary>() else {
            return Self(Vec::new());
        };

        Self(
            library
                .user_clip_ids()
                .into_iter()
                .filter_map(|clip_id| Some((clip_id, library.revision(clip_id)?)))
                .collect(),
        )
    }

    /// An edit for each clip that stayed in the library and is no longer as the load found it.
    pub(super) fn into_edits_of_rewritten_clips(
        self,
        world: &World,
        description: &'static str,
    ) -> Vec<ClipEdit> {
        let Some(library) = world.get_resource::<ClipLibrary>() else {
            return Vec::new();
        };

        self.0
            .into_iter()
            .filter(|(clip_id, clip_before)| {
                library
                    .get(*clip_id)
                    .is_some_and(|clip| *clip != clip_before.clip)
            })
            .map(|(clip_id, clip_before)| ClipEdit::new(clip_id, clip_before, description))
            .collect()
    }
}
