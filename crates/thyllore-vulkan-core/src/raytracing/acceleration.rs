use crate::command::*;
use crate::core::*;
use crate::raytracing::{BlasGeometry, GpuPrimitive, ProceduralRefit};
use crate::resource::GpuResource;
use crate::resource::{HitShadingRecord, HitShadingTable};
use crate::types::Instance;
use crate::vulkan::*;
use anyhow::Result;
use thyllore_math_core::{AffineRows3x4, GpuMat4};
use thyllore_render_core::FRAMES_IN_FLIGHT;
use vulkanalia::vk::KhrAccelerationStructureExtension;

#[derive(Clone, Debug, Default)]
pub struct RRBLAS {
    pub(crate) acceleration_structure: Option<vk::AccelerationStructureKHR>,
    pub(crate) buffer: Option<vk::Buffer>,
    pub(crate) buffer_memory: Option<vk::DeviceMemory>,
    pub(crate) device_address: vk::DeviceAddress,
    update_scratch: Option<DeviceBuffer>,
    refit_inputs: [Option<ProceduralRefitInput>; FRAMES_IN_FLIGHT],
    pub(crate) transform: vk::TransformMatrixKHR,
}

impl RRBLAS {
    pub fn set_transform_rows(&mut self, rows: [[f32; 4]; 3]) {
        self.transform = vk::TransformMatrixKHR { matrix: rows };
    }

    #[inline]
    pub fn transform(&self) -> crate::types::TransformMatrix {
        crate::types::TransformMatrix(self.transform)
    }

    #[inline]
    pub fn device_address(&self) -> crate::types::DeviceAddress {
        self.device_address
    }

    #[inline]
    pub fn acceleration_structure(&self) -> Option<crate::types::AccelerationStructure> {
        self.acceleration_structure
            .map(crate::types::AccelerationStructure)
    }
}

/// The buffers of one triangle mesh that a hit shader reads through the hit shading table.
#[derive(Clone, Copy, Debug)]
pub struct HitMeshBuffers {
    pub geometry_buffer: crate::types::Buffer,
    pub attribute_buffer: crate::types::Buffer,
    pub index_buffer: crate::types::Buffer,
}

#[derive(Clone, Debug, Default)]
pub struct RRTLAS {
    pub(crate) acceleration_structure: Option<vk::AccelerationStructureKHR>,
    pub(crate) buffer: Option<vk::Buffer>,
    pub(crate) buffer_memory: Option<vk::DeviceMemory>,
    update_scratch: Option<DeviceBuffer>,
    instances_bufs: [Option<DeviceBuffer>; FRAMES_IN_FLIGHT],
}

impl RRTLAS {
    #[inline]
    pub fn acceleration_structure(&self) -> Option<crate::types::AccelerationStructure> {
        self.acceleration_structure
            .map(crate::types::AccelerationStructure)
    }
}

#[derive(Clone, Debug, Default)]
struct DeviceBuffer {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    address: vk::DeviceAddress,
    size: vk::DeviceSize,
}

impl DeviceBuffer {
    fn buffer_size(&self) -> vk::DeviceSize {
        self.size
    }
}

/// What the refit of a procedural BLAS reads in one frame slot: the box, and the hit record the
/// frame's commands copy into the hit shading table.
#[derive(Clone, Debug)]
struct ProceduralRefitInput {
    aabb: DeviceBuffer,
    hit_record: DeviceBuffer,
}

#[derive(Clone, Debug)]
pub struct RRAccelerationStructure {
    pub blas_list: Vec<RRBLAS>,
    pub procedural_blas: Vec<RRBLAS>,
    pub tlas: RRTLAS,
    pub hit_shading_table: Option<HitShadingTable>,
}

unsafe fn allocate_device_buffer(
    instance: &Instance,
    rrdevice: &RRDevice,
    size: vk::DeviceSize,
    usage: vk::BufferUsageFlags,
    memory_flags: vk::MemoryPropertyFlags,
) -> Result<DeviceBuffer> {
    let device = &rrdevice.device();

    let buffer_info = vk::BufferCreateInfo::builder().size(size).usage(usage);
    let buffer = device.create_buffer(&buffer_info, None)?;
    let memory_requirements = device.get_buffer_memory_requirements(buffer);

    let memory_type_index = get_memory_type_index(
        instance,
        rrdevice.physical_device,
        memory_flags,
        memory_requirements,
    )?;

    let mut allocate_flags_info =
        vk::MemoryAllocateFlagsInfo::builder().flags(vk::MemoryAllocateFlags::DEVICE_ADDRESS);

    let memory_info = vk::MemoryAllocateInfo::builder()
        .allocation_size(memory_requirements.size)
        .memory_type_index(memory_type_index)
        .push_next(&mut allocate_flags_info);

    let memory = device.allocate_memory(&memory_info, None)?;
    device.bind_buffer_memory(buffer, memory, 0)?;

    let address = rrdevice.buffer_address(buffer);

    Ok(DeviceBuffer {
        buffer,
        memory,
        address,
        size,
    })
}

