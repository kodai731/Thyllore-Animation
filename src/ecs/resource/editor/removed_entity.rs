use std::rc::Rc;

use crate::ecs::component::{ClipSchedule, ClipScheduleRecord};
use crate::ecs::world::{Entity, Transform, Visible};
use crate::hooks::entity_removal::KeptComponent;
use crate::scene::SceneEntity;

/// What a removal took of one scene entity, enough to put it back under the id it had.
#[derive(Clone, Debug)]
pub struct RemovedEntity {
    pub entity: Entity,
    /// The scene form without its clip schedule, which `clip_schedule` holds.
    pub scene_entity: SceneEntity,
    /// The schedule with the library id of each user clip, so clips of one name stay apart.
    pub clip_schedule: Option<ClipScheduleRecord>,
    /// The entity it was a child of; its transform is in that entity's space.
    pub parent: Option<Entity>,
    pub transform: Option<Transform>,
    pub visible: Option<Visible>,
    /// The spawn hook key of the feature the entity is an instance of.
    pub effect_key: Option<&'static str>,
    /// What features keep on the entity at runtime, which its scene form does not hold.
    pub runtime_components: Vec<Rc<dyn KeptComponent>>,
    /// The schedules of the entities that stay and play clips this entity's model file brought,
    /// as they were before the removal took those clips out of them.
    pub schedules_playing_its_clips: Vec<(Entity, ClipSchedule)>,
}
