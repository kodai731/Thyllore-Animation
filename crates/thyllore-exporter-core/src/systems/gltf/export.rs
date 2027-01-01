use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{anyhow, Result};
use gltf::binary::Glb;
use gltf::json::{self};

use crate::components::exported_clip::ExportedClip;
use thyllore_anim_core::editable::clip_to_animation;
use thyllore_anim_core::{BoneId, Skeleton};
use thyllore_avatar_core::vrm::{build_vrmc_vrm_humanoid, VRMC_VRM};

use crate::systems::gltf::accessors::build_bone_to_node_map;
use crate::systems::gltf::channels::{replace_animations, write_animation_channels};
use crate::systems::gltf::extensions::merge_extension;
use crate::systems::gltf::glb::write_glb;
use crate::systems::gltf::minimal_json::build_minimal_gltf_json;

pub fn export_gltf_animation(
    source_glb_path: &Path,
    clip: &ExportedClip,
    skeleton: &Skeleton,
    output_path: &Path,
    vrm_humanoid_bones: &[(String, usize)],
) -> Result<()> {
    let raw_bytes = fs::read(source_glb_path)?;
    export_gltf_animation_from_bytes(&raw_bytes, clip, skeleton, output_path, vrm_humanoid_bones)
}

pub fn export_gltf_animation_from_bytes(
    source_glb_bytes: &[u8],
    clip: &ExportedClip,
    skeleton: &Skeleton,
    output_path: &Path,
    vrm_humanoid_bones: &[(String, usize)],
) -> Result<()> {
    let glb =
        Glb::from_slice(source_glb_bytes).map_err(|e| anyhow!("Failed to parse GLB: {:?}", e))?;

    let mut root: json::Root = json::Root::from_slice(&glb.json)
        .map_err(|e| anyhow!("Failed to parse glTF JSON: {:?}", e))?;

    let mut bin = glb.bin.map(|b| b.into_owned()).unwrap_or_default();

    let baked_clip = clip_to_animation(&clip.name, &clip.clip);

    replace_animations(&mut root, &mut bin, &baked_clip, skeleton)?;

    let bone_to_node = build_bone_to_node_map(skeleton, &root.nodes);
    write_vrm_humanoid(&mut root, vrm_humanoid_bones, &bone_to_node);

    write_glb(&root, bin, output_path)?;

    log!("glTF animation exported to {:?}", output_path);
    Ok(())
}

pub fn export_gltf_animation_only(
    clip: &ExportedClip,
    skeleton: &Skeleton,
    output_path: &Path,
    vrm_humanoid_bones: &[(String, usize)],
) -> anyhow::Result<()> {
    let baked_clip = clip_to_animation(&clip.name, &clip.clip);
    let mut root = build_minimal_gltf_json(skeleton)?;
    let mut bin = Vec::new();

    write_animation_channels(&mut root, &mut bin, &baked_clip, skeleton)?;

    let bone_to_node = build_bone_to_node_map(skeleton, &root.nodes);
    write_vrm_humanoid(&mut root, vrm_humanoid_bones, &bone_to_node);

    write_glb(&root, bin, output_path)?;

    log!("Animation-only glTF exported to {:?}", output_path);
    Ok(())
}

fn write_vrm_humanoid(
    root: &mut json::Root,
    humanoid_bones: &[(String, usize)],
    bone_to_node: &HashMap<BoneId, u32>,
) {
    if humanoid_bones.is_empty() {
        return;
    }
    let human_bones: Vec<(String, u32)> = humanoid_bones
        .iter()
        .filter_map(|(vrm_name, bone_index)| {
            let node = bone_to_node.get(&(*bone_index as BoneId))?;
            Some((vrm_name.clone(), *node))
        })
        .collect();
    merge_extension(root, VRMC_VRM, build_vrmc_vrm_humanoid(&human_bones));
}