unsafe fn destroy_device_buffer(device: &vulkanalia::Device, buf: &DeviceBuffer) {
    device.destroy_buffer(buf.buffer, None);
    device.free_memory(buf.memory, None);
}

unsafe fn record_as_build(
    device: &vulkanalia::Device,
    command_buffer: vk::CommandBuffer,
    build_info: &vk::AccelerationStructureBuildGeometryInfoKHRBuilder,
    primitive_count: u32,
) {
    let build_range_info = vk::AccelerationStructureBuildRangeInfoKHR::builder()
        .primitive_count(primitive_count)
        .primitive_offset(0)
        .first_vertex(0)
        .transform_offset(0)
        .build();
    let build_range_infos = [build_range_info];

    device.cmd_build_acceleration_structures_khr(
        command_buffer,
        std::slice::from_ref(build_info),
        &[&build_range_infos[0]],
    );
}

unsafe fn execute_as_build(
    rrdevice: &RRDevice,
    rrcommand_pool: &RRCommandPool,
    build_info: &vk::AccelerationStructureBuildGeometryInfoKHRBuilder,
    primitive_count: u32,
) -> Result<()> {
    with_single_time_commands(rrdevice, rrcommand_pool.command_pool, |cmd| {
        record_as_build(rrdevice.device(), cmd, build_info, primitive_count);
        Ok(())
    })
}

unsafe fn create_acceleration_structure_with_buffer(
    instance: &Instance,
    rrdevice: &RRDevice,
    size: vk::DeviceSize,
    as_type: vk::AccelerationStructureTypeKHR,
) -> Result<(vk::AccelerationStructureKHR, vk::Buffer, vk::DeviceMemory)> {
    let as_buf = allocate_device_buffer(
        instance,
        rrdevice,
        size,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_STORAGE_KHR
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        vk::MemoryPropertyFlags::DEVICE_LOCAL,
    )?;

    let as_create_info = vk::AccelerationStructureCreateInfoKHR::builder()
        .buffer(as_buf.buffer)
        .size(size)
        .type_(as_type);

    let acceleration_structure = rrdevice
        .device()
        .create_acceleration_structure_khr(&as_create_info, None)?;

    Ok((acceleration_structure, as_buf.buffer, as_buf.memory))
}

fn build_triangle_geometry(
    vertex_buffer_address: vk::DeviceAddress,
    vertex_count: u32,
    vertex_stride: u32,
    index_buffer_address: vk::DeviceAddress,
) -> vk::AccelerationStructureGeometryKHR {
    let triangles = vk::AccelerationStructureGeometryTrianglesDataKHR::builder()
        .vertex_format(vk::Format::R32G32B32_SFLOAT)
        .vertex_data(vk::DeviceOrHostAddressConstKHR {
            device_address: vertex_buffer_address,
        })
        .vertex_stride(vertex_stride as vk::DeviceSize)
        .max_vertex(vertex_count - 1)
        .index_type(vk::IndexType::UINT32)
        .index_data(vk::DeviceOrHostAddressConstKHR {
            device_address: index_buffer_address,
        })
        .build();

    vk::AccelerationStructureGeometryKHR::builder()
        .geometry_type(vk::GeometryTypeKHR::TRIANGLES)
        .geometry(vk::AccelerationStructureGeometryDataKHR { triangles })
        .flags(vk::GeometryFlagsKHR::OPAQUE)
        .build()
}

fn build_aabb_geometry(aabb_address: vk::DeviceAddress) -> vk::AccelerationStructureGeometryKHR {
    vk::AccelerationStructureGeometryKHR::builder()
        .geometry_type(vk::GeometryTypeKHR::AABBS)
        .geometry(vk::AccelerationStructureGeometryDataKHR {
            aabbs: vk::AccelerationStructureGeometryAabbsDataKHR::builder()
                .data(vk::DeviceOrHostAddressConstKHR {
                    device_address: aabb_address,
                })
                .stride(AABB_SIZE)
                .build(),
        })
        .flags(vk::GeometryFlagsKHR::OPAQUE)
        .build()
}

