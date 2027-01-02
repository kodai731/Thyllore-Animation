use glam::{UVec4, Vec3, Vec4};

use crate::ecs::resource::WeightHeatmapState;
use thyllore_anim_core::{BoneId, SkinData};
use thyllore_vulkan_core::data::Vertex;
use thyllore_vulkan_core::resource::GraphicsResources;
use thyllore_vulkan_core::resource::MeshBuffer;

/// Colors every mesh by the weights of `active_bone` while the heatmap is on and returns the meshes whose
/// colors changed.
pub fn update_weight_heatmap(
    graphics: &mut GraphicsResources,
    heatmap: &WeightHeatmapState,
    active_bone: Option<BoneId>,
) -> Vec<usize> {
    let shown_bone = active_bone.filter(|_| heatmap.enabled);

    graphics
        .meshes
        .iter_mut()
        .enumerate()
        .filter_map(|(mesh_index, mesh)| {
            color_mesh_by_weights_of(mesh, shown_bone).then_some(mesh_index)
        })
        .collect()
}

/// Returns whether the vertex colors changed.
fn color_mesh_by_weights_of(mesh: &mut MeshBuffer, shown_bone: Option<BoneId>) -> bool {
    let colored_bone = shown_bone.filter(|_| mesh.skin_data().is_some());
    if mesh.weight_colored_bone == colored_bone {
        return false;
    }
    let Some(base_colors) = mesh.base_colors.as_ref() else {
        return false;
    };
    if base_colors.len() != mesh.vertex_data.vertices.len() {
        return false;
    }

    let mut vertices = std::mem::take(&mut mesh.vertex_data.vertices);
    match (colored_bone, mesh.skin_data()) {
        (Some(bone_id), Some(skin)) => {
            apply_heatmap_to_vertices(&mut vertices, skin, base_colors, bone_id);
        }
        (Some(_), None) | (None, _) => restore_base_colors(&mut vertices, base_colors),
    }
    mesh.vertex_data.vertices = vertices;
    mesh.weight_colored_bone = colored_bone;

    true
}

fn apply_heatmap_to_vertices(
    vertices: &mut [Vertex],
    skin: &SkinData,
    base_colors: &[Vec4],
    bone_id: BoneId,
) {
    debug_assert_eq!(vertices.len(), skin.bone_indices.len());
    debug_assert_eq!(vertices.len(), skin.bone_weights.len());
    debug_assert_eq!(vertices.len(), base_colors.len());

    for i in 0..vertices.len() {
        let weight = extract_weight_for_bone(&skin.bone_indices[i], &skin.bone_weights[i], bone_id);
        let rgb = weight_to_heatmap_rgb(weight);
        let base_alpha = base_colors[i].w;
        vertices[i].color = [rgb.x, rgb.y, rgb.z, base_alpha];
    }
}

fn restore_base_colors(vertices: &mut [Vertex], base_colors: &[Vec4]) {
    debug_assert_eq!(vertices.len(), base_colors.len());
    for (i, base) in base_colors.iter().enumerate() {
        vertices[i].color = base.to_array();
    }
}

fn extract_weight_for_bone(indices: &UVec4, weights: &Vec4, bone_id: BoneId) -> f32 {
    let slots = [
        (indices.x, weights.x),
        (indices.y, weights.y),
        (indices.z, weights.z),
        (indices.w, weights.w),
    ];
    slots
        .iter()
        .filter(|(bone, _)| *bone == bone_id)
        .map(|(_, weight)| *weight)
        .sum()
}

