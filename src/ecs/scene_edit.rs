use crate::asset::AssetStorage;
use crate::ecs::resource::DetachedEntities;
use crate::ecs::world::World;
use thyllore_history_core::SceneFamily;
use thyllore_vulkan_core::resource::{DeviceFollowed, GraphicsResources};

/// What a history entry trades its state with. `App` rebuilds the acceleration structures once the
/// commands of the stage are applied, when an entry left them stale.
pub struct SceneEdit<'a> {
    pub world: &'a mut World,
    pub assets: &'a mut AssetStorage,
    pub graphics: &'a mut GraphicsResources,
    pub acceleration: AccelerationState,
}

/// Ordered by how much of the structures a rebuild replaces, so `max` is the state after both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum AccelerationState {
    #[default]
    Current,
    /// The vertices or the drawn triangles of a mesh changed.
    MeshesRewritten,
    /// Meshes left or joined the scene.
    Stale,
}

/// What the acceleration structures are built from, as far as a rebuild follows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct AccelerationInput {
    /// Counts the rebuilds the scene asked for.
    scene_requests: u64,
    /// Whether the instance of each GPU primitive of the scene is a procedural box.
    procedural_instances: Vec<bool>,
}

/// The acceleration structures as the scene needs them and as the device holds them.
#[derive(Debug, Default)]
pub struct SceneAcceleration {
    needed: AccelerationInput,
    structures: DeviceFollowed<AccelerationInput>,
    /// The largest rebuild asked for since the structures held what the scene needs.
    outstanding: AccelerationState,
}

impl SceneAcceleration {
    /// An edit left the structures in `asked`.
    pub fn ask(&mut self, asked: AccelerationState) {
        if asked == AccelerationState::Current {
            return;
        }

        self.needed.scene_requests += 1;
        self.outstanding = self.outstanding.max(asked);
    }

    /// The structures hold one instance per GPU primitive: another set of primitives leaves them stale.
    pub fn follow_gpu_primitives(&mut self, procedural_instances: Vec<bool>) {
        if self.needed.procedural_instances == procedural_instances {
            return;
        }

        self.needed.procedural_instances = procedural_instances;
        self.outstanding = AccelerationState::Stale;
    }

    /// The rebuild the device is asked for. One it refused is not owed until the scene needs another.
    pub fn owed(&mut self) -> Option<AccelerationState> {
        if self.structures.owes(&self.needed) {
            return Some(self.outstanding);
        }

        if *self.structures.applied() == self.needed {
            self.outstanding = AccelerationState::Current;
        }
        None
    }

    /// Takes what the device answered to a rebuild from the scene as it is needed now.
    pub fn settle<T, E>(&mut self, rebuilt: &Result<T, E>) {
        self.structures.settle(self.needed.clone(), rebuilt);
        if rebuilt.is_ok() {
            self.outstanding = AccelerationState::Current;
        }
    }
}

impl<'a> SceneEdit<'a> {
    pub fn new(
        world: &'a mut World,
        assets: &'a mut AssetStorage,
        graphics: &'a mut GraphicsResources,
    ) -> Self {
        Self {
            world,
            assets,
            graphics,
            acceleration: AccelerationState::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AccelerationState, SceneAcceleration};

    const REBUILT: Result<(), ()> = Ok(());
    const REFUSED: Result<(), ()> = Err(());

    #[test]
    fn a_refused_rebuild_is_not_owed_until_the_scene_asks_for_another() {
        let mut acceleration = SceneAcceleration::default();
        acceleration.ask(AccelerationState::Stale);
        acceleration.settle(&REFUSED);

        acceleration.ask(AccelerationState::Current);
        let owed_after_a_quiet_frame = acceleration.owed();
        acceleration.ask(AccelerationState::MeshesRewritten);

        assert_eq!(owed_after_a_quiet_frame, None);
        assert_eq!(acceleration.owed(), Some(AccelerationState::Stale));
    }

    #[test]
    fn a_refused_rebuild_for_joined_primitives_is_not_owed_while_the_same_primitives_stay() {
        let mut acceleration = SceneAcceleration::default();
        acceleration.follow_gpu_primitives(vec![true]);
        let owed_after_the_primitive_joined = acceleration.owed();
        acceleration.settle(&REFUSED);

        acceleration.follow_gpu_primitives(vec![true]);
        let owed_in_the_next_frame = acceleration.owed();
        acceleration.follow_gpu_primitives(vec![true, true]);

        assert_eq!(
            owed_after_the_primitive_joined,
            Some(AccelerationState::Stale)
        );
        assert_eq!(owed_in_the_next_frame, None);
        assert_eq!(acceleration.owed(), Some(AccelerationState::Stale));
    }

    #[test]
    fn a_rebuild_settles_every_request_before_it() {
        let mut acceleration = SceneAcceleration::default();
        acceleration.ask(AccelerationState::Stale);
        acceleration.follow_gpu_primitives(vec![true]);

        acceleration.settle(&REBUILT);
        let owed_after_the_rebuild = acceleration.owed();
        acceleration.ask(AccelerationState::MeshesRewritten);

        assert_eq!(owed_after_the_rebuild, None);
        assert_eq!(
            acceleration.owed(),
            Some(AccelerationState::MeshesRewritten)
        );
    }

    #[test]
    fn a_rebuild_nothing_asked_for_is_not_owed() {
        let mut acceleration = SceneAcceleration::default();

        acceleration.ask(AccelerationState::Current);

        assert_eq!(acceleration.owed(), None);
    }
}

pub struct SceneEditFamily;

impl SceneFamily for SceneEditFamily {
    type Scene<'a> = SceneEdit<'a>;
    type Detached = DetachedEntities;
}
