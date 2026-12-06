use std::path::Path;
use std::rc::Rc;

use anyhow::Result;
use thyllore_avatar_core::material::resolve_remapped_texture;

use crate::ecs::systems::load_model_texture_remap;
use thyllore_importer_core::{resolve_mesh_texture, DecodedTextureFiles, ModelLoadResult};
use thyllore_vulkan_core::command::RRCommandPool;
use thyllore_vulkan_core::core::RRDevice;
use thyllore_vulkan_core::core::RRSwapchain;
use thyllore_vulkan_core::resource::GraphicsResources;
use thyllore_vulkan_core::resource::{MeshSource, TexturePixels};
use thyllore_vulkan_core::types::Instance;

pub(super) unsafe fn upload_model_meshes(
    load_result: &ModelLoadResult,
    model_path: &str,
    instance: &Instance,
    device: &RRDevice,
    command_pool: &Rc<RRCommandPool>,
    swapchain: &RRSwapchain,
    graphics: &mut GraphicsResources,
) -> Result<Vec<usize>> {
    graphics.ensure_object_capacity(
        instance,
        device,
        swapchain.swapchain_images().len(),
        load_result.meshes.len(),
    )?;

    let texture_remap = load_model_texture_remap(model_path);
    let mut decoded_files = DecodedTextureFiles::new();
    let mut mesh_indices = Vec::with_capacity(load_result.meshes.len());

    for loaded_mesh in &load_result.meshes {
        let remapped_file = resolve_remapped_texture(
            &texture_remap,
            &loaded_mesh.material_name,
            Path::new(model_path),
        );
        let texture = resolve_mesh_texture(
            loaded_mesh,
            Path::new(model_path),
            remapped_file,
            &mut decoded_files,
        );
        let source = MeshSource {
            vertex_data: &loaded_mesh.vertex_data,
            base_vertices: &loaded_mesh.local_vertices,
            skin_data: loaded_mesh.skin_data.as_ref(),
            skeleton_id: loaded_mesh.skeleton_id,
            node_index: loaded_mesh.node_index,
            texture: TexturePixels {
                rgba: &texture.data,
                width: texture.width,
                height: texture.height,
            },
            material_name: &loaded_mesh.material_name,
            base_color_factor: loaded_mesh.base_color_factor,
            morph: &loaded_mesh.morph,
        };
        match graphics.push_mesh(instance, device, command_pool, &source) {
            Ok(mesh_index) => mesh_indices.push(mesh_index),
            Err(error) => {
                release_meshes(device, graphics, &mesh_indices)?;
                return Err(error);
            }
        }
    }

    Ok(mesh_indices)
}

unsafe fn release_meshes(
    device: &RRDevice,
    graphics: &mut GraphicsResources,
    mesh_indices: &[usize],
) -> Result<()> {
    device.wait_idle()?;
    for mesh_index in mesh_indices {
        graphics.release_mesh(device, *mesh_index);
    }
    Ok(())
}
