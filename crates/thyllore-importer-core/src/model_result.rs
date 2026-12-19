use glam::Mat4;

use std::collections::HashMap;
use thyllore_anim_core::spring_bone::SpringBoneSetup;

use thyllore_anim_core::{AnimationClip, Skeleton, SkeletonId, SkinData};
use thyllore_model_core::MeshMorph;
use thyllore_model_core::{Vertex, VertexData};

use crate::fbx;
use crate::gltf;
use crate::gltf::vrm_humanoid_extension::VrmHumanoid;
use thyllore_file_format_core::fbx::LoadedConstraint;

#[derive(Clone, Debug)]
pub struct TextureData {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug)]
pub struct LoadedMesh {
    pub name: Option<String>,
    pub vertex_data: VertexData,
    pub skin_data: Option<SkinData>,
    pub skeleton_id: Option<SkeletonId>,
    pub node_index: Option<usize>,
    pub local_vertices: Vec<Vertex>,
    pub texture: Option<TextureSource>,
    pub material_name: String,
    pub base_color_factor: [f32; 4],
    pub morph: MeshMorph,
}

impl Default for LoadedMesh {
    fn default() -> Self {
        Self {
            name: None,
            vertex_data: VertexData::default(),
            skin_data: None,
            skeleton_id: None,
            node_index: None,
            local_vertices: Vec::new(),
            texture: None,
            material_name: name_unnamed_material(0),
            base_color_factor: [1.0, 1.0, 1.0, 1.0],
            morph: MeshMorph::default(),
        }
    }
}

pub(crate) fn name_unnamed_material(mesh_index: usize) -> String {
    format!("material_{}", mesh_index)
}

#[derive(Clone, Debug)]
pub enum TextureSource {
    Embedded(TextureData),
    File(String),
}

#[derive(Clone, Debug)]
pub struct LoadedNode {
    pub index: usize,
    pub name: String,
    pub parent_index: Option<usize>,
    pub local_transform: Mat4,
}

use thyllore_file_format_core::fbx::LoadedCamera;

#[derive(Clone, Debug, Default)]
pub struct ModelLoadResult {
    pub meshes: Vec<LoadedMesh>,
    pub nodes: Vec<LoadedNode>,
    pub skeletons: Vec<Skeleton>,
    pub clips: Vec<AnimationClip>,
    pub has_skinned_meshes: bool,
    pub node_animation_scale: f32,
    pub constraints: Vec<LoadedConstraint>,
    pub spring_bone_setup: Option<SpringBoneSetup>,
    pub cameras: Vec<LoadedCamera>,
    pub vrm_humanoid: Option<VrmHumanoid>,
}

impl ModelLoadResult {
    pub fn from_gltf(result: gltf::GltfLoadResult) -> Self {
        let meshes = result
            .meshes
            .into_iter()
            .enumerate()
            .map(|(mesh_index, m)| LoadedMesh {
                name: None,
                vertex_data: m.vertex_data,
                skin_data: m.skin_data,
                skeleton_id: m.skeleton_id,
                node_index: m.node_index,
                local_vertices: m.local_vertices,
                material_name: name_unnamed_material(mesh_index),
                texture: m.image_data.first().map(|img| {
                    TextureSource::Embedded(TextureData {
                        data: img.data.clone(),
                        width: img.width,
                        height: img.height,
                    })
                }),
                base_color_factor: m.base_color_factor,
                morph: m.morph,
            })
            .collect();

        let nodes = result
            .nodes
            .into_iter()
            .map(|n| LoadedNode {
                index: n.index,
                name: n.name,
                parent_index: n.parent_index,
                local_transform: n.local_transform,
            })
            .collect();

        let node_animation_scale = if result.has_armature { 0.01 } else { 1.0 };

        let skeletons = result.animation_system.skeletons;

        Self {
            meshes,
            nodes,
            skeletons,
            clips: result.clips,
            has_skinned_meshes: result.has_skinned_meshes,
            node_animation_scale,
            constraints: Vec::new(),
            spring_bone_setup: result.spring_bone_setup,
            cameras: result.cameras,
            vrm_humanoid: result.vrm_humanoid,
        }
    }

