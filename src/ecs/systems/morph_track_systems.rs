use thyllore_anim_core::editable::sample_morph_tracks;
use thyllore_anim_core::editable::MorphTrackSample;

use crate::asset::AssetStorage;
use crate::ecs::component::{ClipSchedule, MorphWeights, ShownMorphWeights};
use crate::ecs::resource::{ClipLibrary, TimelineState};
use crate::ecs::world::{Entity, Parent, World};
use thyllore_anim_core::editable::{
    clip_recalculate_duration, curve_set_key, EditableAnimationClip,
};
use thyllore_vulkan_core::resource::GraphicsResources;

use super::morph_weight_systems::find_mesh_morph;
use super::scalar_clip_systems::{ensure_entity_clip_named, find_entity_clip_id};
use super::timeline::keyframe_edit::edit_clip;

const EXPRESSION_CLIP_NAME: &str = "Expression";

pub fn key_morph_weights(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &GraphicsResources,
    entity: Entity,
) {
    let Some(root) = world.get_component::<Parent>(entity).map(|parent| parent.0) else {
        return;
    };
    let Some(morph) = find_mesh_morph(world, entity, assets, graphics) else {
        return;
    };
    let source_mesh = morph.source_mesh.clone();
    let channel_names: Vec<String> = morph
        .channels
        .iter()
        .map(|channel| channel.name.clone())
        .collect();
    let Some(weights) = evaluate_shown_morph_weights(world, assets, graphics, entity) else {
        return;
    };
    let time = world
        .get_resource::<TimelineState>()
        .map_or(0.0, |timeline| timeline.current_time);

    let clip_id = ensure_entity_clip_named(world, assets, root, EXPRESSION_CLIP_NAME);
    let mut clip_library = world.resource_mut::<ClipLibrary>();
    edit_clip(&mut clip_library, clip_id, |clip| {
        let keyed_channels = channels_to_key(&channel_names, &weights, clip, &source_mesh);
        if keyed_channels.is_empty() {
            return false;
        }

        for (channel, weight) in keyed_channels {
            insert_morph_key(clip, &source_mesh, &channel, time, weight);
        }
        clip_recalculate_duration(clip);
        true
    });
}

fn channels_to_key(
    channel_names: &[String],
    weights: &[f32],
    clip: &EditableAnimationClip,
    source_mesh: &str,
) -> Vec<(String, f32)> {
    channel_names
        .iter()
        .zip(weights)
        .filter(|(name, weight)| {
            **weight != 0.0 || clip.get_morph_track(source_mesh, name).is_some()
        })
        .map(|(name, weight)| (name.clone(), *weight))
        .collect()
}

fn insert_morph_key(
    clip: &mut EditableAnimationClip,
    source_mesh: &str,
    channel: &str,
    time: f32,
    weight: f32,
) {
    let curve = &mut clip.get_or_add_morph_track(source_mesh, channel).curve;
    curve_set_key(curve, time, weight);
}

/// What the shown weights of every morph mesh derive from, apart from the weights the user set.
struct MorphPoseInputs<'a> {
    assets: &'a AssetStorage,
    graphics: &'a GraphicsResources,
    time: f32,
    playback: MorphPlayback,
    samples_by_root: Vec<(Entity, Vec<MorphTrackSample>)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MorphPlayback {
    Playing,
    Stopped,
}

/// `None` in a world without a timeline.
fn collect_morph_pose_inputs<'a>(
    world: &World,
    assets: &'a AssetStorage,
    graphics: &'a GraphicsResources,
) -> Option<MorphPoseInputs<'a>> {
    let timeline = world.get_resource::<TimelineState>()?;
    let time = timeline.current_time;
    let playback = if timeline.playing {
        MorphPlayback::Playing
    } else {
        MorphPlayback::Stopped
    };
    drop(timeline);

    Some(MorphPoseInputs {
        assets,
        graphics,
        time,
        playback,
        samples_by_root: collect_morph_samples_by_root(world, time),
    })
}

