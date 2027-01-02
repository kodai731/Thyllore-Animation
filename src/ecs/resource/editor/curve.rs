use std::collections::HashSet;

use super::pose_library::PoseLibrary;
use super::timeline::CurveTrackRef;
use thyllore_anim_core::editable::{
    BezierHandle, EditableAnimationClip, KeyframeId, PropertyType, SourceClipId, TweenKind,
};
use thyllore_anim_core::BoneId;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CurveEditorTarget {
    Bone(BoneId),
    /// Clip-level scalar curves (`PropertyType::Custom`), e.g. flame parameters.
    Scalars,
    Morph(usize),
}

#[derive(Clone, Debug)]
pub struct CurveSelectedKeyframe {
    pub property_type: PropertyType,
    pub keyframe_id: KeyframeId,
    pub original_time: f32,
    pub original_value: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TangentHandleType {
    In,
    Out,
}

#[derive(Clone, Debug)]
pub struct TweenSession {
    pub kind: TweenKind,
    pub factor: f32,
}

#[derive(Clone, Debug)]
pub struct DraggingTangent {
    pub property_type: PropertyType,
    pub keyframe_id: KeyframeId,
    pub handle_type: TangentHandleType,
    pub original_handle: BezierHandle,
}

#[derive(Clone, Debug)]
pub enum CurveInteractionMode {
    Idle,
    DraggingKeyframe {
        axis_lock: Option<AxisLock>,
    },
    ScrubbingRuler,
    Panning {
        start_mouse_pos: [f32; 2],
        start_offset: [f32; 2],
    },
    DraggingTangent(DraggingTangent),
    BoxSelecting {
        start: [f32; 2],
        mode: BoxSelectMode,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisLock {
    Time,
    Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxSelectMode {
    Replace,
    Add,
    Invert,
}

impl Default for CurveInteractionMode {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameRequest {
    Selected,
    All,
    Playhead,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CurveValueDisplay {
    #[default]
    Actual,
    Normalized,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CurveViewMode {
    #[default]
    Curves,
    Dopesheet,
}

impl CurveViewMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Curves => Self::Dopesheet,
            Self::Dopesheet => Self::Curves,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CurveEditorPlacement {
    #[default]
    TimelineTab,
    Window,
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct CurveEditorState {
    pub is_open: bool,
    pub placement: CurveEditorPlacement,
    pub selected_target: Option<CurveEditorTarget>,
    pub visible_curves: HashSet<PropertyType>,
    pub selected_keyframes: Vec<CurveSelectedKeyframe>,
    pub selection_anchor: Option<(PropertyType, KeyframeId)>,
    pub interaction: CurveInteractionMode,
    pub drag_start_mouse_pos: [f32; 2],
    pub zoom_x: f32,
    pub zoom_y: f32,
    pub view_time_offset: f32,
    pub view_value_offset: f32,
    pub view_val_range: f32,
    pub view_duration: f32,
    pub view_initialized: bool,
    pub context_menu_keyframe: Option<CurveSelectedKeyframe>,
    pub context_menu_click_time: f32,
    pub context_menu_click_value: f32,
    pub needs_focus: bool,
    pub frame_request: Option<FrameRequest>,
    pub value_display: CurveValueDisplay,
    pub view_mode: CurveViewMode,
    pub selected_pose_id: Option<SourceClipId>,
    pub time_field: String,
    pub value_field: String,
    pub tween: Option<TweenSession>,
}

crate::startup_resource!(CurveEditorState, Editor);

impl CurveEditorState {
    pub fn selected_bone_id(&self) -> Option<BoneId> {
        match self.selected_target {
            Some(CurveEditorTarget::Bone(id)) => Some(id),
            _ => None,
        }
    }

    pub fn select_bone(&mut self, bone_id: BoneId) {
        self.selected_target = Some(CurveEditorTarget::Bone(bone_id));
    }

    /// Opens the editor on `clip`, keeping the selected bone when the clip still animates it and
    /// falling back to the clip's first track otherwise.
    pub fn open_for_clip(&mut self, clip: Option<&EditableAnimationClip>) {
        self.is_open = true;
        self.needs_focus = true;
        let selected_bone_exists = clip
            .zip(self.selected_bone_id())
            .is_some_and(|(clip, id)| clip.tracks.contains_key(&id));

        if !selected_bone_exists {
            if let Some(first_bone_id) = clip.and_then(|clip| clip.tracks.keys().min().copied()) {
                self.select_bone(first_bone_id);
            }
        }
        self.view_initialized = false;
    }

    /// `None` once the selected pose left the library.
    pub fn selected_pose(&self, poses: &PoseLibrary) -> Option<SourceClipId> {
        self.selected_pose_id.filter(|id| poses.contains(*id))
    }

    pub fn select_scalars(&mut self) {
        self.selected_target = Some(CurveEditorTarget::Scalars);
    }

    pub fn select_morph(&mut self, index: usize) {
        self.selected_target = Some(CurveEditorTarget::Morph(index));
    }

    pub fn selected_track_ref(&self) -> Option<CurveTrackRef> {
        match self.selected_target {
            Some(CurveEditorTarget::Bone(id)) => Some(CurveTrackRef::Bone(id)),
            Some(CurveEditorTarget::Scalars) => Some(CurveTrackRef::Scalar),
            Some(CurveEditorTarget::Morph(i)) => Some(CurveTrackRef::Morph(i)),
            None => None,
        }
    }
}

impl Default for CurveEditorState {
    fn default() -> Self {
        let mut visible_curves = HashSet::new();
        visible_curves.insert(PropertyType::TranslationX);
        visible_curves.insert(PropertyType::TranslationY);
        visible_curves.insert(PropertyType::TranslationZ);
        visible_curves.insert(PropertyType::RotationX);
        visible_curves.insert(PropertyType::RotationY);
        visible_curves.insert(PropertyType::RotationZ);

        Self {
            is_open: false,
            placement: CurveEditorPlacement::TimelineTab,
            selected_target: None,
            visible_curves,
            selected_keyframes: Vec::new(),
            selection_anchor: None,
            interaction: CurveInteractionMode::Idle,
            drag_start_mouse_pos: [0.0, 0.0],
            zoom_x: 1.0,
            zoom_y: 1.0,
            view_time_offset: 0.0,
            view_value_offset: 0.0,
            view_val_range: 2.0,
            view_duration: 2.0,
            view_initialized: false,
            context_menu_keyframe: None,
            context_menu_click_time: 0.0,
            context_menu_click_value: 0.0,
            needs_focus: false,
            frame_request: None,
            value_display: CurveValueDisplay::default(),
            view_mode: CurveViewMode::default(),
            selected_pose_id: None,
            time_field: String::new(),
            value_field: String::new(),
            tween: None,
        }
    }
}

type SelectedBone = Option<u32>;

thyllore_scene_core::declare_scene_format! {
    component: CurveEditorState,
    record: CurveEditorSceneRecord,
    items {
        key: "curve_editor",
        snapshot: curve_editor_parameter_snapshot,
        scalars: CURVE_EDITOR_SCALAR_PARAMS,
        ui: CURVE_EDITOR_UI_PARAMS,
        overwrite: overwrite_curve_editor_persisted_fields,
    },
    persisted {
        is_open: bool {
            get: |e| e.is_open,
            set: |e, v| {
                e.is_open = v;
                e.needs_focus = v;
            },
        },
        selected_bone: SelectedBone {
            get: |e| e.selected_bone_id(),
            set: |e, v| {
                if let Some(bone_id) = v {
                    e.select_bone(bone_id);
                }
            },
        },
    },
    runtime {},
}

crate::scene_resource!(CurveEditorState);