const AABB_SIZE: vk::DeviceSize = std::mem::size_of::<vk::AabbPositionsKHR>() as vk::DeviceSize;

unsafe fn allocate_aabb_input(instance: &Instance, rrdevice: &RRDevice) -> Result<DeviceBuffer> {
    allocate_device_buffer(
        instance,
        rrdevice,
        AABB_SIZE,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )
}

unsafe fn allocate_hit_record_input(
    instance: &Instance,
    rrdevice: &RRDevice,
) -> Result<DeviceBuffer> {
    allocate_device_buffer(
        instance,
        rrdevice,
        HIT_RECORD_SIZE,
        vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )
}

unsafe fn allocate_procedural_refit_input(
    instance: &Instance,
    rrdevice: &RRDevice,
) -> Result<ProceduralRefitInput> {
    let aabb = allocate_aabb_input(instance, rrdevice)?;

    match allocate_hit_record_input(instance, rrdevice) {
        Ok(hit_record) => Ok(ProceduralRefitInput { aabb, hit_record }),
        Err(error) => {
            destroy_device_buffer(rrdevice.device(), &aabb);
            Err(error)
        }
    }
}

const HIT_RECORD_SIZE: vk::DeviceSize = std::mem::size_of::<HitShadingRecord>() as vk::DeviceSize;

unsafe fn write_input<T: Copy>(rrdevice: &RRDevice, input: &DeviceBuffer, value: T) -> Result<()> {
    let mapped = rrdevice.device().map_memory(
        input.memory,
        0,
        std::mem::size_of::<T>() as vk::DeviceSize,
        vk::MemoryMapFlags::empty(),
    )? as *mut T;
    mapped.write(value);
    rrdevice.device().unmap_memory(input.memory);

    Ok(())
}

fn procedural_hit_record(primitive: &GpuPrimitive) -> HitShadingRecord {
    HitShadingRecord {
        geometry_address: 0,
        index_address: 0,
        effect_data_address: primitive.effect_data_address,
        attribute_address: 0,
        model: GpuMat4::from_mat4(primitive.model),
        normal_matrix: GpuMat4::normal_matrix_of(primitive.model),
        base_color: primitive.base_color,
        params: primitive.params,
    }
}

unsafe fn fill_instances_buffer(
    rrdevice: &RRDevice,
    buf: &DeviceBuffer,
    instances_size: vk::DeviceSize,
    blas_list: &[RRBLAS],
    procedural_blas: &[RRBLAS],
) -> Result<()> {
    let ptr =
        rrdevice
            .device()
            .map_memory(buf.memory, 0, instances_size, vk::MemoryMapFlags::empty())?
            as *mut vk::AccelerationStructureInstanceKHR;

    let mesh_count = blas_list.len();
    let total = mesh_count + procedural_blas.len();
    let mut instances: Vec<vk::AccelerationStructureInstanceKHR> = Vec::with_capacity(total);

    for (i, blas) in blas_list.iter().enumerate() {
        instances.push(vk::AccelerationStructureInstanceKHR {
            transform: blas.transform,
            instance_custom_index_and_mask: vk::Bitfield24_8::new(i as u32, 0xFF),
            instance_shader_binding_table_record_offset_and_flags: vk::Bitfield24_8::new(0, 0),
            acceleration_structure_reference: blas.device_address,
        });
    }

    for (j, blas) in procedural_blas.iter().enumerate() {
        instances.push(vk::AccelerationStructureInstanceKHR {
            transform: blas.transform,
            instance_custom_index_and_mask: vk::Bitfield24_8::new((mesh_count + j) as u32, 0xFF),
            instance_shader_binding_table_record_offset_and_flags: vk::Bitfield24_8::new(1, 0),
            acceleration_structure_reference: blas.device_address,
        });
    }

    std::ptr::copy_nonoverlapping(instances.as_ptr(), ptr, instances.len());
    rrdevice.device().unmap_memory(buf.memory);

    Ok(())
}

