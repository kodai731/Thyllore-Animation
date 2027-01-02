/// The imgui window that owned keyboard focus when the last frame's UI was built.
#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct UiFocusState {
    pub focused_window: Option<String>,
}

crate::startup_resource!(UiFocusState, Editor);
