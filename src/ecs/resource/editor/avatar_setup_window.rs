#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct AvatarSetupWindowState {
    pub is_open: bool,
}

crate::startup_resource!(AvatarSetupWindowState, Editor);
