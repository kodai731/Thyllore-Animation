use crate::asset::AssetStorage;
use crate::ecs::resource::{DetachedEntities, MeshMasks};
use crate::ecs::world::World;
use thyllore_history_core::SceneFamily;
use thyllore_vulkan_core::resource::GraphicsResources;

/// What a history entry trades its state with. GPU work an entry causes is noted here and done by `App` once
/// the commands of the stage are applied.
pub struct SceneEdit<'a> {
    pub world: &'a mut World,
    pub assets: &'a mut AssetStorage,
    pub graphics: &'a mut GraphicsResources,
    pub gpu_work: SceneGpuWork,
}

/// The GPU work a scene edit leaves for `App`.
#[derive(Debug, Default)]
pub struct SceneGpuWork {
    /// Slots of the graphics mesh list whose vertices an entry rewrote.
    pub stale_vertex_meshes: Vec<usize>,
    /// The hidden triangles of the mesh slots whose index buffers an entry rewrote, in the order of the
    /// rewrites.
    pub stale_hidden_masks: MeshMasks,
    pub acceleration: AccelerationState,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccelerationState {
    #[default]
    Current,
    /// Meshes left or joined the scene.
    Stale,
}

impl SceneGpuWork {
    pub fn is_none(&self) -> bool {
        self.stale_vertex_meshes.is_empty()
            && self.stale_hidden_masks.is_empty()
            && self.acceleration == AccelerationState::Current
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
            gpu_work: SceneGpuWork::default(),
        }
    }
}

pub struct SceneEditFamily;

impl SceneFamily for SceneEditFamily {
    type Scene<'a> = SceneEdit<'a>;
    type Detached = DetachedEntities;
}
