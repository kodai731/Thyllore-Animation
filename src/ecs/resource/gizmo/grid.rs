use crate::ecs::component::{RenderInfo, StaticLineMesh};

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct GridGizmoData {
    pub mesh: StaticLineMesh,
    pub render_info: RenderInfo,
}