fn weight_to_heatmap_rgb(w: f32) -> Vec3 {
    let w = w.clamp(0.0, 1.0);
    let stops = [
        (0.00_f32, Vec3::new(0.0, 0.0, 1.0)),
        (0.25_f32, Vec3::new(0.0, 1.0, 1.0)),
        (0.50_f32, Vec3::new(0.0, 1.0, 0.0)),
        (0.75_f32, Vec3::new(1.0, 1.0, 0.0)),
        (1.00_f32, Vec3::new(1.0, 0.0, 0.0)),
    ];
    for window in stops.windows(2) {
        let (t0, c0) = window[0];
        let (t1, c1) = window[1];
        if w <= t1 {
            let k = (w - t0) / (t1 - t0);
            return c0 * (1.0 - k) + c1 * k;
        }
    }
    stops[stops.len() - 1].1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq_vec3(a: Vec3, b: Vec3) -> bool {
        (a.x - b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5 && (a.z - b.z).abs() < 1e-5
    }

    #[test]
    fn weight_to_heatmap_rgb_returns_blue_at_zero() {
        let color = weight_to_heatmap_rgb(0.0);
        assert!(approx_eq_vec3(color, Vec3::new(0.0, 0.0, 1.0)));
    }

    #[test]
    fn weight_to_heatmap_rgb_returns_red_at_one() {
        let color = weight_to_heatmap_rgb(1.0);
        assert!(approx_eq_vec3(color, Vec3::new(1.0, 0.0, 0.0)));
    }

    #[test]
    fn weight_to_heatmap_rgb_returns_green_at_half() {
        let color = weight_to_heatmap_rgb(0.5);
        assert!(approx_eq_vec3(color, Vec3::new(0.0, 1.0, 0.0)));
    }

    #[test]
    fn weight_to_heatmap_rgb_clamps_below_zero() {
        let color = weight_to_heatmap_rgb(-0.5);
        assert!(approx_eq_vec3(color, Vec3::new(0.0, 0.0, 1.0)));
    }

    #[test]
    fn weight_to_heatmap_rgb_clamps_above_one() {
        let color = weight_to_heatmap_rgb(2.0);
        assert!(approx_eq_vec3(color, Vec3::new(1.0, 0.0, 0.0)));
    }

    #[test]
    fn extract_weight_for_bone_returns_matching_slot() {
        let indices = UVec4::new(0, 3, 5, 7);
        let weights = Vec4::new(0.1, 0.4, 0.3, 0.2);

        assert!((extract_weight_for_bone(&indices, &weights, 3) - 0.4).abs() < 1e-6);
        assert!((extract_weight_for_bone(&indices, &weights, 5) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn extract_weight_for_bone_returns_zero_when_not_present() {
        let indices = UVec4::new(0, 1, 2, 3);
        let weights = Vec4::new(0.25, 0.25, 0.25, 0.25);

        assert!(extract_weight_for_bone(&indices, &weights, 99).abs() < 1e-6);
    }

    #[test]
    fn extract_weight_for_bone_sums_duplicate_slots() {
        let indices = UVec4::new(5, 5, 3, 1);
        let weights = Vec4::new(0.2, 0.3, 0.4, 0.1);

        assert!((extract_weight_for_bone(&indices, &weights, 5) - 0.5).abs() < 1e-6);
    }

    fn make_skin_single_bone(vertex_count: usize, bone_id: BoneId) -> SkinData {
        let mut skin = SkinData::default();
        skin.bone_indices = vec![UVec4::new(bone_id, 0, 0, 0); vertex_count];
        skin.bone_weights = vec![Vec4::new(1.0, 0.0, 0.0, 0.0); vertex_count];
        skin.base_positions = vec![Vec3::new(0.0, 0.0, 0.0); vertex_count];
        skin.base_normals = vec![Vec3::new(0.0, 1.0, 0.0); vertex_count];
        skin
    }

    #[test]
    fn apply_heatmap_to_vertices_writes_red_for_full_weight() {
        let mut vertices = vec![Vertex::default(); 3];
        let skin = make_skin_single_bone(3, 5);
        let base_colors = vec![Vec4::new(0.9, 0.8, 0.7, 0.5); 3];

        apply_heatmap_to_vertices(&mut vertices, &skin, &base_colors, 5);

        for vertex in &vertices {
            assert!((vertex.color[0] - 1.0).abs() < 1e-5);
            assert!(vertex.color[1].abs() < 1e-5);
            assert!(vertex.color[2].abs() < 1e-5);
            assert!((vertex.color[3] - 0.5).abs() < 1e-5);
        }
    }

    #[test]
    fn apply_heatmap_to_vertices_writes_blue_for_non_matching_bone() {
        let mut vertices = vec![Vertex::default(); 3];
        let skin = make_skin_single_bone(3, 5);
        let base_colors = vec![Vec4::new(0.9, 0.8, 0.7, 1.0); 3];

        apply_heatmap_to_vertices(&mut vertices, &skin, &base_colors, 99);

        for vertex in &vertices {
            assert!(vertex.color[0].abs() < 1e-5);
            assert!(vertex.color[1].abs() < 1e-5);
            assert!((vertex.color[2] - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn restore_base_colors_copies_exact_values() {
        let mut vertices = vec![Vertex::default(); 2];
        vertices[0].color = [1.0, 0.0, 0.0, 1.0];
        vertices[1].color = [0.0, 1.0, 0.0, 1.0];

        let base_colors = vec![Vec4::new(0.1, 0.2, 0.3, 0.4), Vec4::new(0.5, 0.6, 0.7, 0.8)];

        restore_base_colors(&mut vertices, &base_colors);

        assert!((vertices[0].color[0] - 0.1).abs() < 1e-5);
        assert!((vertices[0].color[3] - 0.4).abs() < 1e-5);
        assert!((vertices[1].color[2] - 0.7).abs() < 1e-5);
        assert!((vertices[1].color[3] - 0.8).abs() < 1e-5);
    }

    fn build_graphics_with_single_skinned_mesh(bone_id: BoneId) -> GraphicsResources {
        let mut graphics = GraphicsResources::default();
        let mut mesh = MeshBuffer::default();

        let vertex_count = 3;
        mesh.vertex_data.vertices = vec![Vertex::default(); vertex_count];
        mesh.set_skin_data(Some(make_skin_single_bone(vertex_count, bone_id)));
        mesh.base_colors = Some(vec![Vec4::new(0.2, 0.2, 0.2, 1.0); vertex_count]);

        graphics.meshes.push(mesh);
        graphics
    }

    fn enabled_heatmap() -> WeightHeatmapState {
        WeightHeatmapState { enabled: true }
    }

    #[test]
    fn update_weight_heatmap_is_idempotent_when_state_unchanged() {
        let mut graphics = build_graphics_with_single_skinned_mesh(5);
        let selection = Some(5);

        let first = update_weight_heatmap(&mut graphics, &enabled_heatmap(), selection);
        let second = update_weight_heatmap(&mut graphics, &enabled_heatmap(), selection);

        assert_eq!(first.len(), 1);
        assert!(second.is_empty());
    }

    #[test]
    fn update_weight_heatmap_applies_red_when_enabled_with_matching_bone() {
        let mut graphics = build_graphics_with_single_skinned_mesh(5);

        update_weight_heatmap(&mut graphics, &enabled_heatmap(), Some(5));

        for vertex in &graphics.meshes[0].vertex_data.vertices {
            assert!((vertex.color[0] - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn update_weight_heatmap_restores_base_colors_when_disabled() {
        let mut graphics = build_graphics_with_single_skinned_mesh(5);
        let selection = Some(5);
        update_weight_heatmap(&mut graphics, &enabled_heatmap(), selection);

        let changed =
            update_weight_heatmap(&mut graphics, &WeightHeatmapState::default(), selection);

        assert_eq!(changed.len(), 1);
        for vertex in &graphics.meshes[0].vertex_data.vertices {
            assert!((vertex.color[0] - 0.2).abs() < 1e-5);
            assert!((vertex.color[3] - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn update_weight_heatmap_enabled_with_no_selection_keeps_base_colors() {
        let mut graphics = build_graphics_with_single_skinned_mesh(5);

        let changed = update_weight_heatmap(&mut graphics, &enabled_heatmap(), None);

        assert!(changed.is_empty());
        for vertex in &graphics.meshes[0].vertex_data.vertices {
            assert!((vertex.color[0] - Vertex::default().color[0]).abs() < 1e-5);
        }
    }

    #[test]
    fn a_mesh_that_joined_with_heatmap_colors_takes_its_base_colors_while_the_heatmap_is_off() {
        let mut colored_graphics = build_graphics_with_single_skinned_mesh(5);
        update_weight_heatmap(&mut colored_graphics, &enabled_heatmap(), Some(5));
        let mut graphics = GraphicsResources::default();

        graphics.meshes.append(&mut colored_graphics.meshes);
        let changed = update_weight_heatmap(&mut graphics, &WeightHeatmapState::default(), Some(5));

        assert_eq!(changed, vec![0]);
        for vertex in &graphics.meshes[0].vertex_data.vertices {
            assert!((vertex.color[0] - 0.2).abs() < 1e-5);
        }
    }

    #[test]
    fn a_mesh_that_joined_with_base_colors_is_colored_while_the_heatmap_is_on() {
        let mut graphics = build_graphics_with_single_skinned_mesh(5);
        update_weight_heatmap(&mut graphics, &enabled_heatmap(), Some(5));
        let mut joining_graphics = build_graphics_with_single_skinned_mesh(5);

        graphics.meshes.append(&mut joining_graphics.meshes);
        let changed = update_weight_heatmap(&mut graphics, &enabled_heatmap(), Some(5));

        assert_eq!(changed, vec![1]);
    }
}
