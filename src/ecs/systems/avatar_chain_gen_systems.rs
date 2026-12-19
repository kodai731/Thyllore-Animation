use crate::asset::AssetStorage;
use crate::ecs::component::{AvatarSetupState, CapsuleFitParams};
use crate::ecs::systems::avatar_collider_systems::{
    fit_body_collider, fit_body_colliders, head_capsule_collider,
};
use crate::ecs::systems::avatar_setup_systems::compute_bone_global_transform;
use crate::ecs::systems::avatar_setup_systems::{
    active_humanoid_mapping, find_active_avatar_setup, find_or_create_spring_bone_setup_entity,
};
use crate::ecs::systems::avatar_submesh_geometry_systems::{merge_submesh_geometry, SubmeshPart};
use crate::ecs::systems::avatar_submesh_role_systems::{
    collect_active_submesh_meshes, skin_geometry_to_model, skin_role_surfaces,
};
use crate::ecs::systems::model_load_systems::{
    find_active_model_component, find_active_model_component_mut,
};
use crate::ecs::systems::spring_bone_edit_systems::reset_spring_bone_state;
use crate::ecs::systems::spring_bone_systems::spring_space_for_entity;
use crate::ecs::systems::{
    begin_skeleton_edit, find_active_skeleton_id, record_skeleton_edit,
    refresh_after_skeleton_edit, remove_bone_subtree, revert_skeleton_edit, SkeletonEdit,
};
use crate::ecs::world::World;
use glam::Vec3;
use thyllore_anim_core::spring_bone::{
    add_generated_chains, ChainOrigin, ColliderShape, FittedCapsule, SpringBoneSetup, SpringChain,
    SpringJointParam,
};
use thyllore_avatar_core::cloth_setup::joint_half_thicknesses;
use thyllore_avatar_core::cloth_setup::root_head_capsule;
use thyllore_avatar_core::cloth_setup::{append_chain_bones, write_chain_weights, ChainBoneIds};
use thyllore_avatar_core::cloth_setup::{
    attachment_or_default, chain_name, default_root_of_submesh, BodyCollider, ChainGenInput,
    ChainGenParams, ChainGenReport, ChainGenRequest, ChainGenSettings, ChainPlacement,
    ChainWeightRecord, GeneratedBoneRecord, GeneratedChain, GeneratedJoint, HeadCapsuleRecord,
    InfluenceTarget, RootBandRecord, StrandPlacement, VertexInfluences,
};
use thyllore_avatar_core::cloth_setup::{
    cap_root_band, component_labels, compute_chain_weights, place_chains_with_strands,
    root_attachment_positions, RootBand,
};
use thyllore_avatar_core::cloth_setup::{collider_surfaces, retain_torso_skin, supports_garments};
use thyllore_avatar_core::cloth_setup::{SubmeshKey, SubmeshRole, SubmeshSelector};
use thyllore_avatar_core::collider::HeadCapsule;
use thyllore_avatar_core::collider::RoleBone;
use thyllore_avatar_core::humanoid::HumanoidRole;
use thyllore_math_core::world_y_axis;
use thyllore_vulkan_core::resource::GraphicsResources;

pub(super) struct GeneratedChainBones {
    pub report: ChainGenReport,
    pub chains: Vec<SpringChain>,
    pub root_collider: Option<FittedCapsule>,
}

