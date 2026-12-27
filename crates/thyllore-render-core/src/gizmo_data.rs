use thyllore_model_core::SkeletonId;

use crate::{
    BoneDisplayStyle, BoneDrawMode, GizmoDraggable, GizmoPosition, GizmoSelectable, LineMesh,
    MeshScale, RenderInfo, StaticLineMesh,
};

#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct BoneGizmoData {
    pub visible: bool,
    pub display_style: BoneDisplayStyle,
    pub draw_mode: BoneDrawMode,
    pub in_front: bool,
    pub distance_scaling_enabled: bool,
    pub distance_scaling_factor: f32,
    pub cached_skeleton_id: Option<SkeletonId>,
    pub mesh_scale: f32,

    pub stick_mesh: LineMesh,
    pub stick_render_info: RenderInfo,

    pub solid_mesh: LineMesh,
    pub solid_render_info: RenderInfo,

    pub wire_mesh: LineMesh,
    pub wire_render_info: RenderInfo,

    pub solid_depth_render_info: RenderInfo,
    pub wire_depth_render_info: RenderInfo,
    pub solid_occluded_render_info: RenderInfo,
    pub wire_occluded_render_info: RenderInfo,
}

impl Default for BoneGizmoData {
    fn default() -> Self {
        Self {
            visible: false,
            display_style: BoneDisplayStyle::default(),
            draw_mode: BoneDrawMode::default(),
            in_front: true,
            distance_scaling_enabled: false,
            distance_scaling_factor: 0.03,
            cached_skeleton_id: None,
            mesh_scale: 1.0,
            stick_mesh: LineMesh::default(),
            stick_render_info: RenderInfo::default(),
            solid_mesh: LineMesh::default(),
            solid_render_info: RenderInfo::default(),
            wire_mesh: LineMesh::default(),
            wire_render_info: RenderInfo::default(),
            solid_depth_render_info: RenderInfo::default(),
            wire_depth_render_info: RenderInfo::default(),
            solid_occluded_render_info: RenderInfo::default(),
            wire_occluded_render_info: RenderInfo::default(),
        }
    }
}

impl BoneGizmoData {
    /// `visible` is what the user chose; the gizmo is drawn only while there is a skeleton to show.
    pub fn shows_skeleton(&self) -> bool {
        self.visible && self.cached_skeleton_id.is_some()
    }
}

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct GridMeshData {
    pub mesh: StaticLineMesh,
    pub render_info: RenderInfo,
    pub scale: MeshScale,
    pub show_y_axis_grid: bool,
    pub xz_only_index_count: u32,
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct ConstraintGizmoData {
    pub visible: bool,
    pub wire_mesh: LineMesh,
    pub wire_render_info: RenderInfo,
}

impl Default for ConstraintGizmoData {
    fn default() -> Self {
        Self {
            visible: false,
            wire_mesh: LineMesh::default(),
            wire_render_info: RenderInfo::default(),
        }
    }
}

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct LightGizmoData {
    pub mesh: LineMesh,
    pub render_info: RenderInfo,
    pub position: GizmoPosition,
    pub selectable: GizmoSelectable,
    pub draggable: GizmoDraggable,
    pub drag_active: bool,
    pub vertical_lines: LineMesh,
    pub pending_uploads: usize,
}
