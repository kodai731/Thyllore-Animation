use std::collections::HashSet;

use crate::ecs::world::Entity;
use thyllore_anim_core::editable::{
    ClipInstanceId, ClipTrackIndex, KeyframeId, PropertyType, SourceClipId,
};
use thyllore_anim_core::BoneId;

pub use thyllore_anim_core::editable::SnapSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipPreview {
    Solo,
    Mix,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionModifier {
    Replace,
    Add,
    Toggle,
}

/// Which curve container inside the current clip a keyframe belongs to.
/// `Bone` addresses a `BoneTrack` property curve, `Scalar` addresses the
/// clip-level `scalar_curves` (identified by `PropertyType::Custom`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CurveTrackRef {
    Bone(BoneId),
    Scalar,
    Morph(usize),
}

impl CurveTrackRef {
    pub fn bone_id(self) -> Option<BoneId> {
        match self {
            CurveTrackRef::Bone(id) => Some(id),
            CurveTrackRef::Scalar | CurveTrackRef::Morph(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SelectedKeyframe {
    pub track: CurveTrackRef,
    pub property_type: PropertyType,
    pub keyframe_id: KeyframeId,
}

impl SelectedKeyframe {
    pub fn new(track: CurveTrackRef, property_type: PropertyType, keyframe_id: KeyframeId) -> Self {
        Self {
            track,
            property_type,
            keyframe_id,
        }
    }

    pub fn for_bone(bone_id: BoneId, property_type: PropertyType, keyframe_id: KeyframeId) -> Self {
        Self::new(CurveTrackRef::Bone(bone_id), property_type, keyframe_id)
    }
}

#[derive(Clone, Debug)]
pub struct ClipDragState {
    pub entity: Entity,
    pub instance_id: ClipInstanceId,
    pub drag_type: ClipDragType,
    pub original_value: f32,
    pub original_track: ClipTrackIndex,
    pub drag_start: [f32; 2],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipDragType {
    Move,
    TrimStart,
    TrimEnd,
}

/// Timeline-times a dragged clip block should be drawn at while the drag is
/// still in progress (before the commit event fires on release).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipDragPreview {
    pub entity: Entity,
    pub instance_id: ClipInstanceId,
    pub start_time: f32,
    pub end_time: f32,
}

/// A fit asked for before the timeline window measured its width waits for that width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZoomFit {
    #[default]
    Settled,
    AwaitingVisibleWidth,
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct TimelineState {
    pub current_clip_id: Option<SourceClipId>,
    pub preview: ClipPreview,
    pub current_time: f32,
    pub playing: bool,
    pub looping: bool,
    pub speed: f32,
    pub zoom_level: f32,
    pub scroll_offset: f32,
    pub last_visible_width: f32,
    pub zoom_fit: ZoomFit,
    pub pan_pending_delta_x: f32,
    pub selected_keyframes: HashSet<SelectedKeyframe>,
    pub expanded_tracks: HashSet<BoneId>,
    pub show_translation: bool,
    pub show_rotation: bool,
    pub show_scale: bool,
    pub target_entity: Option<Entity>,
    pub selected_clip_instance: Option<(Entity, ClipInstanceId)>,
    pub snap_settings: SnapSettings,
    /// Furthest end time any scheduled clip instance reaches, refreshed each
    /// frame. Lets the timeline range cover drag-extended instances whose
    /// source clip is shorter (or empty).
    pub schedule_extent_seconds: f32,
}

crate::startup_resource!(TimelineState, Editor);

impl TimelineState {
    pub fn new() -> Self {
        Self {
            current_clip_id: None,
            preview: ClipPreview::Solo,
            current_time: 0.0,
            playing: false,
            looping: true,
            speed: 1.0,
            zoom_level: 1.0,
            scroll_offset: 0.0,
            last_visible_width: 0.0,
            zoom_fit: ZoomFit::Settled,
            pan_pending_delta_x: 0.0,
            selected_keyframes: HashSet::new(),
            expanded_tracks: HashSet::new(),
            show_translation: true,
            show_rotation: true,
            show_scale: true,
            target_entity: None,
            selected_clip_instance: None,
            snap_settings: SnapSettings::default(),
            schedule_extent_seconds: 0.0,
        }
    }

    pub fn select_keyframe(&mut self, keyframe: SelectedKeyframe) {
        self.selected_keyframes.clear();
        self.selected_keyframes.insert(keyframe);
    }

    pub fn add_keyframe_to_selection(&mut self, keyframe: SelectedKeyframe) {
        self.selected_keyframes.insert(keyframe);
    }

    pub fn remove_keyframe_from_selection(&mut self, keyframe: &SelectedKeyframe) {
        self.selected_keyframes.remove(keyframe);
    }

    /// Stops showing `clip_id`, with the key selection and the track expansion made on it; false when
    /// the timeline shows another clip.
    pub fn stop_showing_clip(&mut self, clip_id: SourceClipId) -> bool {
        if self.current_clip_id != Some(clip_id) {
            return false;
        }

        self.current_clip_id = None;
        self.selected_keyframes.clear();
        self.expanded_tracks.clear();
        true
    }

    /// Shows `clip_id` in place of the clip on display, whose key selection and track expansion
    /// leave with it; returns the clip that was shown.
    pub fn replace_shown_clip(&mut self, clip_id: Option<SourceClipId>) -> Option<SourceClipId> {
        if self.current_clip_id == clip_id {
            return clip_id;
        }

        self.selected_keyframes.clear();
        self.expanded_tracks.clear();
        std::mem::replace(&mut self.current_clip_id, clip_id)
    }

    pub fn clear_selection(&mut self) {
        self.selected_keyframes.clear();
    }

    pub fn is_keyframe_selected(&self, keyframe: &SelectedKeyframe) -> bool {
        self.selected_keyframes.contains(keyframe)
    }

    pub fn is_track_expanded(&self, bone_id: BoneId) -> bool {
        self.expanded_tracks.contains(&bone_id)
    }

    pub fn expand_track(&mut self, bone_id: BoneId) {
        self.expanded_tracks.insert(bone_id);
    }

    pub fn collapse_track(&mut self, bone_id: BoneId) {
        self.expanded_tracks.remove(&bone_id);
    }

    pub fn set_time(&mut self, time: f32) {
        self.current_time = time.max(0.0);
    }
}

impl Default for TimelineState {
    fn default() -> Self {
        Self::new()
    }
}