    pub fn from_fbx(result: fbx::FbxLoadResult) -> Self {
        let meshes = result
            .meshes
            .into_iter()
            .enumerate()
            .map(|(mesh_index, m)| LoadedMesh {
                name: m.mesh_node_name,
                vertex_data: m.vertex_data,
                skin_data: m.skin_data,
                skeleton_id: m.skeleton_id,
                node_index: m.node_index,
                local_vertices: m.local_vertices,
                texture: m.texture_path.map(TextureSource::File),
                material_name: m
                    .material_name
                    .unwrap_or_else(|| name_unnamed_material(mesh_index)),
                base_color_factor: [
                    m.diffuse_color[0],
                    m.diffuse_color[1],
                    m.diffuse_color[2],
                    1.0,
                ],
                morph: m.morph,
            })
            .collect();

        let nodes = result
            .nodes
            .into_iter()
            .map(|n| LoadedNode {
                index: n.index,
                name: n.name,
                parent_index: n.parent_index,
                local_transform: n.local_transform,
            })
            .collect();

        let skeletons = result.animation_system.skeletons;

        Self {
            meshes,
            nodes,
            skeletons,
            clips: result.clips,
            has_skinned_meshes: result.has_skinned_meshes,
            node_animation_scale: 1.0,
            constraints: result.constraints,
            spring_bone_setup: None,
            cameras: result.cameras,
            vrm_humanoid: None,
        }
    }

    /// Gives every skeleton the id `allocate` returns, so the ids of two loaded files never meet.
    pub fn assign_skeleton_ids(&mut self, mut allocate: impl FnMut() -> SkeletonId) {
        let assigned_ids: HashMap<SkeletonId, SkeletonId> = self
            .skeletons
            .iter()
            .map(|skeleton| (skeleton.id, allocate()))
            .collect();
        let assigned = |imported_id: SkeletonId| assigned_ids.get(&imported_id).copied();

        for skeleton in &mut self.skeletons {
            skeleton.id = assigned(skeleton.id).unwrap_or(skeleton.id);
        }
        for mesh in &mut self.meshes {
            mesh.skeleton_id = mesh.skeleton_id.and_then(assigned);
            if let Some(skin_data) = &mut mesh.skin_data {
                skin_data.skeleton_id =
                    assigned(skin_data.skeleton_id).unwrap_or(skin_data.skeleton_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skinned_mesh_of(skeleton_id: SkeletonId) -> LoadedMesh {
        LoadedMesh {
            skeleton_id: Some(skeleton_id),
            skin_data: Some(SkinData {
                skeleton_id,
                ..SkinData::default()
            }),
            ..LoadedMesh::default()
        }
    }

    fn skeleton_with_id(id: SkeletonId) -> Skeleton {
        let mut skeleton = Skeleton::new("skeleton");
        skeleton.id = id;
        skeleton
    }

    #[test]
    fn assigned_skeleton_ids_reach_the_meshes_and_their_skins() {
        let mut load_result = ModelLoadResult {
            skeletons: vec![skeleton_with_id(0), skeleton_with_id(1)],
            meshes: vec![
                skinned_mesh_of(1),
                skinned_mesh_of(0),
                LoadedMesh::default(),
            ],
            ..ModelLoadResult::default()
        };
        let mut next_id = 7;

        load_result.assign_skeleton_ids(|| {
            next_id += 1;
            next_id
        });

        let skeleton_ids: Vec<SkeletonId> = load_result.skeletons.iter().map(|s| s.id).collect();
        assert_eq!(skeleton_ids, vec![8, 9]);
        let mesh_skeleton_ids: Vec<Option<SkeletonId>> = load_result
            .meshes
            .iter()
            .map(|mesh| mesh.skeleton_id)
            .collect();
        assert_eq!(mesh_skeleton_ids, vec![Some(9), Some(8), None]);
        let skin_skeleton_ids: Vec<Option<SkeletonId>> = load_result
            .meshes
            .iter()
            .map(|mesh| mesh.skin_data.as_ref().map(|skin| skin.skeleton_id))
            .collect();
        assert_eq!(skin_skeleton_ids, vec![Some(9), Some(8), None]);
    }
}
