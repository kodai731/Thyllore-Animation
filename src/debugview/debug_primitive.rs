use crate::app::App;
use crate::ecs::events::DebugPrimitiveKind;
use crate::ecs::systems::{find_debug_primitives_awaiting_mesh, spawn_debug_primitive_entity};
use crate::ecs::world::{Children, Entity};
use anyhow::Result;
use glam::Vec3;
use thyllore_vulkan_core::core::CommandState;

impl App {
    pub unsafe fn spawn_debug_primitive(&mut self, kind: DebugPrimitiveKind) -> Result<()> {
        log!("Spawning debug primitive: {:?}", kind);
        let position = default_debug_primitive_position(kind);
        let entity = spawn_debug_primitive_entity(
            &mut self.data.ecs_world,
            debug_primitive_part_name(kind),
            kind,
            position,
        );
        self.attach_debug_primitive_meshes(entity, kind)?;

        msg_info!(
            "Debug primitive spawned: {:?} at ({:.1}, {:.1}, {:.1})",
            kind,
            position.x,
            position.y,
            position.z
        );
        Ok(())
    }

    /// A debug primitive a scene or an undo restored keeps its entity; the GPU mesh is built here.
    pub unsafe fn spawn_pending_debug_primitives(&mut self) {
        for (entity, kind) in find_debug_primitives_awaiting_mesh(&self.data.ecs_world) {
            if let Err(e) = self.attach_debug_primitive_meshes(entity, kind) {
                log_error!("Failed to build debug primitive {:?}: {:?}", kind, e);
            }
        }
    }

    /// An entity left without a mesh would be built again every frame, so a failed build removes it.
    unsafe fn attach_debug_primitive_meshes(
        &mut self,
        entity: Entity,
        kind: DebugPrimitiveKind,
    ) -> Result<()> {
        let load_result = match kind {
            DebugPrimitiveKind::Cube => thyllore_importer_core::primitive::build_cube_model(1.0),
            DebugPrimitiveKind::Sphere => {
                thyllore_importer_core::primitive::build_uv_sphere_model(0.6, 32, 16)
            }
            DebugPrimitiveKind::Floor => thyllore_importer_core::primitive::build_box_model(
                12.0,
                0.2,
                12.0,
                [0.8, 0.8, 0.8, 1.0],
            ),
        };

        let attached = self.rebuild_scene(|gpu, swapchain, world, assets| {
            crate::ecs::systems::model_load_systems::append_meshes_to_entity(
                &load_result,
                debug_primitive_part_name(kind),
                entity,
                gpu,
                swapchain,
                world,
                assets,
            )
        });
        let world = &mut self.data.ecs_world;
        if attached.is_err() && !world.has_component::<Children>(entity) {
            world.despawn(entity);
        }

        attached
    }

    pub unsafe fn delete_entities(&mut self, entities: &[u64]) -> Result<()> {
        self.rrdevice.wait_idle()?;

        let command_pool = self.resource::<CommandState>().pool.clone();
        let (mut gpu, world, assets) =
            self.data
                .scene_parts(&self.instance, &self.rrdevice, &command_pool);

        for &entity in entities {
            crate::ecs::systems::model_load_systems::release_entity_contents(
                entity, &mut gpu, world, assets,
            )?;
            world.despawn(entity);
        }
        crate::ecs::systems::rebuild_scene_acceleration(&mut gpu, world, assets)?;

        log!("Deleted {} entities with GPU cleanup", entities.len());
        Ok(())
    }
}

fn debug_primitive_part_name(kind: DebugPrimitiveKind) -> &'static str {
    match kind {
        DebugPrimitiveKind::Cube => "Cube",
        DebugPrimitiveKind::Sphere => "Sphere",
        DebugPrimitiveKind::Floor => "Floor",
    }
}

fn default_debug_primitive_position(kind: DebugPrimitiveKind) -> Vec3 {
    match kind {
        DebugPrimitiveKind::Cube => Vec3::new(3.0, 0.5, 0.0),
        DebugPrimitiveKind::Sphere => Vec3::new(-3.0, 0.6, 0.0),
        DebugPrimitiveKind::Floor => Vec3::new(0.0, -1.6, 0.0),
    }
}
