use thyllore_anim_core::editable::{
    ClipGroup, ClipGroupId, ClipInstance, ClipInstanceId, SourceClipId,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipSchedule {
    pub instances: Vec<ClipInstance>,
    pub groups: Vec<ClipGroup>,
    pub next_instance_id: ClipInstanceId,
    pub next_group_id: ClipGroupId,
}

impl ClipSchedule {
    pub fn new() -> Self {
        Self {
            instances: Vec::new(),
            groups: Vec::new(),
            next_instance_id: 1,
            next_group_id: 1,
        }
    }

    pub fn first_instance(&self) -> Option<&ClipInstance> {
        self.instances.first()
    }

    /// `reloaded` pairs the id a clip had before its model's release with the id it has now.
    /// `false` when an instance plays a clip the load did not bring back; it keeps the id it had.
    pub fn rebind_clips(&mut self, reloaded: &[(SourceClipId, Option<SourceClipId>)]) -> bool {
        let mut is_every_clip_back = true;

        for instance in &mut self.instances {
            let reloaded_clip = reloaded
                .iter()
                .find(|(released_id, _)| *released_id == instance.source_id);
            match reloaded_clip {
                Some((_, Some(reloaded_id))) => instance.source_id = *reloaded_id,
                Some((_, None)) => is_every_clip_back = false,
                None => {}
            }
        }

        is_every_clip_back
    }
}
