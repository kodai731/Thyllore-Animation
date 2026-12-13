#[derive(Clone, Debug, Default)]
pub struct AvatarSetupWindowState {
    pub is_open: bool,
}

crate::startup_resource!(AvatarSetupWindowState, Editor);
