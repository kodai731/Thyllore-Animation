#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct PointerCapture {
    pub active: bool,
}

crate::startup_resource!(PointerCapture, Editor);
