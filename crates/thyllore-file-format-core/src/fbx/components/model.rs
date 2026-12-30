use std::collections::HashMap;

use super::{BoneNode, FbxAnimation, FbxAxesInfo, FbxData, LoadedCamera, LoadedConstraint};

#[derive(Clone, Debug, Default)]
pub struct FbxModel {
    pub fbx_data: Vec<FbxData>,
    pub animations: Vec<FbxAnimation>,
    pub nodes: HashMap<String, BoneNode>,
    pub unit_scale: f32,
    pub fps: f32,
    pub constraints: Vec<LoadedConstraint>,
    pub axes: FbxAxesInfo,
    pub source_path: Option<String>,
    pub cameras: Vec<LoadedCamera>,
}

impl FbxModel {
    /// The memory the scene's meshes and animation keys take.
    pub fn heap_bytes(&self) -> usize {
        let mesh_bytes: usize = self.fbx_data.iter().map(FbxData::heap_bytes).sum();
        let animation_bytes: usize = self.animations.iter().map(FbxAnimation::heap_bytes).sum();

        mesh_bytes + animation_bytes
    }
}
