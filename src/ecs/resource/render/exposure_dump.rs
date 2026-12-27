#[derive(Clone, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct ExposureDumpSink {
    pub path: String,
}

impl ExposureDumpSink {
    pub fn new(path: String) -> Self {
        Self { path }
    }
}
