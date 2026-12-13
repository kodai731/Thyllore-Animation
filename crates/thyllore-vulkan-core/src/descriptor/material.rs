use std::collections::HashMap;

use vulkanalia::prelude::v1_0::*;

use crate::core::RRDevice;
use crate::descriptor::shader_bindings::model;
use crate::descriptor::SetRole;
use crate::descriptor::{ReflectedLayoutSpec, ReflectedSetLayout};
use crate::resource::RRImage;
use crate::resource::{Placement, UniformBuffer};
use crate::types::Instance;
use thyllore_render_core::MaterialUBO;

pub type MaterialId = u32;

#[derive(Clone, Debug)]
pub struct Material {
    pub id: MaterialId,
    pub name: String,
    pub(crate) descriptor_set: vk::DescriptorSet,
    pub textures: Vec<RRImage>,
    pub uniform_buffer: UniformBuffer<MaterialUBO>,
    pub properties: MaterialUBO,
}

impl Material {
    #[inline]
    pub fn descriptor_set(&self) -> crate::types::DescriptorSet {
        crate::types::DescriptorSet(self.descriptor_set)
    }
}

#[derive(Clone, Debug, Default)]
pub struct MaterialManager {
    pub layout: ReflectedSetLayout,
    pub materials: HashMap<MaterialId, Material>,
    next_id: MaterialId,
}

impl MaterialManager {
    pub unsafe fn new(rrdevice: &RRDevice) -> anyhow::Result<Self> {
        let layout = ReflectedSetLayout::create(rrdevice, &Self::layout_spec())?;

        Ok(Self {
            layout,
            materials: HashMap::new(),
            next_id: 0,
        })
    }

    pub fn layout_spec() -> ReflectedLayoutSpec {
        ReflectedLayoutSpec::shared(SetRole::Material)
    }

    pub unsafe fn create_material(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        name: &str,
        texture: RRImage,
        properties: MaterialUBO,
    ) -> anyhow::Result<MaterialId> {
        self.create_material_with_texture(
            instance,
            rrdevice,
            name,
            texture.image_view(),
            texture.sampler(),
            properties,
        )
    }

    pub unsafe fn create_material_with_texture(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        name: &str,
        image_view: crate::types::ImageView,
        sampler: crate::types::Sampler,
        properties: MaterialUBO,
    ) -> anyhow::Result<MaterialId> {
        let descriptor_set = self.layout.allocate_set(rrdevice)?;

        let uniform_buffer = UniformBuffer::new(instance, rrdevice, 1, Placement::HostMapped)?;
        uniform_buffer.write_slot(rrdevice, 0, &properties)?;

        self.layout
            .writer(descriptor_set)
            .image(
                model::TEX_SAMPLER,
                image_view.raw(),
                sampler.raw(),
                vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            )?
            .uniform(model::MATERIAL, &uniform_buffer, 0)?
            .apply(rrdevice);

        let id = self.next_id;
        self.next_id += 1;

        let material = Material {
            id,
            name: name.to_string(),
            descriptor_set,
            textures: vec![],
            uniform_buffer,
            properties,
        };

        self.materials.insert(id, material);
        Ok(id)
    }

    pub fn get(&self, id: MaterialId) -> Option<&Material> {
        self.materials.get(&id)
    }

    /// The caller guarantees the device is idle: the set goes back to the allocator for reuse.
    pub unsafe fn remove_material(&mut self, rrdevice: &RRDevice, id: MaterialId) {
        let Some(mut material) = self.materials.remove(&id) else {
            return;
        };

        material.uniform_buffer.destroy(&rrdevice.device());
        self.layout.release_set(rrdevice, material.descriptor_set);
    }

    /// The caller guarantees the device is idle: the sets go back to the allocator for reuse.
    pub unsafe fn clear_materials(&mut self, rrdevice: &RRDevice) {
        for material in self.materials.values_mut() {
            material.uniform_buffer.destroy(&rrdevice.device());
            self.layout.release_set(rrdevice, material.descriptor_set);
        }

        self.materials.clear();
        self.next_id = 0;
    }

    pub unsafe fn destroy(&mut self, rrdevice: &RRDevice) {
        let device = &rrdevice.device();
        for material in self.materials.values_mut() {
            material.uniform_buffer.destroy(device);
        }
        self.layout.destroy(rrdevice);
    }
}
