pub(crate) mod components;
pub(crate) mod systems;

pub use components::motion_spec::{MotionSide, MotionSpec};
pub use components::pose_table::{
    BodyRegion, MotionDef, MotionPose, NamedPose, PoseAxis, PoseEntry, PoseSide, PoseTable,
    RoleKey, SettleDef, SETTLE_MAX_FRAMES,
};
pub use systems::compose_motion::{compose_motion, settle_requests, SeedKey, SettleRequest};
