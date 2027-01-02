use std::collections::BTreeSet;
use std::ffi::c_void;
use std::mem::size_of;
use std::rc::Rc;

use crate::command::RRCommandPool;
use crate::core::RRDevice;
use crate::data::{Vertex, VertexData};
use crate::descriptor::ReflectedSetLayout;
use crate::resource::GpuResource;
use crate::resource::RRIndexBuffer;
use crate::resource::{
    create_image_view, create_texture_image_pixel, create_texture_sampler, image_memory_bytes,
};
use crate::types::Instance;
use crate::vulkan::*;
use glam::{Mat4, Vec3, Vec4};
use thyllore_model_core::{MeshMorph, SkeletonId, SkinData};
use thyllore_render_core::{MaterialUBO, ObjectUBO};

use crate::descriptor::{FrameDescriptorSet, MaterialId, MaterialManager, ObjectDescriptorSet};
use crate::resource::{DetachedMesh, MeshBuffer};

#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct NodeData {
    pub index: usize,
    pub name: String,
    pub parent_index: Option<usize>,
    pub local_transform: Mat4,
}

impl Default for NodeData {
    fn default() -> Self {
        Self {
            index: 0,
            name: String::new(),
            parent_index: None,
            local_transform: Mat4::IDENTITY,
        }
    }
}

pub struct TexturePixels<'a> {
    pub rgba: &'a [u8],
    pub width: u32,
    pub height: u32,
}

pub struct MeshSource<'a> {
    pub vertex_data: &'a VertexData,
    pub base_vertices: &'a [Vertex],
    pub skin_data: Option<&'a SkinData>,
    pub skeleton_id: Option<SkeletonId>,
    pub node_index: Option<usize>,
    pub texture: TexturePixels<'a>,
    pub material_name: &'a str,
    pub base_color_factor: [f32; 4],
    pub morph: &'a MeshMorph,
}

#[derive(Clone, Debug, Default)]
pub struct GraphicsResources {
    pub frame_set: FrameDescriptorSet,
    pub materials: MaterialManager,
    pub objects: ObjectDescriptorSet,
    /// Indexed by mesh index; a released mesh leaves an empty, undrawn slot that the next mesh takes.
    pub meshes: Vec<MeshBuffer>,
    pub mesh_material_ids: Vec<MaterialId>,
    released_mesh_slots: BTreeSet<usize>,
    /// The released slots a `DetachedMesh` still owns; no new mesh takes them.
    detached_mesh_slots: BTreeSet<usize>,
}

impl GraphicsResources {
    pub unsafe fn new(
        instance: &Instance,
        rrdevice: &RRDevice,
        swapchain_image_count: usize,
        max_objects: usize,
    ) -> anyhow::Result<Self> {
        let frame_set = FrameDescriptorSet::new(instance, rrdevice, swapchain_image_count)?;
        let materials = MaterialManager::new(rrdevice)?;
        let objects =
            ObjectDescriptorSet::new(instance, rrdevice, swapchain_image_count, max_objects)?;

        Ok(Self {
            frame_set,
            materials,
            objects,
            meshes: Vec::new(),
            mesh_material_ids: Vec::new(),
            released_mesh_slots: BTreeSet::new(),
            detached_mesh_slots: BTreeSet::new(),
        })
    }

    pub unsafe fn update_objects(
        &self,
        rrdevice: &RRDevice,
        image_index: usize,
        model: Mat4,
    ) -> anyhow::Result<()> {
        for mesh in &self.meshes {
            let object_ubo = ObjectUBO { model };
            self.objects
                .update(rrdevice, image_index, mesh.object_index, &object_ubo)?;
        }
        Ok(())
    }

    pub unsafe fn ensure_object_capacity(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        swapchain_image_count: usize,
        additional_meshes: usize,
    ) -> anyhow::Result<()> {
        let required_objects = self.objects.get_next_slot() + additional_meshes;

        self.objects
            .ensure_capacity(instance, rrdevice, swapchain_image_count, required_objects)
    }

    pub unsafe fn push_mesh(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        command_pool: &Rc<RRCommandPool>,
        source: &MeshSource,
    ) -> anyhow::Result<usize> {
        let released_slot = self
            .released_mesh_slots
            .difference(&self.detached_mesh_slots)
            .next()
            .copied();
        let mesh_index = released_slot.unwrap_or(self.meshes.len());

        let mut mesh = self.create_mesh_buffer(instance, rrdevice, command_pool, source)?;
        let material_id = match self.create_material(instance, rrdevice, &mesh, mesh_index, source)
        {
            Ok(material_id) => material_id,
            Err(error) => {
                mesh.destroy(rrdevice);
                return Err(error);
            }
        };
        mesh.object_index = match released_slot {
            Some(slot) => self.meshes[slot].object_index,
            None => self.objects.allocate_slot(),
        };

        match released_slot {
            Some(slot) => {
                self.meshes[slot] = mesh;
                self.mesh_material_ids[slot] = material_id;
                self.released_mesh_slots.remove(&slot);
            }
            None => {
                self.meshes.push(mesh);
                self.mesh_material_ids.push(material_id);
            }
        }
        Ok(mesh_index)
    }

