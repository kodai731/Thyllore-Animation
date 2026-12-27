use super::ClipSchedule;
use crate::ecs::world::Entity;

/// On a model that loads again after its removal was undone: the schedules other entities had while
/// they played its clips, under the ids the clips had then.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AwaitedClipSchedules {
    pub schedules: Vec<(Entity, ClipSchedule)>,
}
