use super::ServerWait;
use crate::ecs::world::Entity;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoRigStatus {
    Idle,
    WaitingForServer,
    Rigging,
    Previewing,
    Error,
}

#[derive(thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct AutoRigState {
    pub status: AutoRigStatus,
    pub rigged_glb_data: Option<Vec<u8>>,
    pub error_message: Option<String>,
    pub joint_count: Option<u32>,
    pub bone_count: Option<u32>,
    pub generation_time_ms: Option<f32>,
    pub source_glb_data: Option<Vec<u8>>,
    pub target_entity: Option<Entity>,
    pub server_wait: ServerWait,
}

impl Default for AutoRigState {
    fn default() -> Self {
        Self {
            status: AutoRigStatus::Idle,
            rigged_glb_data: None,
            error_message: None,
            joint_count: None,
            bone_count: None,
            generation_time_ms: None,
            source_glb_data: None,
            target_entity: None,
            server_wait: ServerWait::default(),
        }
    }
}

#[cfg(feature = "auto-rig")]
crate::startup_resource!(AutoRigState, CoreResources);