    /// Destroys one mesh and its material; the caller guarantees the device is idle.
    pub unsafe fn release_mesh(&mut self, rrdevice: &RRDevice, mesh_index: usize) {
        if self.released_mesh_slots.contains(&mesh_index) {
            return;
        }
        let Some(mesh) = self.meshes.get_mut(mesh_index) else {
            return;
        };

        mesh.destroy(rrdevice);
        *mesh = empty_mesh_slot(mesh.object_index);
        self.materials
            .remove_material(rrdevice, self.mesh_material_ids[mesh_index]);
        self.released_mesh_slots.insert(mesh_index);
    }

    pub fn is_mesh_released(&self, mesh_index: usize) -> bool {
        self.released_mesh_slots.contains(&mesh_index)
    }

    /// Takes one mesh and its material out without destroying them. Its slot stays empty and undrawn
    /// until `restore_mesh` or `destroy_detached_mesh` is given the mesh.
    pub fn take_mesh(&mut self, mesh_index: usize) -> Option<DetachedMesh> {
        if self.released_mesh_slots.contains(&mesh_index) {
            return None;
        }
        let mesh = self.meshes.get_mut(mesh_index)?;

        let buffer = std::mem::replace(mesh, empty_mesh_slot(mesh.object_index));
        let material = self
            .materials
            .materials
            .remove(&self.mesh_material_ids[mesh_index]);
        self.released_mesh_slots.insert(mesh_index);
        self.detached_mesh_slots.insert(mesh_index);

        Some(DetachedMesh {
            mesh_index,
            buffer,
            material,
            material_layout: self.materials.layout.handle,
        })
    }

    pub fn is_mesh_detached(&self, mesh_index: usize) -> bool {
        self.detached_mesh_slots.contains(&mesh_index)
    }

    /// Puts a taken mesh back into the slot it left. A mesh whose slot is not waiting for it is handed back.
    pub fn restore_mesh(&mut self, mut detached: DetachedMesh) -> Result<(), DetachedMesh> {
        let mesh_index = detached.mesh_index;
        if !self.detached_mesh_slots.remove(&mesh_index) {
            return Err(detached);
        }

        self.released_mesh_slots.remove(&mesh_index);
        self.meshes[mesh_index] = std::mem::take(&mut detached.buffer);
        if let Some(material) = detached.material.take() {
            self.materials.materials.insert(material.id, material);
        }
        Ok(())
    }

    /// Destroys a taken mesh and frees its slot for the next mesh; the caller guarantees the device is idle.
    pub unsafe fn destroy_detached_mesh(
        &mut self,
        rrdevice: &RRDevice,
        mut detached: DetachedMesh,
    ) {
        detached.destroy_gpu(rrdevice);
        self.detached_mesh_slots.remove(&detached.mesh_index);
    }

    unsafe fn create_mesh_buffer(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        command_pool: &Rc<RRCommandPool>,
        source: &MeshSource,
    ) -> anyhow::Result<MeshBuffer> {
        let mut mesh = MeshBuffer::default();

        let pixels = source.texture.rgba.to_vec();
        (mesh.image, mesh.image_memory, mesh.mip_level) = create_texture_image_pixel(
            instance,
            rrdevice,
            command_pool,
            &pixels,
            source.texture.width,
            source.texture.height,
        )?;
        mesh.image_memory_bytes = image_memory_bytes(rrdevice, mesh.image);
        mesh.image_view = create_image_view(
            rrdevice,
            mesh.image,
            vk::Format::R8G8B8A8_SRGB,
            vk::ImageAspectFlags::COLOR,
            mesh.mip_level,
        )?;
        mesh.sampler = create_texture_sampler(rrdevice, mesh.mip_level)?;

        mesh.vertex_data = source.vertex_data.clone();
        mesh.morph = source.morph.clone();
        mesh.set_skin_data(source.skin_data.cloned());
        mesh.skeleton_id = source.skeleton_id;
        mesh.node_index = source.node_index;
        mesh.base_vertices = source.base_vertices.to_vec();
        mesh.base_colors = Some(
            mesh.vertex_data
                .vertices
                .iter()
                .map(|v| Vec4::from_array(v.color))
                .collect(),
        );

        mesh.create_vertex_buffers(instance, rrdevice, command_pool)?;
        mesh.index_buffer = RRIndexBuffer::new(
            instance,
            rrdevice,
            command_pool,
            (size_of::<u32>() * mesh.vertex_data.indices.len()) as u64,
            mesh.vertex_data.indices.as_ptr() as *const c_void,
            mesh.vertex_data.indices.len(),
        )?;

        Ok(mesh)
    }

