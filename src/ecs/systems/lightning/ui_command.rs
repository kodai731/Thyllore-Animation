#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum LightningUiCommand {
    #[edit_label("Add lightning target")]
    AddTarget,
    #[edit_label("Clear lightning target")]
    ClearTarget,
    #[edit_label("Add lightning waypoint")]
    AddWaypoint,
    #[edit_label("Remove lightning waypoint")]
    RemoveWaypoint(usize),
}