/// The user's weights, with the clip's on the channels it poses and the user did not edit at this time.
fn derive_shown_weights(
    world: &World,
    inputs: &MorphPoseInputs,
    entity: Entity,
    authored: &MorphWeights,
) -> Vec<f32> {
    let overriding_channels: &[usize] = match inputs.playback {
        MorphPlayback::Playing => &[],
        MorphPlayback::Stopped => authored.channels_overriding_clip_at(inputs.time),
    };
    let posed_by_clip: Vec<(usize, f32)> = sample_channel_weights(
        world,
        inputs.assets,
        inputs.graphics,
        entity,
        &inputs.samples_by_root,
    )
    .into_iter()
    .filter(|(channel, _)| !overriding_channels.contains(channel))
    .collect();

    let mut weights = authored.weights.clone();
    overwrite_channel_weights(&mut weights, &posed_by_clip);
    weights
}

/// The weights a morph mesh shows for the state the world is in now, which the frame has not posed yet.
pub fn evaluate_shown_morph_weights(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    entity: Entity,
) -> Option<Vec<f32>> {
    let authored = world.get_component::<MorphWeights>(entity)?;
    let Some(inputs) = collect_morph_pose_inputs(world, assets, graphics) else {
        return Some(authored.weights.clone());
    };

    Some(derive_shown_weights(world, &inputs, entity, authored))
}

/// Derives the weights every morph mesh shows at the timeline's time.
pub fn pose_morph_weights(world: &mut World, assets: &AssetStorage, graphics: &GraphicsResources) {
    let Some(inputs) = collect_morph_pose_inputs(world, assets, graphics) else {
        return;
    };

    let shown_weights: Vec<(Entity, ShownMorphWeights)> = world
        .iter_components::<MorphWeights>()
        .map(|(entity, authored)| {
            let weights = derive_shown_weights(world, &inputs, entity, authored);
            (entity, ShownMorphWeights { weights })
        })
        .collect();

    for (entity, shown) in shown_weights {
        let is_unchanged = world
            .get_component::<ShownMorphWeights>(entity)
            .is_some_and(|current| *current == shown);
        if !is_unchanged {
            world.insert_component(entity, shown);
        }
    }
}

fn collect_morph_samples_by_root(world: &World, time: f32) -> Vec<(Entity, Vec<MorphTrackSample>)> {
    let Some(clip_library) = world.get_resource::<ClipLibrary>() else {
        return Vec::new();
    };

    world
        .iter_components::<ClipSchedule>()
        .filter_map(|(root, _)| {
            let clip = clip_library.get(find_entity_clip_id(world, root)?)?;
            (!clip.morph_tracks.is_empty()).then(|| (root, sample_morph_tracks(clip, time)))
        })
        .collect()
}

fn sample_channel_weights(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    entity: Entity,
    samples_by_root: &[(Entity, Vec<MorphTrackSample>)],
) -> Vec<(usize, f32)> {
    let Some(root) = world.get_component::<Parent>(entity).map(|parent| parent.0) else {
        return Vec::new();
    };
    let Some((_, samples)) = samples_by_root
        .iter()
        .find(|(sampled_root, _)| *sampled_root == root)
    else {
        return Vec::new();
    };
    let Some(morph) = find_mesh_morph(world, entity, assets, graphics) else {
        return Vec::new();
    };

    samples
        .iter()
        .filter(|sample| sample.source_mesh == morph.source_mesh)
        .filter_map(|sample| {
            morph
                .channel_index(&sample.channel)
                .map(|index| (index, sample.weight.clamp(0.0, 1.0)))
        })
        .collect()
}

