use std::collections::HashSet;

use thyllore_avatar_core::expression::find_mirror_channel;
use thyllore_avatar_core::expression::group_channels;
use thyllore_avatar_core::expression::ExpressionGrouping;
use thyllore_model_core::MeshMorph;

use crate::asset::AssetStorage;
use crate::ecs::component::{
    AppliedMorphWeights, MorphChannelCatalog, MorphClipOverride, MorphWeights, ShownMorphWeights,
};
use crate::ecs::resource::{BlendShapeInspectorState, TimelineState};
use crate::ecs::world::{Entity, MeshRef, Parent, World};
use thyllore_vulkan_core::resource::GraphicsResources;
use thyllore_vulkan_core::resource::MeshBuffer;

pub fn apply_morph_weights(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &mut GraphicsResources,
) -> Vec<usize> {
    let pending = collect_pending_morph_updates(world, assets, graphics);

    let mut updated_meshes = Vec::with_capacity(pending.len());
    for (entity, mesh_idx, weights) in pending {
        apply_morph_to_mesh(&mut graphics.meshes[mesh_idx], &weights);
        world.insert_component(entity, AppliedMorphWeights { weights });
        updated_meshes.push(mesh_idx);
    }

    updated_meshes
}

pub fn find_morph_channel_names(
    world: &World,
    entity: Entity,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> Option<Vec<String>> {
    find_mesh_morph(world, entity, assets, graphics).map(MeshMorph::channel_names)
}

pub fn attach_morph_channel_catalogs(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    entities: &[Entity],
) {
    let catalogs: Vec<(Entity, MorphChannelCatalog)> = entities
        .iter()
        .filter_map(|&entity| {
            let morph = find_mesh_morph(world, entity, assets, graphics)?;
            let catalog = MorphChannelCatalog {
                names: morph.channel_names(),
                deforming_channels: find_deforming_morph_channels(world, entity, assets, graphics),
            };
            Some((entity, catalog))
        })
        .collect();

    for (entity, catalog) in catalogs {
        world.insert_component(entity, catalog);
    }
}

fn find_deforming_morph_channels(
    world: &World,
    entity: Entity,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> Vec<usize> {
    let deforming_names: HashSet<&str> = find_morph_siblings(world, entity, assets, graphics)
        .into_iter()
        .filter_map(|sibling| find_mesh_morph(world, sibling, assets, graphics))
        .flat_map(|morph| &morph.channels)
        .filter(|channel| channel.deforms_mesh())
        .map(|channel| channel.name.as_str())
        .collect();

    let Some(morph) = find_mesh_morph(world, entity, assets, graphics) else {
        return Vec::new();
    };

    morph
        .channels
        .iter()
        .enumerate()
        .filter(|(_, channel)| deforming_names.contains(channel.name.as_str()))
        .map(|(channel_index, _)| channel_index)
        .collect()
}

pub fn find_mesh_morph<'a>(
    world: &World,
    entity: Entity,
    assets: &AssetStorage,
    graphics: &'a GraphicsResources,
) -> Option<&'a MeshMorph> {
    let mesh_ref = world.get_component::<MeshRef>(entity)?;
    let mesh_idx = assets.get_mesh(mesh_ref.mesh_asset_id)?.graphics_mesh_index;
    graphics.meshes.get(mesh_idx).map(|mesh| &mesh.morph)
}

pub fn set_morph_weight(
    world: &mut World,
    entity: Entity,
    channel: usize,
    weight: f32,
    channel_names: &[String],
) {
    let clamped = weight.clamp(0.0, 1.0);

    let mirror_edit = world
        .get_resource::<BlendShapeInspectorState>()
        .is_some_and(|state| state.mirror_edit);
    let mirror_channel = if mirror_edit {
        find_mirror_channel_index(channel_names, channel)
    } else {
        None
    };

    let channel_weights: Vec<(usize, f32)> = std::iter::once(channel)
        .chain(mirror_channel)
        .map(|target| (target, clamped))
        .collect();
    set_morph_channel_weights(world, entity, &channel_weights);
}

/// The weights on display, which are the user's own until the first frame derived them.
pub fn shown_morph_weights(world: &World, entity: Entity) -> Option<Vec<f32>> {
    if let Some(shown) = world.get_component::<ShownMorphWeights>(entity) {
        return Some(shown.weights.clone());
    }

    world
        .get_component::<MorphWeights>(entity)
        .map(|authored| authored.weights.clone())
}

