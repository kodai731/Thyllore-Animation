use glam::Quat;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct FbxAnimation {
    pub name: String,
    pub duration: f32,
    pub bone_animations: HashMap<String, BoneAnimation>,
}

#[derive(Clone, Debug)]
pub struct BoneAnimation {
    pub bone_name: String,
    pub translation_keys: Vec<KeyFrame<[f32; 3]>>,
    pub rotation_keys: Vec<KeyFrame<Quat>>,
    pub scale_keys: Vec<KeyFrame<[f32; 3]>>,
}

#[derive(Clone, Debug)]
pub struct KeyFrame<T> {
    pub time: f32,
    pub value: T,
}

impl FbxAnimation {
    /// The memory the animation's keys take.
    pub fn heap_bytes(&self) -> usize {
        self.bone_animations
            .values()
            .map(|bone| {
                size_of_val(bone.translation_keys.as_slice())
                    + size_of_val(bone.rotation_keys.as_slice())
                    + size_of_val(bone.scale_keys.as_slice())
            })
            .sum()
    }
}