fn overwrite_channel_weights(weights: &mut [f32], channel_weights: &[(usize, f32)]) {
    for &(index, weight) in channel_weights {
        if let Some(slot) = weights.get_mut(index) {
            *slot = weight;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::MorphClipOverride;
    use crate::ecs::systems::morph_weight_systems::{set_morph_weight, shown_morph_weights};

    fn names(channels: &[&str]) -> Vec<String> {
        channels.iter().map(|name| name.to_string()).collect()
    }

    const FACE_CHANNELS: [&str; 2] = ["smile", "blink"];
    const SMILE: usize = 0;
    const BLINK: usize = 1;

    struct SmilingFace {
        world: World,
        assets: AssetStorage,
        graphics: GraphicsResources,
        face: Entity,
    }

    impl SmilingFace {
        fn new() -> Self {
            let mut world = World::new();
            world.insert_resource(ClipLibrary::default());
            world.insert_resource(TimelineState::default());
            let mut assets = AssetStorage::default();
            let mut graphics = GraphicsResources::default();

            let mut mesh = thyllore_vulkan_core::resource::MeshBuffer::default();
            mesh.morph = thyllore_model_core::MeshMorph {
                source_mesh: "face".to_string(),
                channels: FACE_CHANNELS
                    .iter()
                    .map(|name| thyllore_model_core::MorphChannel {
                        name: name.to_string(),
                        default_weight: 0.0,
                        position_deltas: Vec::new(),
                        normal_deltas: Vec::new(),
                    })
                    .collect(),
            };
            graphics.meshes.push(mesh);
            let mesh_asset = assets.add_mesh(crate::asset::MeshAsset {
                id: 0,
                name: "face".to_string(),
                graphics_mesh_index: 0,
                object_index: 0,
                material_id: None,
                skeleton_id: None,
                node_index: None,
                render_to_gbuffer: true,
            });

            let model = world.entity().with_name("model").build();
            let face = world
                .entity()
                .with_name("face")
                .with_parent(model)
                .with_mesh(mesh_asset, 0)
                .build();
            world.insert_component(face, MorphWeights::from_defaults(&graphics.meshes[0].morph));

            Self {
                world,
                assets,
                graphics,
                face,
            }
        }

        fn scrub_to(&mut self, time: f32) {
            self.world.resource_mut::<TimelineState>().current_time = time;
            pose_morph_weights(&mut self.world, &self.assets, &self.graphics);
        }

        fn set_channel(&mut self, channel: usize, weight: f32) {
            let channel_names = names(&FACE_CHANNELS);
            set_morph_weight(&mut self.world, self.face, channel, weight, &channel_names);
            pose_morph_weights(&mut self.world, &self.assets, &self.graphics);
        }

        fn set_smile(&mut self, weight: f32) {
            self.set_channel(SMILE, weight);
        }

        fn key_smile_at(&mut self, time: f32, weight: f32) {
            self.scrub_to(time);
            self.set_smile(weight);
            key_morph_weights(&mut self.world, &mut self.assets, &self.graphics, self.face);
        }

        fn shown_smile(&self) -> f32 {
            shown_morph_weights(&self.world, self.face).expect("face has weights")[SMILE]
        }

        fn authored(&self) -> MorphWeights {
            self.world
                .get_component::<MorphWeights>(self.face)
                .expect("face has weights")
                .clone()
        }
    }

    #[test]
    fn a_keyed_channel_shows_the_clip_away_from_the_time_of_its_edit() {
        let mut face = SmilingFace::new();
        face.key_smile_at(0.0, 1.0);
        face.key_smile_at(1.0, 0.0);

        face.scrub_to(0.5);
        face.set_smile(0.9);
        assert_eq!(face.shown_smile(), 0.9);

        face.scrub_to(0.0);
        assert_eq!(face.shown_smile(), 1.0);

        face.scrub_to(0.5);
        assert_eq!(face.shown_smile(), 0.9);
    }

    #[test]
    fn a_key_set_before_the_frame_poses_an_edit_takes_the_edited_weight() {
        let mut face = SmilingFace::new();
        face.set_smile(0.3);

        let channel_names = names(&FACE_CHANNELS);
        set_morph_weight(&mut face.world, face.face, SMILE, 0.7, &channel_names);
        key_morph_weights(&mut face.world, &mut face.assets, &face.graphics, face.face);

        face.scrub_to(5.0);
        assert_eq!(face.shown_smile(), 0.7);
    }

    #[test]
    fn posing_a_keyed_channel_leaves_the_weights_the_user_set() {
        let mut face = SmilingFace::new();
        face.key_smile_at(0.0, 1.0);
        face.key_smile_at(1.0, 0.0);
        face.scrub_to(0.5);
        face.set_smile(0.9);
        let authored_at_the_edit = face.authored();

        face.scrub_to(0.0);

        assert_eq!(face.authored(), authored_at_the_edit);
        assert_eq!(
            authored_at_the_edit.clip_override,
            Some(MorphClipOverride {
                time: 0.5,
                channels: vec![SMILE],
            })
        );
    }

    #[test]
    fn an_edit_of_one_channel_leaves_the_weight_set_for_a_channel_the_clip_poses() {
        let mut face = SmilingFace::new();
        face.key_smile_at(0.0, 0.8);
        face.set_smile(0.2);
        face.scrub_to(2.0);
        assert_eq!(face.shown_smile(), 0.8);

        face.set_channel(BLINK, 0.5);

        assert_eq!(face.authored().weights, vec![0.2, 0.5]);
        assert_eq!(face.shown_smile(), 0.8);
    }

    #[test]
    fn channels_edited_at_the_same_time_all_show_their_edit() {
        let mut face = SmilingFace::new();
        face.key_smile_at(0.0, 0.8);
        face.scrub_to(2.0);

        face.set_smile(0.3);
        face.set_channel(BLINK, 0.5);

        assert_eq!(face.shown_smile(), 0.3);
        assert_eq!(
            face.authored().clip_override,
            Some(MorphClipOverride {
                time: 2.0,
                channels: vec![SMILE, BLINK],
            })
        );
    }

    #[test]
    fn channels_to_key_takes_only_non_zero_weights_on_empty_clip() {
        let clip = EditableAnimationClip::new(0);

        let keys = channels_to_key(
            &names(&["smile", "blink", "angry"]),
            &[0.5, 0.0, 1.0],
            &clip,
            "face",
        );

        assert_eq!(
            keys,
            vec![("smile".to_string(), 0.5), ("angry".to_string(), 1.0)]
        );
    }

    #[test]
    fn channels_to_key_keeps_zero_weight_channels_that_already_have_a_track() {
        let mut clip = EditableAnimationClip::new(0);
        insert_morph_key(&mut clip, "face", "blink", 0.0, 1.0);

        let keys = channels_to_key(&names(&["smile", "blink"]), &[0.0, 0.0], &clip, "face");

        assert_eq!(keys, vec![("blink".to_string(), 0.0)]);
    }

    #[test]
    fn channels_to_key_ignores_tracks_of_another_source_mesh() {
        let mut clip = EditableAnimationClip::new(0);
        insert_morph_key(&mut clip, "body", "blink", 0.0, 1.0);

        let keys = channels_to_key(&names(&["blink"]), &[0.0], &clip, "face");

        assert!(keys.is_empty());
    }

    #[test]
    fn insert_morph_key_overwrites_key_at_same_time() {
        let mut clip = EditableAnimationClip::new(0);
        insert_morph_key(&mut clip, "face", "smile", 1.0, 0.2);
        insert_morph_key(&mut clip, "face", "smile", 1.0, 0.8);

        let track = clip
            .get_morph_track("face", "smile")
            .expect("smile track keyed");
        assert_eq!(track.curve.keyframes.len(), 1);
        assert_eq!(track.curve.keyframes[0].value, 0.8);
    }
}
