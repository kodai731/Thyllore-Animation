#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct ClipBrowserState {
    pub filter_text: String,
}

crate::startup_resource!(ClipBrowserState, Editor);
