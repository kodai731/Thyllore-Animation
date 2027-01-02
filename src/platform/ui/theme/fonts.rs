use imgui::FontId;

#[derive(Clone, Copy, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct UiFonts {
    pub body: FontId,
    pub heading: FontId,
}
