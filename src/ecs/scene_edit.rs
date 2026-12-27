use crate::asset::AssetStorage;
use crate::ecs::world::World;
use thyllore_history_core::SceneFamily;
use thyllore_vulkan_core::resource::GraphicsResources;

/// What a history entry trades its state with. GPU work an entry causes is noted here and done by `App` once
/// the history commands of the frame are applied.
pub struct SceneEdit<'a> {
    pub world: &'a mut World,
    pub assets: &'a mut AssetStorage,
    pub graphics: &'a mut GraphicsResources,
    /// Slots of the graphics mesh list whose vertices an entry rewrote.
    pub stale_vertex_meshes: Vec<usize>,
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
            stale_vertex_meshes: Vec::new(),
        }
    }
}

pub struct SceneEditFamily;

impl SceneFamily for SceneEditFamily {
    type Scene<'a> = SceneEdit<'a>;
}
