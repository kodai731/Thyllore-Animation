/// The name typed for the next expression preset to capture.
#[derive(Default)]
pub struct ExpressionCaptureState {
    pub capture_name: String,
}

crate::startup_resource!(ExpressionCaptureState, Editor);