unsafe fn upload_instances_buffer(
    instance: &Instance,
    rrdevice: &RRDevice,
    blas_list: &[RRBLAS],
    procedural_blas: &[RRBLAS],
) -> Result<DeviceBuffer> {
    let total = blas_list.len() + procedural_blas.len();
    let instances_size =
        (std::mem::size_of::<vk::AccelerationStructureInstanceKHR>() * total) as vk::DeviceSize;

    let buf = allocate_device_buffer(
        instance,
        rrdevice,
        instances_size,
        vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
            | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
        vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
    )?;

    fill_instances_buffer(rrdevice, &buf, instances_size, blas_list, procedural_blas)?;

    Ok(buf)
}

const AS_BUILD_FLAGS: vk::BuildAccelerationStructureFlagsKHR =
    vk::BuildAccelerationStructureFlagsKHR::from_bits_truncate(
        vk::BuildAccelerationStructureFlagsKHR::PREFER_FAST_TRACE.bits()
            | vk::BuildAccelerationStructureFlagsKHR::ALLOW_UPDATE.bits(),
    );

impl RRAccelerationStructure {
    pub fn new() -> Self {
        Self {
            blas_list: Vec::new(),
            procedural_blas: Vec::new(),
            tlas: RRTLAS::default(),
            hit_shading_table: None,
        }
    }

    pub unsafe fn create_blas(
        instance: &Instance,
        rrdevice: &RRDevice,
        rrcommand_pool: &RRCommandPool,
        vertex_buffer: &crate::types::Buffer,
        vertex_count: u32,
        vertex_stride: u32,
        index_buffer: &crate::types::Buffer,
        index_count: u32,
    ) -> Result<RRBLAS> {
        let device = &rrdevice.device();

        let vertex_addr = rrdevice.buffer_address(vertex_buffer.raw());
        let index_addr = rrdevice.buffer_address(index_buffer.raw());

        let geometry =
            build_triangle_geometry(vertex_addr, vertex_count, vertex_stride, index_addr);
        let primitive_count = index_count / 3;

        let build_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(std::slice::from_ref(&geometry));

        let mut size_info = vk::AccelerationStructureBuildSizesInfoKHR::default();
        device.get_acceleration_structure_build_sizes_khr(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &build_info,
            &[primitive_count],
            &mut size_info,
        );

        let (acceleration_structure, as_buffer, as_buffer_memory) =
            create_acceleration_structure_with_buffer(
                instance,
                rrdevice,
                size_info.acceleration_structure_size,
                vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
            )?;

        let scratch = allocate_device_buffer(
            instance,
            rrdevice,
            size_info.build_scratch_size,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;

        let build_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .dst_acceleration_structure(acceleration_structure)
            .geometries(std::slice::from_ref(&geometry))
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: scratch.address,
            });

        execute_as_build(rrdevice, rrcommand_pool, &build_info, primitive_count)?;
        destroy_device_buffer(device, &scratch);

        let device_address = rrdevice.acceleration_structure_address(acceleration_structure);

