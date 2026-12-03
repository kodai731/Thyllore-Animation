use glam::{Mat4, Vec4};

use thyllore_anim_core::Skeleton;
use thyllore_vulkan_core::resource::{GraphicsResources, NodeData};

/// Model-space transform of a node: the posed transform of its nearest bone, then the rest transforms below that bone.
pub fn node_model_transform(
    nodes: &[NodeData],
    skeleton: &Skeleton,
    model_from_bone: &[Mat4],
    node_index: usize,
) -> Option<Mat4> {
    let find_node = |index: usize| nodes.iter().find(|node| node.index == index);

    let mut node = find_node(node_index)?;
    let mut ancestor_from_node = Mat4::IDENTITY;

    loop {
        let bone_of_node = skeleton
            .bones
            .iter()
            .find(|bone| bone.node_index == Some(node.index));
        if let Some(bone) = bone_of_node {
            let model_from_ancestor = model_from_bone.get(bone.id as usize)?;
            return Some(*model_from_ancestor * ancestor_from_node);
        }

        ancestor_from_node = node.local_transform * ancestor_from_node;
        let Some(parent) = node.parent_index.and_then(find_node) else {
            return Some(ancestor_from_node);
        };
        node = parent;
    }
}

pub fn pose_skinned_mesh(
    graphics: &mut GraphicsResources,
    mesh_idx: usize,
    skin_palette: &[Mat4],
) -> bool {
    let Some(mesh) = graphics.meshes.get_mut(mesh_idx) else {
        return false;
    };
    if mesh.skin_data().is_none() {
        return false;
    }
    if mesh.device_skin_is_current() && mesh.skin_palette() == skin_palette {
        return false;
    }
    mesh.pose_skin(skin_palette.to_vec());

    true
}

pub(crate) fn apply_node_animation_to_single_mesh(
    graphics: &mut GraphicsResources,
    mesh_idx: usize,
    model_from_node: Mat4,
    scale: f32,
) -> bool {
    let Some(mesh) = graphics.meshes.get_mut(mesh_idx) else {
        return false;
    };
    if mesh.skin_data().is_some() || mesh.base_vertices.is_empty() {
        return false;
    }

    for (vertex, base) in mesh
        .vertex_data
        .vertices
        .iter_mut()
        .zip(&mesh.base_vertices)
    {
        let position = model_from_node * Vec4::new(base.pos.x, base.pos.y, base.pos.z, 1.0);
        vertex.pos.x = position.x * scale;
        vertex.pos.y = position.y * scale;
        vertex.pos.z = position.z * scale;
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    const BONE_NODE: usize = 7;
    const MESH_NODE: usize = 8;

    fn node(index: usize, parent_index: Option<usize>, local_transform: Mat4) -> NodeData {
        NodeData {
            index,
            name: format!("node_{index}"),
            parent_index,
            local_transform,
        }
    }

    fn skeleton_with_bone_on(node_index: usize) -> Skeleton {
        let mut skeleton = Skeleton::new("test");
        let bone_id = skeleton.add_bone("bone", None);
        skeleton.get_bone_mut(bone_id).unwrap().node_index = Some(node_index);
        skeleton
    }

    #[test]
    fn a_bone_node_takes_the_posed_bone_transform_not_its_rest_transform() {
        let rest = Mat4::from_translation(Vec3::new(9.0, 9.0, 9.0));
        let posed = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        let nodes = [node(BONE_NODE, None, rest)];
        let skeleton = skeleton_with_bone_on(BONE_NODE);

        let model_from_node = node_model_transform(&nodes, &skeleton, &[posed], BONE_NODE);

        assert_eq!(model_from_node, Some(posed));
    }

    #[test]
    fn a_node_below_a_bone_follows_the_bone_through_its_rest_transform() {
        let posed = Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0));
        let mesh_offset = Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0));
        let nodes = [
            node(BONE_NODE, None, Mat4::IDENTITY),
            node(MESH_NODE, Some(BONE_NODE), mesh_offset),
        ];
        let skeleton = skeleton_with_bone_on(BONE_NODE);

        let model_from_node = node_model_transform(&nodes, &skeleton, &[posed], MESH_NODE);

        assert_eq!(model_from_node, Some(posed * mesh_offset));
    }

    #[test]
    fn a_node_without_a_bone_above_it_keeps_its_rest_chain() {
        let parent = Mat4::from_scale(Vec3::splat(2.0));
        let child = Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0));
        let nodes = [node(0, None, parent), node(1, Some(0), child)];
        let skeleton = skeleton_with_bone_on(BONE_NODE);

        let model_from_node = node_model_transform(&nodes, &skeleton, &[Mat4::IDENTITY], 1);

        assert_eq!(model_from_node, Some(parent * child));
    }
}