/// Only the given channels take the edit, and at the timeline's time they show it instead of the clip.
pub(crate) fn set_morph_channel_weights(
    world: &mut World,
    entity: Entity,
    channel_weights: &[(usize, f32)],
) {
    let edit_time = world
        .get_resource::<TimelineState>()
        .map(|timeline| timeline.current_time);
    let Some(authored) = world.get_component_mut::<MorphWeights>(entity) else {
        return;
    };

    let mut edited_channels = Vec::with_capacity(channel_weights.len());
    for &(channel, weight) in channel_weights {
        if let Some(slot) = authored.weights.get_mut(channel) {
            *slot = weight;
            edited_channels.push(channel);
        }
    }

    authored.clip_override = edit_time.map(|time| {
        let mut channels = authored.channels_overriding_clip_at(time).to_vec();
        channels.extend(edited_channels);
        channels.sort_unstable();
        channels.dedup();
        MorphClipOverride { time, channels }
    });
}

fn find_mirror_channel_index(channel_names: &[String], channel: usize) -> Option<usize> {
    let mirror_name = find_mirror_channel(channel_names.get(channel)?)?;
    channel_names.iter().position(|name| *name == mirror_name)
}

pub fn find_morph_siblings(
    world: &World,
    entity: Entity,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> Vec<Entity> {
    let Some(source_mesh) = find_mesh_morph(world, entity, assets, graphics)
        .map(|morph| &morph.source_mesh)
        .filter(|source_mesh| !source_mesh.is_empty())
    else {
        return vec![entity];
    };
    let Some(parent) = world.get_component::<Parent>(entity).map(|parent| parent.0) else {
        return vec![entity];
    };

    let is_sibling = |candidate: Entity| {
        candidate == entity
            || (world
                .get_component::<Parent>(candidate)
                .map(|parent| parent.0)
                == Some(parent)
                && find_mesh_morph(world, candidate, assets, graphics)
                    .is_some_and(|morph| morph.source_mesh == *source_mesh))
    };

    world
        .iter_components::<MorphWeights>()
        .map(|(candidate, _)| candidate)
        .filter(|&candidate| is_sibling(candidate))
        .collect()
}

pub(crate) fn for_each_morph_sibling(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    entity: Entity,
    mut apply: impl FnMut(&mut World, Entity, &MeshMorph),
) {
    let siblings = find_morph_siblings(world, entity, assets, graphics);
    for sibling in siblings {
        let Some(morph) = find_mesh_morph(world, sibling, assets, graphics) else {
            continue;
        };
        apply(world, sibling, morph);
    }
}

pub fn set_morph_weight_on_siblings(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    entity: Entity,
    channel_name: &str,
    weight: f32,
) {
    for_each_morph_sibling(world, assets, graphics, entity, |world, sibling, morph| {
        let Some(sibling_channel) = morph.channel_index(channel_name) else {
            return;
        };
        let channel_names = morph.channel_names();
        set_morph_weight(world, sibling, sibling_channel, weight, &channel_names);
    });
}

pub fn reset_morph_weights_on_siblings(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    entity: Entity,
) {
    for_each_morph_sibling(world, assets, graphics, entity, |world, sibling, morph| {
        reset_morph_weights(world, sibling, morph);
    });
}

pub fn reset_morph_weights(world: &mut World, entity: Entity, morph: &MeshMorph) {
    let preserved_channels: Vec<usize> =
        group_channels(&morph.channel_names(), ExpressionGrouping::shared())
            .into_iter()
            .filter(|group| group.exclude_from_reset)
            .flat_map(|group| group.channel_indices)
            .collect();

    let default_weights: Vec<(usize, f32)> = morph
        .channels
        .iter()
        .enumerate()
        .filter(|(channel, _)| !preserved_channels.contains(channel))
        .map(|(channel, morph_channel)| (channel, morph_channel.default_weight))
        .collect();
    set_morph_channel_weights(world, entity, &default_weights);
}

fn collect_pending_morph_updates(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> Vec<(Entity, usize, Vec<f32>)> {
    world
        .iter_components::<ShownMorphWeights>()
        .filter_map(|(entity, shown)| {
            let mesh_ref = world.get_component::<MeshRef>(entity)?;
            let mesh_idx = assets.get_mesh(mesh_ref.mesh_asset_id)?.graphics_mesh_index;
            let mesh = graphics.meshes.get(mesh_idx)?;
            if mesh.morph.channels.is_empty() {
                return None;
            }

            let is_unchanged = world
                .get_component::<AppliedMorphWeights>(entity)
                .is_some_and(|applied| applied.weights == shown.weights);
            if is_unchanged {
                return None;
            }

            Some((entity, mesh_idx, shown.weights.clone()))
        })
        .collect()
}

fn apply_morph_to_mesh(mesh: &mut MeshBuffer, weights: &[f32]) {
    let base_positions: Vec<[f32; 3]> = mesh
        .base_vertices
        .iter()
        .map(|v| [v.pos.x, v.pos.y, v.pos.z])
        .collect();

    let morphed =
        thyllore_model_core::accumulate_morph_positions(&base_positions, &mesh.morph, weights);

    for (i, pos) in morphed.iter().enumerate() {
        if i < mesh.vertex_data.vertices.len() {
            mesh.vertex_data.vertices[i].pos.x = pos[0];
            mesh.vertex_data.vertices[i].pos.y = pos[1];
            mesh.vertex_data.vertices[i].pos.z = pos[2];
        }
    }

    if let Some(skin_data) = mesh.edit_skin_data() {
        for (i, pos) in morphed.iter().enumerate() {
            if i < skin_data.base_positions.len() {
                skin_data.base_positions[i].x = pos[0];
                skin_data.base_positions[i].y = pos[1];
                skin_data.base_positions[i].z = pos[2];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Vec2, Vec3, Vec4};
    use thyllore_model_core::{MeshMorph, MorphChannel, SparseDelta};
    use thyllore_vulkan_core::data::Vertex;

    fn make_test_mesh() -> MeshBuffer {
        let vertices = vec![
            Vertex::new(
                Vec3::new(0.0, 0.0, 0.0),
                Vec4::new(1.0, 1.0, 1.0, 1.0),
                Vec2::new(0.0, 0.0),
            ),
            Vertex::new(
                Vec3::new(1.0, 0.0, 0.0),
                Vec4::new(1.0, 1.0, 1.0, 1.0),
                Vec2::new(1.0, 0.0),
            ),
            Vertex::new(
                Vec3::new(0.0, 1.0, 0.0),
                Vec4::new(1.0, 1.0, 1.0, 1.0),
                Vec2::new(0.0, 1.0),
            ),
        ];
        let mut mesh = MeshBuffer::default();
        mesh.vertex_data.vertices = vertices.clone();
        mesh.base_vertices = vertices;
        mesh.morph = MeshMorph {
            source_mesh: String::new(),
            channels: vec![MorphChannel {
                name: "test".to_string(),
                default_weight: 0.0,
                position_deltas: vec![
                    SparseDelta {
                        vertex_index: 0,
                        delta: [0.0, 1.0, 0.0],
                    },
                    SparseDelta {
                        vertex_index: 2,
                        delta: [0.0, -0.5, 0.0],
                    },
                ],
                normal_deltas: Vec::new(),
            }],
        };
        mesh
    }

    fn make_morph_world(channel_count: usize) -> (World, Entity) {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert_component(
            entity,
            MorphWeights {
                weights: vec![0.0; channel_count],
                clip_override: None,
            },
        );
        (world, entity)
    }

    fn named_morph(names: &[&str], default_weights: &[f32]) -> MeshMorph {
        MeshMorph {
            source_mesh: String::new(),
            channels: names
                .iter()
                .enumerate()
                .map(|(index, name)| MorphChannel {
                    name: name.to_string(),
                    default_weight: default_weights.get(index).copied().unwrap_or(0.0),
                    position_deltas: Vec::new(),
                    normal_deltas: Vec::new(),
                })
                .collect(),
        }
    }

    fn channel_names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn morph_weights_of(world: &World, entity: Entity) -> Vec<f32> {
        world
            .get_component::<MorphWeights>(entity)
            .unwrap()
            .weights
            .clone()
    }

    #[test]
    fn test_apply_morph_to_mesh_full_weight() {
        let mut mesh = make_test_mesh();
        apply_morph_to_mesh(&mut mesh, &[1.0]);

        assert!((mesh.vertex_data.vertices[0].pos.x - 0.0).abs() < 1e-6);
        assert!((mesh.vertex_data.vertices[0].pos.y - 1.0).abs() < 1e-6);
        assert!((mesh.vertex_data.vertices[0].pos.z - 0.0).abs() < 1e-6);

        assert!((mesh.vertex_data.vertices[1].pos.x - 1.0).abs() < 1e-6);
        assert!((mesh.vertex_data.vertices[1].pos.y - 0.0).abs() < 1e-6);

        assert!((mesh.vertex_data.vertices[2].pos.x - 0.0).abs() < 1e-6);
        assert!((mesh.vertex_data.vertices[2].pos.y - 0.5).abs() < 1e-6);
    }

    #[test]
    fn test_apply_morph_to_mesh_half_weight() {
        let mut mesh = make_test_mesh();
        apply_morph_to_mesh(&mut mesh, &[0.5]);

        assert!((mesh.vertex_data.vertices[0].pos.y - 0.5).abs() < 1e-6);

        assert!((mesh.vertex_data.vertices[2].pos.y - 0.75).abs() < 1e-6);
    }

    #[test]
    fn test_apply_morph_to_mesh_zero_weight_is_noop() {
        let mut mesh = make_test_mesh();
        apply_morph_to_mesh(&mut mesh, &[0.0]);

        assert!((mesh.vertex_data.vertices[0].pos.x - 0.0).abs() < 1e-6);
        assert!((mesh.vertex_data.vertices[0].pos.y - 0.0).abs() < 1e-6);
        assert!((mesh.vertex_data.vertices[2].pos.y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_apply_morph_to_mesh_idempotent() {
        let mut mesh1 = make_test_mesh();
        apply_morph_to_mesh(&mut mesh1, &[1.0]);
        apply_morph_to_mesh(&mut mesh1, &[0.5]);

        let mut mesh2 = make_test_mesh();
        apply_morph_to_mesh(&mut mesh2, &[0.5]);

        for i in 0..3 {
            assert!(
                (mesh1.vertex_data.vertices[i].pos.x - mesh2.vertex_data.vertices[i].pos.x).abs()
                    < 1e-6
            );
            assert!(
                (mesh1.vertex_data.vertices[i].pos.y - mesh2.vertex_data.vertices[i].pos.y).abs()
                    < 1e-6
            );
            assert!(
                (mesh1.vertex_data.vertices[i].pos.z - mesh2.vertex_data.vertices[i].pos.z).abs()
                    < 1e-6
            );
        }
    }

    #[test]
    fn test_set_morph_weight_clamps() {
        let names = channel_names(&["eye_angry", "mouth_smile"]);
        let (mut world, entity) = make_morph_world(names.len());

        set_morph_weight(&mut world, entity, 0, 1.5, &names);
        set_morph_weight(&mut world, entity, 1, -0.5, &names);

        assert_eq!(morph_weights_of(&world, entity), vec![1.0, 0.0]);
    }

    #[test]
    fn test_set_morph_weight_mirrors_when_enabled() {
        let names = channel_names(&["eye_angry_L", "eye_angry_R", "mouth_smile"]);
        let (mut world, entity) = make_morph_world(names.len());
        world.insert_resource(BlendShapeInspectorState {
            mirror_edit: true,
            ..Default::default()
        });

        set_morph_weight(&mut world, entity, 1, 0.4, &names);

        assert_eq!(morph_weights_of(&world, entity), vec![0.4, 0.4, 0.0]);
    }

    #[test]
    fn test_set_morph_weight_does_not_mirror_when_disabled() {
        let names = channel_names(&["eye_angry_L", "eye_angry_R"]);
        let (mut world, entity) = make_morph_world(names.len());
        world.insert_resource(BlendShapeInspectorState::default());

        set_morph_weight(&mut world, entity, 0, 0.7, &names);

        assert_eq!(morph_weights_of(&world, entity), vec![0.7, 0.0]);
    }

    #[test]
    fn test_reset_morph_weights_keeps_excluded_groups() {
        let morph = named_morph(&["eye_angry", "Shrink", "mouth_smile"], &[]);
        let (mut world, entity) = make_morph_world(morph.channels.len());
        world.insert_component(
            entity,
            MorphWeights {
                weights: vec![0.5, 1.0, 0.3],
                clip_override: None,
            },
        );

        reset_morph_weights(&mut world, entity, &morph);

        assert_eq!(morph_weights_of(&world, entity), vec![0.0, 1.0, 0.0]);
    }

    #[test]
    fn test_reset_morph_weights_returns_to_default_weight() {
        let morph = named_morph(&["Toe_heels", "mouth_smile"], &[1.0, 0.0]);
        let (mut world, entity) = make_morph_world(morph.channels.len());
        world.insert_component(
            entity,
            MorphWeights {
                weights: vec![0.2, 0.7],
                clip_override: None,
            },
        );

        reset_morph_weights(&mut world, entity, &morph);

        assert_eq!(morph_weights_of(&world, entity), vec![1.0, 0.0]);
    }

    #[test]
    fn test_morph_weights_from_defaults_uses_channel_default_weight() {
        let morph = named_morph(&["Toe_heels", "Corset", "mouth_smile"], &[1.0, 1.0, 0.0]);

        assert_eq!(
            MorphWeights::from_defaults(&morph).weights,
            vec![1.0, 1.0, 0.0]
        );
    }
}