        Ok(RRBLAS {
            acceleration_structure: Some(acceleration_structure),
            buffer: Some(as_buffer),
            buffer_memory: Some(as_buffer_memory),
            device_address,
            update_scratch: None,
            refit_inputs: Default::default(),
            transform: vk::TransformMatrixKHR {
                matrix: AffineRows3x4::IDENTITY.rows,
            },
        })
    }

    pub(crate) unsafe fn create_aabb_blas(
        instance: &Instance,
        rrdevice: &RRDevice,
        rrcommand_pool: &RRCommandPool,
        aabb_buffer: &vk::Buffer,
        aabb_count: u32,
    ) -> Result<RRBLAS> {
        let device = &rrdevice.device();

        let aabb_addr = rrdevice.buffer_address(*aabb_buffer);

        let geometry = build_aabb_geometry(aabb_addr);

        let build_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(std::slice::from_ref(&geometry));

        let mut size_info = vk::AccelerationStructureBuildSizesInfoKHR::default();
        device.get_acceleration_structure_build_sizes_khr(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &build_info,
            &[aabb_count],
            &mut size_info,
        );

        let (acceleration_structure, as_buffer, as_buffer_memory) =
            create_acceleration_structure_with_buffer(
                instance,
                rrdevice,
                size_info.acceleration_structure_size,
                vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL,
            )?;

        let scratch = allocate_device_buffer(
            instance,
            rrdevice,
            size_info.build_scratch_size,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;

        let build_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .dst_acceleration_structure(acceleration_structure)
            .geometries(std::slice::from_ref(&geometry))
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: scratch.address,
            });

        execute_as_build(rrdevice, rrcommand_pool, &build_info, aabb_count)?;
        destroy_device_buffer(device, &scratch);

        let device_address = rrdevice.acceleration_structure_address(acceleration_structure);

        Ok(RRBLAS {
            acceleration_structure: Some(acceleration_structure),
            buffer: Some(as_buffer),
            buffer_memory: Some(as_buffer_memory),
            device_address,
            update_scratch: None,
            refit_inputs: Default::default(),
            transform: vk::TransformMatrixKHR {
                matrix: AffineRows3x4::IDENTITY.rows,
            },
        })
    }

    pub unsafe fn create_procedural_blas(
        instance: &Instance,
        rrdevice: &RRDevice,
        rrcommand_pool: &RRCommandPool,
        primitive: &GpuPrimitive,
    ) -> Result<Option<RRBLAS>> {
        let BlasGeometry::ProceduralAabb { aabb } = primitive.geometry else {
            return Ok(None);
        };
        let buf = allocate_aabb_input(instance, rrdevice)?;
        write_input(rrdevice, &buf, aabb)?;
        let mut blas = Self::create_aabb_blas(instance, rrdevice, rrcommand_pool, &buf.buffer, 1)?;
        destroy_device_buffer(&rrdevice.device(), &buf);
        blas.transform = vk::TransformMatrixKHR {
            matrix: AffineRows3x4::from_mat4(primitive.model).rows,
        };
        Ok(Some(blas))
    }

    pub unsafe fn create_tlas(
        instance: &Instance,
        rrdevice: &RRDevice,
        rrcommand_pool: &RRCommandPool,
        blas_list: &[RRBLAS],
        procedural_blas: &[RRBLAS],
    ) -> Result<RRTLAS> {
        let device = &rrdevice.device();

        let instances_buffer = if blas_list.is_empty() && procedural_blas.is_empty() {
            // Empty case: allocate buffer with 1 zero-initialized instance (mask=0, accelerationStructureReference=0)
            // This is an "inactive instance" per spec — the TLAS has 1 primitive but no hits.
            let instances_size =
                std::mem::size_of::<vk::AccelerationStructureInstanceKHR>() as vk::DeviceSize;

            let buf = allocate_device_buffer(
                instance,
                rrdevice,
                instances_size,
                vk::BufferUsageFlags::ACCELERATION_STRUCTURE_BUILD_INPUT_READ_ONLY_KHR
                    | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
            )?;

            // Zero-initialize: write a single zeroed instance
            let ptr = rrdevice.device().map_memory(
                buf.memory,
                0,
                instances_size,
                vk::MemoryMapFlags::empty(),
            )? as *mut vk::AccelerationStructureInstanceKHR;
            std::ptr::write(ptr, vk::AccelerationStructureInstanceKHR::default());
            rrdevice.device().unmap_memory(buf.memory);

            buf
        } else {
            upload_instances_buffer(instance, rrdevice, blas_list, procedural_blas)?
        };

        let instances_data = vk::AccelerationStructureGeometryInstancesDataKHR::builder()
            .array_of_pointers(false)
            .data(vk::DeviceOrHostAddressConstKHR {
                device_address: instances_buffer.address,
            });

        let geometry = vk::AccelerationStructureGeometryKHR::builder()
            .geometry_type(vk::GeometryTypeKHR::INSTANCES)
            .geometry(vk::AccelerationStructureGeometryDataKHR {
                instances: *instances_data,
            })
            .flags(vk::GeometryFlagsKHR::OPAQUE);

        let primitive_count = if blas_list.is_empty() && procedural_blas.is_empty() {
            1
        } else {
            (blas_list.len() + procedural_blas.len()) as u32
        };

        let build_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .geometries(std::slice::from_ref(&geometry));

        let mut size_info = vk::AccelerationStructureBuildSizesInfoKHR::default();
        device.get_acceleration_structure_build_sizes_khr(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &build_info,
            &[primitive_count],
            &mut size_info,
        );

        let (acceleration_structure, as_buffer, as_buffer_memory) =
            create_acceleration_structure_with_buffer(
                instance,
                rrdevice,
                size_info.acceleration_structure_size,
                vk::AccelerationStructureTypeKHR::TOP_LEVEL,
            )?;

        let scratch = allocate_device_buffer(
            instance,
            rrdevice,
            size_info.build_scratch_size,
            vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
            vk::MemoryPropertyFlags::DEVICE_LOCAL,
        )?;

        let build_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::BUILD)
            .dst_acceleration_structure(acceleration_structure)
            .geometries(std::slice::from_ref(&geometry))
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: scratch.address,
            });

        execute_as_build(rrdevice, rrcommand_pool, &build_info, primitive_count)?;

        destroy_device_buffer(device, &scratch);
        destroy_device_buffer(device, &instances_buffer);

        Ok(RRTLAS {
            acceleration_structure: Some(acceleration_structure),
            buffer: Some(as_buffer),
            buffer_memory: Some(as_buffer_memory),
            instances_bufs: Default::default(),
            update_scratch: None,
        })
    }

    pub(crate) unsafe fn record_blas_update(
        instance: &Instance,
        rrdevice: &RRDevice,
        blas: &mut RRBLAS,
        vertex_buffer: &vk::Buffer,
        vertex_count: u32,
        vertex_stride: u32,
        index_buffer: &vk::Buffer,
        index_count: u32,
        command_buffer: vk::CommandBuffer,
    ) -> Result<()> {
        let vertex_addr = rrdevice.buffer_address(*vertex_buffer);
        let index_addr = rrdevice.buffer_address(*index_buffer);

        let geometry =
            build_triangle_geometry(vertex_addr, vertex_count, vertex_stride, index_addr);

        Self::record_blas_refit(
            instance,
            rrdevice,
            blas,
            &geometry,
            index_count / 3,
            command_buffer,
        )
    }

    /// Writes what the refit of `blas` reads into the buffers of `frame_slot`, which no pending frame reads.
    unsafe fn write_procedural_refit_input(
        instance: &Instance,
        rrdevice: &RRDevice,
        blas: &mut RRBLAS,
        aabb: vk::AabbPositionsKHR,
        hit_record: HitShadingRecord,
        frame_slot: usize,
    ) -> Result<ProceduralRefitInput> {
        let input = match &blas.refit_inputs[frame_slot] {
            Some(input) => input.clone(),
            None => {
                let input = allocate_procedural_refit_input(instance, rrdevice)?;
                blas.refit_inputs[frame_slot] = Some(input.clone());
                input
            }
        };
        write_input(rrdevice, &input.aabb, aabb)?;
        write_input(rrdevice, &input.hit_record, hit_record)?;

        Ok(input)
    }

    unsafe fn record_blas_refit(
        instance: &Instance,
        rrdevice: &RRDevice,
        blas: &mut RRBLAS,
        geometry: &vk::AccelerationStructureGeometryKHR,
        primitive_count: u32,
        command_buffer: vk::CommandBuffer,
    ) -> Result<()> {
        let device = &rrdevice.device();

        let accel_structure = blas
            .acceleration_structure
            .ok_or_else(|| anyhow::anyhow!("BLAS acceleration structure not initialized"))?;

        let build_info_for_size = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::UPDATE)
            .geometries(std::slice::from_ref(geometry));

        let mut size_info = vk::AccelerationStructureBuildSizesInfoKHR::default();
        device.get_acceleration_structure_build_sizes_khr(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &build_info_for_size,
            &[primitive_count],
            &mut size_info,
        );

        let scratch = if let Some(ref existing) = blas.update_scratch {
            if size_info.update_scratch_size > existing.buffer_size() {
                destroy_device_buffer(device, &existing);
                let new = allocate_device_buffer(
                    instance,
                    rrdevice,
                    size_info.update_scratch_size,
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                )?;
                blas.update_scratch = Some(new.clone());
                new
            } else {
                blas.update_scratch.clone().unwrap()
            }
        } else {
            let buf = allocate_device_buffer(
                instance,
                rrdevice,
                size_info.update_scratch_size,
                vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )?;
            blas.update_scratch = Some(buf.clone());
            buf
        };

        let build_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::BOTTOM_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::UPDATE)
            .src_acceleration_structure(accel_structure)
            .dst_acceleration_structure(accel_structure)
            .geometries(std::slice::from_ref(geometry))
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: scratch.address,
            });

        record_as_build(device, command_buffer, &build_info, primitive_count);

        Ok(())
    }

    pub(crate) unsafe fn record_tlas_update(
        instance: &Instance,
        rrdevice: &RRDevice,
        tlas: &mut RRTLAS,
        blas_list: &[RRBLAS],
        procedural_blas: &[RRBLAS],
        frame_slot: usize,
        command_buffer: vk::CommandBuffer,
    ) -> Result<()> {
        let device = &rrdevice.device();

        let total = blas_list.len() + procedural_blas.len();
        let instances_size =
            (std::mem::size_of::<vk::AccelerationStructureInstanceKHR>() * total) as vk::DeviceSize;

        let instances_buffer = if let Some(ref existing) = tlas.instances_bufs[frame_slot] {
            if instances_size > existing.buffer_size() {
                destroy_device_buffer(device, &existing);
                let new = upload_instances_buffer(instance, rrdevice, blas_list, procedural_blas)?;
                tlas.instances_bufs[frame_slot] = Some(new.clone());
                new
            } else {
                let buf = tlas.instances_bufs[frame_slot].clone().unwrap();
                fill_instances_buffer(rrdevice, &buf, instances_size, blas_list, procedural_blas)?;
                buf
            }
        } else {
            let buf = upload_instances_buffer(instance, rrdevice, blas_list, procedural_blas)?;
            tlas.instances_bufs[frame_slot] = Some(buf.clone());
            buf
        };

        let instances_data = vk::AccelerationStructureGeometryInstancesDataKHR::builder()
            .array_of_pointers(false)
            .data(vk::DeviceOrHostAddressConstKHR {
                device_address: instances_buffer.address,
            });

        let geometry = vk::AccelerationStructureGeometryKHR::builder()
            .geometry_type(vk::GeometryTypeKHR::INSTANCES)
            .geometry(vk::AccelerationStructureGeometryDataKHR {
                instances: *instances_data,
            })
            .flags(vk::GeometryFlagsKHR::OPAQUE);

        let primitive_count = total as u32;

        let accel_structure = tlas
            .acceleration_structure
            .ok_or_else(|| anyhow::anyhow!("TLAS acceleration structure not initialized"))?;

        let build_info_for_size = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::UPDATE)
            .geometries(std::slice::from_ref(&geometry));

        let mut size_info = vk::AccelerationStructureBuildSizesInfoKHR::default();
        device.get_acceleration_structure_build_sizes_khr(
            vk::AccelerationStructureBuildTypeKHR::DEVICE,
            &build_info_for_size,
            &[primitive_count],
            &mut size_info,
        );

        let scratch = if let Some(ref existing) = tlas.update_scratch {
            if size_info.update_scratch_size > existing.buffer_size() {
                destroy_device_buffer(device, &existing);
                let new = allocate_device_buffer(
                    instance,
                    rrdevice,
                    size_info.update_scratch_size,
                    vk::BufferUsageFlags::STORAGE_BUFFER
                        | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                )?;
                tlas.update_scratch = Some(new.clone());
                new
            } else {
                tlas.update_scratch.clone().unwrap()
            }
        } else {
            let buf = allocate_device_buffer(
                instance,
                rrdevice,
                size_info.update_scratch_size,
                vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::SHADER_DEVICE_ADDRESS,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
            )?;
            tlas.update_scratch = Some(buf.clone());
            buf
        };

        let build_info = vk::AccelerationStructureBuildGeometryInfoKHR::builder()
            .type_(vk::AccelerationStructureTypeKHR::TOP_LEVEL)
            .flags(AS_BUILD_FLAGS)
            .mode(vk::BuildAccelerationStructureModeKHR::UPDATE)
            .src_acceleration_structure(accel_structure)
            .dst_acceleration_structure(accel_structure)
            .geometries(std::slice::from_ref(&geometry))
            .scratch_data(vk::DeviceOrHostAddressKHR {
                device_address: scratch.address,
            });

        record_as_build(device, command_buffer, &build_info, primitive_count);

        Ok(())
    }

    pub unsafe fn destroy(&mut self, rrdevice: &RRDevice) {
        let device = &rrdevice.device();
        if let Some(tlas_as) = self.tlas.acceleration_structure {
            device.destroy_acceleration_structure_khr(tlas_as, None);
        }
        if let Some(buffer) = self.tlas.buffer {
            device.destroy_buffer(buffer, None);
        }
        if let Some(memory) = self.tlas.buffer_memory {
            device.free_memory(memory, None);
        }
        if let Some(ref scratch) = self.tlas.update_scratch {
            destroy_device_buffer(device, scratch);
        }
        for instances in self.tlas.instances_bufs.iter().flatten() {
            destroy_device_buffer(device, instances);
        }

        for blas in &mut self.blas_list {
            if let Some(blas_as) = blas.acceleration_structure {
                device.destroy_acceleration_structure_khr(blas_as, None);
            }
            if let Some(buffer) = blas.buffer {
                device.destroy_buffer(buffer, None);
            }
            if let Some(memory) = blas.buffer_memory {
                device.free_memory(memory, None);
            }
            if let Some(ref scratch) = blas.update_scratch {
                destroy_device_buffer(device, scratch);
            }
        }

        for blas in &mut self.procedural_blas {
            if let Some(blas_as) = blas.acceleration_structure {
                device.destroy_acceleration_structure_khr(blas_as, None);
            }
            if let Some(buffer) = blas.buffer {
                device.destroy_buffer(buffer, None);
            }
            if let Some(memory) = blas.buffer_memory {
                device.free_memory(memory, None);
            }
            if let Some(ref scratch) = blas.update_scratch {
                destroy_device_buffer(device, scratch);
            }
            for refit_input in blas.refit_inputs.iter().flatten() {
                destroy_device_buffer(device, &refit_input.aabb);
                destroy_device_buffer(device, &refit_input.hit_record);
            }
        }

        if let Some(table) = self.hit_shading_table.take() {
            device.destroy_buffer(table.buffer, None);
            device.free_memory(table.memory, None);
        }
        self.tlas = RRTLAS::default();
        self.blas_list.clear();
        self.procedural_blas.clear();
    }

    pub unsafe fn fill_hit_shading_table(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        meshes: &[HitMeshBuffers],
        procedurals: &[GpuPrimitive],
    ) -> Result<()> {
        let mut records: Vec<HitShadingRecord> =
            Vec::with_capacity(meshes.len() + procedurals.len());

        for mesh in meshes {
            records.push(HitShadingRecord {
                geometry_address: rrdevice.buffer_address(mesh.geometry_buffer.raw()),
                index_address: rrdevice.buffer_address(mesh.index_buffer.raw()),
                effect_data_address: 0,
                attribute_address: rrdevice.buffer_address(mesh.attribute_buffer.raw()),
                model: GpuMat4::IDENTITY,
                normal_matrix: GpuMat4::IDENTITY,
                base_color: [1.0, 1.0, 1.0, 1.0],
                params: [0.0; 4],
            });
        }

        records.extend(procedurals.iter().map(procedural_hit_record));

        if records.is_empty() {
            records.push(HitShadingRecord::default_record());
        }

        if !records.is_empty() {
            let table = match &mut self.hit_shading_table {
                Some(table) if table.capacity >= records.len() => table,
                _ => {
                    let new_table = HitShadingTable::new(instance, rrdevice, records.len())?;
                    if let Some(old_table) = self.hit_shading_table.take() {
                        old_table.destroy(rrdevice);
                    }
                    self.hit_shading_table.insert(new_table)
                }
            };
            table.upload(rrdevice, 0, &records)?;
        }

        Ok(())
    }

    /// Refits the BLAS of each primitive to its box and rewrites the record its hit shaders read, both
    /// with the frame's commands, so a frame still pending reads the box and the record it was recorded with.
    pub(crate) unsafe fn record_procedural_refits(
        &mut self,
        instance: &Instance,
        rrdevice: &RRDevice,
        refits: &[ProceduralRefit],
        frame_slot: usize,
        command_buffer: vk::CommandBuffer,
    ) -> Result<()> {
        let first_procedural_record = self.blas_list.len();

        for refit in refits {
            let BlasGeometry::ProceduralAabb { aabb } = refit.primitive.geometry else {
                continue;
            };
            let Some(blas) = self.procedural_blas.get_mut(refit.procedural_index) else {
                continue;
            };
            let input = Self::write_procedural_refit_input(
                instance,
                rrdevice,
                blas,
                aabb,
                procedural_hit_record(&refit.primitive),
                frame_slot,
            )?;

            let geometry = build_aabb_geometry(input.aabb.address);
            Self::record_blas_refit(instance, rrdevice, blas, &geometry, 1, command_buffer)?;
            if let Some(table) = &self.hit_shading_table {
                table.record_staged_record_copy(
                    rrdevice,
                    command_buffer,
                    input.hit_record.buffer,
                    first_procedural_record + refit.procedural_index,
                )?;
            }
        }

        Ok(())
    }
}

impl GpuResource for RRAccelerationStructure {
    unsafe fn destroy_gpu(&mut self, rrdevice: &RRDevice) {
        self.destroy(rrdevice);
    }

    fn is_destroyed(&self) -> bool {
        self.tlas.acceleration_structure.is_none()
            && self.blas_list.is_empty()
            && self.procedural_blas.is_empty()
    }
}
