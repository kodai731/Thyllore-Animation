use std::collections::HashSet;

/// The recorded types a simulation phase was already reported to write, as (phase, type name).
#[derive(Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct SimulationWriteReport {
    pub reported: HashSet<(&'static str, &'static str)>,
}

crate::startup_resource!(SimulationWriteReport, Editor);