fn generate_chain_bones(
    world: &World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    request: &ChainGenRequest,
) -> anyhow::Result<GeneratedChainBones> {
    let submeshes = resolve_target(world, assets, graphics, &request.target)?;
    let geometry = merge_submesh_geometry(graphics, submeshes)?;

    let root = find_root_bone(world, request.root)?;
    let body_collider = fit_body_collider(world, assets, graphics, geometry.skeleton_id, root);
    let geometry_to_model = {
        let skeleton = find_skeleton_mut(assets, geometry.skeleton_id)?;
        skin_geometry_to_model(skeleton, root as usize)
    };
    let mut skins = skin_role_surfaces(
        world,
        assets,
        graphics,
        geometry.skeleton_id,
        geometry_to_model,
    );
    let skeleton = find_skeleton_mut(assets, geometry.skeleton_id)?;
    let body = body_volume(world, skeleton);
    retain_torso_skin(&mut skins, |bone| body.role_of(bone));
    skins.extend(collider_surfaces(&body.colliders));
    let root_global = compute_bone_global_transform(skeleton, root as usize);
    let model_to_geometry = geometry_to_model
        .try_inverse()
        .ok_or_else(|| anyhow::anyhow!("geometry transform of the skin is singular"))?;

    let to_model = |p: &Vec3| (geometry_to_model * p.extend(1.0)).truncate();
    let model_positions: Vec<Vec3> = geometry.positions.iter().map(to_model).collect();
    let input = ChainGenInput {
        positions: &model_positions,
        triangles: &geometry.triangles,
        root_position: root_global.w_axis.truncate(),
        root_bone: root,
        skins: &skins,
        tex_coords: &geometry.tex_coords,
        covered_vertices: &[],
        given_chains: &[],
    };
    let params = ChainGenParams {
        root: Some(request.root),
        attachment: request.attachment,
        target: request.target.clone(),
        settings: request.settings.clone(),
    };
    let model_to_root_local = root_global
        .try_inverse()
        .ok_or_else(|| anyhow::anyhow!("global transform of the root bone is singular"))?;
    let head_capsule = root_head_capsule(&input, &params);
    let root_collider = match head_capsule {
        Some(capsule) => Some(head_capsule_collider(&capsule, root, model_to_root_local)),
        None => body_collider,
    };
    let ChainPlacement {
        chains,
        strands,
        covered,
        support,
    } = place_chains_with_strands(&input, &params)?;
    let influences = compute_chain_weights(&input, &params, &chains, &covered);
    let hang_bone = support.map_or(root, |support| support.bone);

    let geometry_chains: Vec<GeneratedChain> = chains
        .iter()
        .map(|chain| GeneratedChain {
            joints: chain
                .joints
                .iter()
                .map(|joint| GeneratedJoint {
                    name: joint.name.clone(),
                    head: (model_to_geometry * joint.head.extend(1.0)).truncate(),
                })
                .collect(),
            tail: (model_to_geometry * chain.tail.extend(1.0)).truncate(),
            ..chain.clone()
        })
        .collect();
    let bone_ids = append_chain_bones(skeleton, hang_bone, &geometry_chains)?;

    let report = build_report(
        skeleton,
        &request.target,
        ReportSource {
            parts: &geometry.parts,
            chains: &chains,
            bone_ids: &bone_ids,
            root: hang_bone,
            influences: &influences,
            input: &input,
            strands,
            root_band: cap_root_band(&input, &params),
            head_capsule,
            component_labels: &component_labels(&input),
        },
    );

    for part in &geometry.parts {
        let part_influences = influences_of_part(part, &influences);
        if let Some(skin) = graphics.meshes[part.mesh_index].edit_skin_data() {
            write_chain_weights(skin, hang_bone, &bone_ids, &part_influences);
        }
    }

    let half_thicknesses = joint_half_thicknesses(&model_positions, &chains, &influences);
    let spring_chains = chains
        .iter()
        .zip(&bone_ids)
        .zip(&half_thicknesses)
        .map(|((chain, chain_bones), radii)| SpringChain {
            name: chain_name(&params, chain.column),
            tail_bone_id: Some(chain_bones.end),
            joints: chain_bones
                .joints
                .iter()
                .zip(radii)
                .map(|(&bone_id, &hit_radius)| SpringJointParam {
                    bone_id,
                    hit_radius,
                    ..SpringJointParam::default()
                })
                .collect(),
            origin: ChainOrigin::Generated {
                target: request.target.clone(),
                attachment: params.attachment,
            },
            ..SpringChain::default()
        })
        .collect();

    Ok(GeneratedChainBones {
        report,
        chains: spring_chains,
        root_collider,
    })
}

