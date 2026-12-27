use serde::{Deserialize, Serialize};
use thyllore_anim_core::editable::SourceClipId;

/// A clip schedule as a scene file holds it; on an entity it is the schedule that waits for its clips.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipScheduleRecord {
    pub instances: Vec<ClipInstanceRecord>,
    #[serde(default)]
    pub groups: Vec<ClipGroupRecord>,
}

impl ClipScheduleRecord {
    /// `reloaded` pairs the id a clip had before its model's release with the id it has now.
    pub fn rebind_library_clips(&mut self, reloaded: &[(SourceClipId, Option<SourceClipId>)]) {
        for instance in &mut self.instances {
            let reloaded_id = reloaded
                .iter()
                .find(|(released_id, _)| Some(*released_id) == instance.clip.library_clip)
                .and_then(|(_, reloaded_id)| *reloaded_id);
            if reloaded_id.is_some() {
                instance.clip.library_clip = reloaded_id;
            }
        }
    }
}

/// Enum fields are held by name: a scene value cannot carry a unit variant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipInstanceRecord {
    pub clip: ScheduledClipRef,
    pub track: usize,
    pub start_time: f32,
    pub clip_in: f32,
    pub clip_out: f32,
    pub speed: f32,
    pub cycle_count: f32,
    pub weight: f32,
    pub blend_mode: String,
    pub extrapolation: String,
    pub ease_in: String,
    pub ease_out: String,
    pub muted: bool,
}

/// A clip named as the scene finds it again: by its file, by name when it was never saved, or by
/// name among the clips the entity's own model file brings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledClipRef {
    pub clip: String,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub brought_by_model: bool,
    /// Which of the clips of this name the model file brings, counted in the order of the file.
    #[serde(default)]
    pub same_name_position: usize,
    /// The library clip the record was taken from; it names the clip while the library still holds it.
    #[serde(skip)]
    pub library_clip: Option<SourceClipId>,
    /// The file of another model brought the clip, so a scene file cannot name it.
    #[serde(skip)]
    pub brought_by_another_model: bool,
}

/// A group names its instances by their position in `ClipScheduleRecord::instances`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipGroupRecord {
    pub name: String,
    pub instances: Vec<usize>,
    pub muted: bool,
    pub weight: f32,
}
