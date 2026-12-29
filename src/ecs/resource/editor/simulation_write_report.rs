use std::collections::HashSet;

/// The saved resources a simulation phase was already reported to write, as (phase, type key).
#[derive(Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct SimulationWriteReport {
    pub reported: HashSet<(&'static str, &'static str)>,
}

crate::startup_resource!(SimulationWriteReport, Editor);
