use crate::asset::AssetStorage;
use crate::ecs::resource::DetachedEntities;
use crate::ecs::world::World;
use thyllore_history_core::SceneFamily;
use thyllore_vulkan_core::resource::GraphicsResources;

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

/// The rebuild the acceleration structures owe the scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccelerationDebt {
    #[default]
    Settled,
    Owed(AccelerationState),
    /// The device refused the rebuild; it is owed again once the scene asks for another.
    Refused(AccelerationState),
}

impl AccelerationDebt {
    pub fn asked_for(self, asked: AccelerationState) -> Self {
        if asked == AccelerationState::Current {
            return self;
        }

        let outstanding = match self {
            Self::Settled => AccelerationState::Current,
            Self::Owed(state) | Self::Refused(state) => state,
        };
        Self::Owed(asked.max(outstanding))
    }

    pub fn owed(self) -> Option<AccelerationState> {
        match self {
            Self::Owed(state) => Some(state),
            Self::Settled | Self::Refused(_) => None,
        }
    }

    pub fn refused_by_device(self) -> Self {
        match self {
            Self::Owed(state) => Self::Refused(state),
            Self::Settled | Self::Refused(_) => self,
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
    use super::{AccelerationDebt, AccelerationState};

    #[test]
    fn a_refused_rebuild_is_not_owed_until_the_scene_asks_for_another() {
        let refused = AccelerationDebt::Settled
            .asked_for(AccelerationState::Stale)
            .refused_by_device();
        let after_a_quiet_frame = refused.asked_for(AccelerationState::Current);
        let after_an_edit = refused.asked_for(AccelerationState::MeshesRewritten);

        assert_eq!(after_a_quiet_frame.owed(), None);
        assert_eq!(after_an_edit.owed(), Some(AccelerationState::Stale));
    }

    #[test]
    fn a_rebuild_nothing_asked_for_is_not_owed() {
        let debt = AccelerationDebt::Settled.asked_for(AccelerationState::Current);

        assert_eq!(debt, AccelerationDebt::Settled);
    }
}

pub struct SceneEditFamily;

impl SceneFamily for SceneEditFamily {
    type Scene<'a> = SceneEdit<'a>;
    type Detached = DetachedEntities;
}
