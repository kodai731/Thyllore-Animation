use glam::{Mat4, Quat, Vec3};
use thyllore_math_core::{decompose, has_shear};

const UNIFORM_SCALE_TOLERANCE: f32 = 1e-4;

/// Takes a transform local to one parent to the same transform local to another: a translation, a rotation
/// and one scale for every axis, so translation, rotation and scale keys can follow it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParentFrameChange {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: f32,
}

impl ParentFrameChange {
    /// `None` when the matrix shears or scales its axes differently.
    pub fn from_matrix(matrix: &Mat4) -> Option<Self> {
        if has_shear(matrix) {
            return None;
        }

        let (translation, rotation, axis_scales) = decompose(matrix);
        let largest = axis_scales.max_element();
        let is_uniform = largest - axis_scales.min_element() <= UNIFORM_SCALE_TOLERANCE * largest;

        is_uniform.then_some(Self {
            translation,
            rotation,
            scale: largest,
        })
    }
}