fn resolve_target(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    target: &SubmeshSelector,
) -> anyhow::Result<Vec<(SubmeshKey, usize)>> {
    let pairs = collect_active_submesh_meshes(world, assets, graphics);
    let matching: Vec<(SubmeshKey, usize)> = pairs
        .iter()
        .filter(|(key, _)| target.matches(key))
        .cloned()
        .collect();
    if matching.is_empty() {
        let available: Vec<String> = pairs
            .iter()
            .map(|(k, _)| format!("{}/{}", k.mesh, k.material))
            .collect();
        anyhow::bail!(
            "submesh not found: {}; available: {}",
            target,
            available.join(", ")
        );
    }

    let state = find_active_avatar_setup(world)
        .ok_or_else(|| anyhow::anyhow!("the model has no avatar setup"))?;
    let mut selected = Vec::new();
    let mut shared_root: Option<HumanoidRole> = None;
    for (key, mesh_index) in matching {
        let submesh_role = *state.submesh_roles.get(&key).ok_or_else(|| {
            anyhow::anyhow!("submesh role not set: {}/{}", key.mesh, key.material)
        })?;
        let default_root = match (default_root_of_submesh(submesh_role), target) {
            (Some(root), _) => root,
            (None, SubmeshSelector::Mesh(_)) => continue,
            (None, SubmeshSelector::Submesh(_)) => anyhow::bail!(
                "submesh role {:?} is not Hair or Garment: {}/{}",
                submesh_role,
                key.mesh,
                key.material
            ),
        };
        if let Some(previous) = shared_root.filter(|previous| *previous != default_root) {
            anyhow::bail!(
                "submeshes of {} hang from different roots ({} and {}); select one submesh",
                target,
                previous.unity_name(),
                default_root.unity_name()
            );
        }
        shared_root = Some(default_root);
        selected.push((key, mesh_index));
    }

    if selected.is_empty() {
        anyhow::bail!("no hair or garment submesh in {}", target);
    }
    Ok(selected)
}

fn influences_of_part(
    part: &SubmeshPart,
    influences: &[VertexInfluences],
) -> Vec<VertexInfluences> {
    influences
        .iter()
        .filter(|influence| part.contains(influence.vertex))
        .map(|influence| VertexInfluences {
            vertex: influence.vertex - part.vertex_offset,
            influences: influence.influences.clone(),
        })
        .collect()
}

struct BodyVolume {
    roles: Vec<RoleBone>,
    colliders: Vec<BodyCollider>,
}

impl BodyVolume {
    fn role_of(&self, bone: thyllore_model_core::BoneId) -> Option<HumanoidRole> {
        self.roles
            .iter()
            .find(|role_bone| role_bone.bone == bone)
            .map(|role_bone| role_bone.role)
    }
}

/// The volume a garment can rest on: the rig's colliders on torso bones in model space.
fn body_volume(world: &World, skeleton: &thyllore_model_core::Skeleton) -> BodyVolume {
    let mapping = active_humanoid_mapping(world);
    let roles: Vec<RoleBone> = mapping
        .by_role
        .iter()
        .filter(|(_, &bone)| bone < skeleton.bones.len())
        .map(|(&role, &bone)| RoleBone {
            role,
            bone: bone as thyllore_model_core::BoneId,
            head: compute_bone_global_transform(skeleton, bone)
                .w_axis
                .truncate(),
        })
        .collect();
    let placed: Vec<BodyCollider> = find_active_model_component::<SpringBoneSetup>(world)
        .into_iter()
        .flat_map(|setup| setup.colliders.iter())
        .filter(|def| (def.bone_id as usize) < skeleton.bones.len())
        .map(|def| {
            let bone_global = compute_bone_global_transform(skeleton, def.bone_id as usize);
            let place = |local: Vec3| (bone_global * local.extend(1.0)).truncate();
            let (radius, tail) = match def.shape {
                ColliderShape::Sphere { radius } => (radius, def.offset),
                ColliderShape::Capsule { radius, tail } => (radius, tail),
            };
            BodyCollider {
                bone: def.bone_id,
                head: place(def.offset),
                tail: place(tail),
                radius,
            }
        })
        .collect();
    let volume = BodyVolume {
        roles,
        colliders: Vec::new(),
    };
    let colliders: Vec<BodyCollider> = placed
        .into_iter()
        .filter(|collider| volume.role_of(collider.bone).is_none_or(supports_garments))
        .collect();
    BodyVolume {
        colliders,
        ..volume
    }
}

