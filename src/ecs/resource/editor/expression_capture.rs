/// The name typed for the next expression preset to capture.
#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct ExpressionCaptureState {
    pub capture_name: String,
}

crate::startup_resource!(ExpressionCaptureState, Editor);
