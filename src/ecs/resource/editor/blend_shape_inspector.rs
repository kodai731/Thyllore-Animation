#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct BlendShapeInspectorState {
    pub search: String,
    pub mirror_edit: bool,
}

crate::startup_resource!(BlendShapeInspectorState, Editor);