fn find_root_bone(
    world: &World,
    root: HumanoidRole,
) -> anyhow::Result<thyllore_model_core::BoneId> {
    let bone_index = active_humanoid_mapping(world)
        .bone_of(root)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "humanoid role {} is not mapped; confirm the mapping in Avatar Setup",
                root.unity_name()
            )
        })?;
    Ok(bone_index as thyllore_model_core::BoneId)
}

fn find_skeleton_mut(
    assets: &mut AssetStorage,
    skeleton_id: thyllore_anim_core::SkeletonId,
) -> anyhow::Result<&mut thyllore_model_core::Skeleton> {
    assets
        .skeletons
        .values_mut()
        .find(|sa| sa.skeleton_id == skeleton_id)
        .map(|sa| &mut sa.skeleton)
        .ok_or_else(|| anyhow::anyhow!("skeleton not found: {:?}", skeleton_id))
}

struct ReportSource<'a> {
    parts: &'a [SubmeshPart],
    chains: &'a [GeneratedChain],
    bone_ids: &'a [ChainBoneIds],
    root: thyllore_model_core::BoneId,
    influences: &'a [VertexInfluences],
    input: &'a ChainGenInput<'a>,
    strands: Option<StrandPlacement>,
    root_band: Option<RootBand>,
    head_capsule: Option<HeadCapsule>,
    component_labels: &'a [usize],
}

fn root_band_record(band: RootBand, root_position: Vec3) -> RootBandRecord {
    let root_height = root_position.dot(world_y_axis());
    RootBandRecord {
        equator_height: root_height - band.equator_progress,
        height: root_height - band.progress,
        center: band.center.to_array(),
    }
}

fn bone_records(
    skeleton: &thyllore_model_core::Skeleton,
    source: &ReportSource,
) -> Vec<GeneratedBoneRecord> {
    source
        .chains
        .iter()
        .enumerate()
        .flat_map(|(ci, chain)| {
            let bone_name = |bone_id: thyllore_model_core::BoneId| {
                skeleton.bones[bone_id as usize].name.clone()
            };
            let last_joint = chain.joints.len().saturating_sub(1);
            let joints = chain.joints.iter().enumerate().map(move |(ji, joint)| {
                let parent_id = if ji == 0 {
                    source.root
                } else {
                    source.bone_ids[ci].joints[ji - 1]
                };
                GeneratedBoneRecord {
                    name: joint.name.clone(),
                    parent: bone_name(parent_id),
                    head: joint.head.to_array(),
                    tail: (ji == last_joint).then(|| chain.tail.to_array()),
                }
            });
            let end = source.bone_ids[ci]
                .joints
                .last()
                .map(|&last| GeneratedBoneRecord {
                    name: bone_name(source.bone_ids[ci].end),
                    parent: bone_name(last),
                    head: chain.tail.to_array(),
                    tail: None,
                });
            joints.chain(end)
        })
        .collect()
}

