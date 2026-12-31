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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccelerationState {
    #[default]
    Current,
    /// Meshes left or joined the scene.
    Stale,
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

pub struct SceneEditFamily;

impl SceneFamily for SceneEditFamily {
    type Scene<'a> = SceneEdit<'a>;
    type Detached = DetachedEntities;
}
