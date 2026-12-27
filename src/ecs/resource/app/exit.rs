/// Set by any system that wants the event loop to stop after the current frame.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct AppExit {
    requested: bool,
}

crate::startup_resource!(AppExit, Editor);

impl AppExit {
    pub fn request(&mut self) {
        self.requested = true;
    }

    pub fn is_requested(&self) -> bool {
        self.requested
    }
}