fn weight_records(
    skeleton: &thyllore_model_core::Skeleton,
    source: &ReportSource,
) -> Vec<ChainWeightRecord> {
    let bone_name_of = |target_bone: &InfluenceTarget| match target_bone {
        InfluenceTarget::Root => skeleton.bones[source.root as usize].name.clone(),
        InfluenceTarget::Joint { chain, joint } => {
            let bid = source.bone_ids[*chain].joints[*joint];
            skeleton.bones[bid as usize].name.clone()
        }
        InfluenceTarget::Bone(bone) => skeleton.bones[*bone as usize].name.clone(),
    };

    let mut vertex_weights = Vec::new();
    for part in source.parts {
        let part_label = format!("{}:{}", part.key.mesh, part.key.material);
        for influence in influences_of_part(part, source.influences) {
            let merged_vertex = (influence.vertex + part.vertex_offset) as usize;
            let position = source.input.positions[merged_vertex].to_array();
            let component = source.component_labels[merged_vertex] as u32;
            vertex_weights.extend(influence.influences.iter().map(|(target_bone, weight)| {
                ChainWeightRecord {
                    mesh: part_label.clone(),
                    vertex: influence.vertex,
                    component,
                    bone: bone_name_of(target_bone),
                    weight: *weight,
                    position,
                }
            }));
        }
    }
    vertex_weights
}

fn build_report(
    skeleton: &thyllore_model_core::Skeleton,
    target: &SubmeshSelector,
    source: ReportSource,
) -> ChainGenReport {
    let (strand_mode, strand_centerlines) = match &source.strands {
        Some(strands) => (Some(strands.mode), strands.centerlines.clone()),
        None => (None, Vec::new()),
    };
    ChainGenReport {
        target: target.to_string(),
        bones: bone_records(skeleton, &source),
        vertex_weights: weight_records(skeleton, &source),
        root_band: source
            .root_band
            .map(|band| root_band_record(band, source.input.root_position)),
        head_capsule: source.head_capsule.map(|capsule| HeadCapsuleRecord {
            bottom: capsule.bottom.to_array(),
            top: capsule.top.to_array(),
            radius: capsule.radius,
        }),
        attachment_positions: root_attachment_positions(source.input.skins, source.input.root_bone)
            .into_iter()
            .map(|position| position.to_array())
            .collect(),
        strand_mode,
        strand_centerlines,
    }
}

/// Replaces the chains generated earlier on the same target: their bones go, their weights fold back
/// into the root, and the new chains are registered as spring chains.
pub fn generate_and_apply_chain_bones(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    request: &ChainGenRequest,
) -> anyhow::Result<()> {
    let skeleton_id =
        find_active_skeleton_id(world).ok_or_else(|| anyhow::anyhow!("no skeleton is loaded"))?;
    let mut edit = begin_skeleton_edit(world, assets, graphics, skeleton_id)?;
    let has_fitted = find_active_model_component::<SpringBoneSetup>(world)
        .is_some_and(|setup| setup.has_fitted_body_colliders());
    if !has_fitted {
        fit_body_colliders(world, assets, graphics, &CapsuleFitParams::default());
    }
    match replace_generated_chains(world, assets, graphics, &mut edit, request) {
        Ok((replaced, generated)) => {
            apply_chain_generation(world, assets, graphics, generated, replaced);
            record_skeleton_edit(world, assets, graphics, edit, "Generate chains");
            Ok(())
        }
        Err(e) => {
            revert_skeleton_edit(world, assets, graphics, edit);
            Err(e)
        }
    }
}

fn remove_generated_chains(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &mut SkeletonEdit,
    target: &SubmeshSelector,
) -> anyhow::Result<usize> {
    let mut removed_chains = 0;
    while let Some(root_joint) = first_generated_root_joint(world, target) {
        remove_bone_subtree(world, assets, graphics, edit, root_joint)?;
        removed_chains += 1;
    }
    Ok(removed_chains)
}

