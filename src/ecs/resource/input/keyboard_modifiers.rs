#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct KeyboardModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

crate::startup_resource!(KeyboardModifiers, Editor);
