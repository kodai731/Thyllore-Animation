use anyhow::Result;
use vulkanalia::prelude::v1_0::*;

use crate::core::RRDevice;
use crate::resource::create_buffer;
use crate::types::Instance;
use crate::vulkan::*;
use thyllore_math_core::GpuMat4;

/// Per-instance hit shading record; repr(C) matches `shaders/include/hit_shading_record.slang` (192 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HitShadingRecord {
    pub geometry_address: u64,
    pub index_address: u64,
    pub effect_data_address: u64,
    pub attribute_address: u64,
    pub model: GpuMat4,
    pub normal_matrix: GpuMat4,
    pub base_color: [f32; 4],
    pub params: [f32; 4],
}

impl HitShadingRecord {
    pub fn default_record() -> Self {
        Self {
            geometry_address: 0,
            index_address: 0,
            effect_data_address: 0,
            attribute_address: 0,
            model: GpuMat4::ZERO,
            normal_matrix: GpuMat4::ZERO,
            base_color: [1.0, 1.0, 1.0, 1.0],
            params: [0.0; 4],
        }
    }
}
/// HitShadingTable: a storage buffer holding an array of `HitShadingRecord`.
#[derive(Clone, Debug)]
pub struct HitShadingTable {
    pub(crate) buffer: vk::Buffer,
    pub(crate) memory: vk::DeviceMemory,
    pub capacity: usize,
}

impl HitShadingTable {
    #[inline]
    pub fn buffer(&self) -> crate::types::Buffer {
        crate::types::Buffer(self.buffer)
    }

    /// Create a new HitShadingTable with capacity for `capacity` instances.
    pub unsafe fn new(instance: &Instance, rrdevice: &RRDevice, capacity: usize) -> Result<Self> {
        let size = (std::mem::size_of::<HitShadingRecord>() * capacity) as vk::DeviceSize;

        let (buffer, memory) = create_buffer(
            instance,
            rrdevice,
            size,
            vk::BufferUsageFlags::STORAGE_BUFFER
                | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS
                | vk::BufferUsageFlags::TRANSFER_DST,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;

        Ok(Self {
            buffer,
            memory,
            capacity,
        })
    }

    /// Writes `records` over the records from `first_record` on, via memory mapping.
    pub unsafe fn upload(
        &self,
        rrdevice: &RRDevice,
        first_record: usize,
        records: &[HitShadingRecord],
    ) -> Result<()> {
        anyhow::ensure!(
            first_record + records.len() <= self.capacity,
            "hit shading records {}..{} exceed the table of {}",
            first_record,
            first_record + records.len(),
            self.capacity
        );
        let record_size = std::mem::size_of::<HitShadingRecord>();
        let data_len = records.len() * record_size;
        let data = std::slice::from_raw_parts(records.as_ptr() as *const u8, data_len);

        let mapped = rrdevice.device().map_memory(
            self.memory,
            (first_record * record_size) as vk::DeviceSize,
            data.len() as vk::DeviceSize,
            vk::MemoryMapFlags::empty(),
        )?;

        std::ptr::copy_nonoverlapping(data.as_ptr(), mapped as *mut u8, data.len());

        rrdevice.device().unmap_memory(self.memory);

        Ok(())
    }

    /// Records the copy of one record from `staged_record` into the table: the device orders it after
    /// the reads of the frames submitted before, which a write through the mapping is not.
    pub(crate) unsafe fn record_staged_record_copy(
        &self,
        rrdevice: &RRDevice,
        command_buffer: vk::CommandBuffer,
        staged_record: vk::Buffer,
        record_index: usize,
    ) -> Result<()> {
        anyhow::ensure!(
            record_index < self.capacity,
            "hit shading record {} exceeds the table of {}",
            record_index,
            self.capacity
        );
        let record_size = std::mem::size_of::<HitShadingRecord>() as vk::DeviceSize;
        let region = vk::BufferCopy::builder()
            .src_offset(0)
            .dst_offset(record_index as vk::DeviceSize * record_size)
            .size(record_size);

        rrdevice
            .device()
            .cmd_copy_buffer(command_buffer, staged_record, self.buffer, &[region]);

        Ok(())
    }

    /// Destroy the underlying buffer and memory.
    pub unsafe fn destroy(mut self, rrdevice: &RRDevice) {
        if self.buffer != vk::Buffer::null() {
            rrdevice.device().destroy_buffer(self.buffer, None);
            self.buffer = vk::Buffer::null();
        }
        if self.memory != vk::DeviceMemory::null() {
            rrdevice.device().free_memory(self.memory, None);
            self.memory = vk::DeviceMemory::null();
        }
    }
}
