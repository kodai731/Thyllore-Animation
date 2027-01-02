#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct ImGuiInputCapture {
    pub wants_mouse: bool,
    pub wants_keyboard: bool,
}

crate::startup_resource!(ImGuiInputCapture, Editor);