fn replace_generated_chains(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &mut SkeletonEdit,
    request: &ChainGenRequest,
) -> anyhow::Result<(usize, GeneratedChainBones)> {
    let replaced = remove_generated_chains(world, assets, graphics, edit, &request.target)?;
    let generated = generate_chain_bones(world, assets, graphics, request)?;
    Ok((replaced, generated))
}

fn first_generated_root_joint(
    world: &World,
    target: &SubmeshSelector,
) -> Option<thyllore_model_core::BoneId> {
    find_active_model_component::<SpringBoneSetup>(world)
        .into_iter()
        .flat_map(|setup| setup.chains.iter())
        .find(|chain| chain.origin.is_generated_on(target))
        .and_then(|chain| chain.joints.first())
        .map(|joint| joint.bone_id)
}

fn apply_chain_generation(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    generated: GeneratedChainBones,
    replaced_chains: usize,
) {
    let report = generated.report;
    let bone_count = report.bones.len();
    let chain_count = generated.chains.len();

    let has_root_collider = generated.root_collider.is_some();
    register_spring_chains(world, generated.chains, generated.root_collider);
    if let Some(skeleton_id) = find_active_skeleton_id(world) {
        refresh_after_skeleton_edit(world, assets, graphics, skeleton_id);
    }
    if let Some(state) = find_active_model_component_mut::<AvatarSetupState>(world) {
        state.chain_gen_report = Some(report);
    }

    let collider_note = if has_root_collider {
        " with a fitted root collider"
    } else {
        " without a root collider (no skin vertices on the root bone)"
    };
    match replaced_chains {
        0 => msg_info!(
            "Generated {} chain bones in {} spring chains{}",
            bone_count,
            chain_count,
            collider_note
        ),
        replaced => msg_info!(
            "Generated {} chain bones in {} spring chains{}, replacing {} chains",
            bone_count,
            chain_count,
            collider_note,
            replaced
        ),
    }
}

fn register_spring_chains(
    world: &mut World,
    chains: Vec<SpringChain>,
    root_collider: Option<FittedCapsule>,
) {
    let Some(entity) = find_or_create_spring_bone_setup_entity(world) else {
        msg_warn!("Generated chains are not spring chains: no animated model entity");
        return;
    };
    let spring_space = spring_space_for_entity(world, entity);
    let Some(mut setup) = world.get_component_mut::<SpringBoneSetup>(entity) else {
        return;
    };
    add_generated_chains(&mut setup, chains, root_collider, spring_space);

    reset_spring_bone_state(world);
}

/// The generation the setup asks for on one submesh: `None` when its role has no chain root or the
/// root's humanoid bone is not mapped.
pub fn submesh_chain_request(
    state: &AvatarSetupState,
    key: &SubmeshKey,
) -> Option<ChainGenRequest> {
    let role = *state.submesh_roles.get(key)?;
    let root = default_root_of_submesh(role)?;
    let bone_index = *state.mapping.by_role.get(&root)?;
    state.bones.get(bone_index)?;

    Some(ChainGenRequest {
        target: SubmeshSelector::Submesh(key.clone()),
        root,
        attachment: attachment_or_default(Some(root), state.submesh_attachments.get(key).copied()),
        settings: state.chain_gen.clone(),
    })
}

/// One request per submesh of the active model that has `role` and can take chains.
pub fn role_chain_requests(world: &World, role: SubmeshRole) -> Vec<ChainGenRequest> {
    let Some(state) = find_active_avatar_setup(world) else {
        return Vec::new();
    };
    state
        .submesh_roles
        .iter()
        .filter(|(_, submesh_role)| **submesh_role == role)
        .filter_map(|(key, _)| submesh_chain_request(state, key))
        .collect()
}

pub fn set_chain_gen_settings(world: &mut World, settings: ChainGenSettings) {
    if let Some(state) = find_active_model_component_mut::<AvatarSetupState>(world) {
        state.chain_gen = settings;
    }
}