    unsafe fn create_material(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        mesh: &MeshBuffer,
        mesh_index: usize,
        source: &MeshSource,
    ) -> anyhow::Result<MaterialId> {
        let [r, g, b, a] = source.base_color_factor;
        let properties = MaterialUBO {
            base_color: Vec4::new(r, g, b, a),
            ..MaterialUBO::default()
        };

        let material_id = self.materials.create_material_with_texture(
            instance,
            rrdevice,
            source.material_name,
            mesh.image_view(),
            mesh.sampler(),
            properties,
        )?;

        log!("Created material {} for mesh {}", material_id, mesh_index);
        Ok(material_id)
    }

    pub fn owes_vertex_upload(&mut self) -> bool {
        self.meshes.iter_mut().any(MeshBuffer::owes_vertex_upload)
    }

    /// The device could not be asked: no upload that waits is asked of it again for the same geometry.
    pub fn refuse_stale_mesh_vertices(&mut self) {
        for mesh in &mut self.meshes {
            mesh.refuse_vertex_upload();
        }
    }

    /// Uploads the vertices of every mesh whose rest geometry was rewritten since its last upload.
    pub unsafe fn upload_stale_mesh_vertices(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        command_pool: &RRCommandPool,
    ) -> anyhow::Result<()> {
        let mut first_refusal = Ok(());
        for mesh in &mut self.meshes {
            if mesh.owes_vertex_upload() {
                let uploaded = mesh.upload_vertices(instance, rrdevice, command_pool);
                first_refusal = first_refusal.and(uploaded);
            }
        }
        first_refusal
    }

    pub fn get_material_id(&self, mesh_index: usize) -> Option<MaterialId> {
        self.mesh_material_ids.get(mesh_index).copied()
    }

    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }

    pub fn get_layouts(&self) -> [&ReflectedSetLayout; 3] {
        [
            &self.frame_set.layout,
            &self.materials.layout,
            &self.objects.layout,
        ]
    }

    pub fn get_layouts_without_material(&self) -> [&ReflectedSetLayout; 2] {
        [&self.frame_set.layout, &self.objects.layout]
    }

    pub fn calculate_model_bounds(&self) -> Option<(Vec3, Vec3, Vec3)> {
        if self.meshes.is_empty() {
            return None;
        }

        let mut min = Vec3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut max = Vec3::new(f32::MIN, f32::MIN, f32::MIN);
        let mut has_vertices = false;

        for mesh in &self.meshes {
            for vertex in &mesh.posed_geometry() {
                has_vertices = true;
                min.x = min.x.min(vertex.pos.x);
                min.y = min.y.min(vertex.pos.y);
                min.z = min.z.min(vertex.pos.z);
                max.x = max.x.max(vertex.pos.x);
                max.y = max.y.max(vertex.pos.y);
                max.z = max.z.max(vertex.pos.z);
            }
        }

        if !has_vertices {
            return None;
        }

        let center = Vec3::new(
            (min.x + max.x) * 0.5,
            (min.y + max.y) * 0.5,
            (min.z + max.z) * 0.5,
        );

        log!("Model bounds: min=({:.2}, {:.2}, {:.2}), max=({:.2}, {:.2}, {:.2}), center=({:.2}, {:.2}, {:.2})",
            min.x, min.y, min.z, max.x, max.y, max.z, center.x, center.y, center.z);

        Some((min, max, center))
    }

    pub unsafe fn destroy(&mut self, rrdevice: &RRDevice) {
        for mesh in &mut self.meshes {
            mesh.destroy(rrdevice);
        }
        self.meshes.clear();
        self.mesh_material_ids.clear();

        self.frame_set.destroy(rrdevice);
        self.materials.destroy(rrdevice);
        self.objects.destroy(rrdevice);
    }

    pub unsafe fn clear_meshes(&mut self, rrdevice: &RRDevice) {
        for mesh in &mut self.meshes {
            mesh.destroy(rrdevice);
        }
        self.meshes.clear();
        self.mesh_material_ids.clear();
        self.released_mesh_slots.clear();
        self.detached_mesh_slots.clear();
    }
}

fn empty_mesh_slot(object_index: usize) -> MeshBuffer {
    let mut empty_slot = MeshBuffer::default();
    empty_slot.object_index = object_index;
    empty_slot.render_to_gbuffer = false;
    empty_slot
}

impl GpuResource for GraphicsResources {
    unsafe fn destroy_gpu(&mut self, rrdevice: &RRDevice) {
        self.destroy(rrdevice);
    }

    fn is_destroyed(&self) -> bool {
        self.meshes.is_empty()
            && self.frame_set.layout.is_destroyed()
            && self.materials.layout.is_destroyed()
            && self.objects.layout.is_destroyed()
    }
}
