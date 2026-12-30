use crate::ecs::component::CapsuleFitParams;
use thyllore_avatar_core::cloth_setup::HiddenMaskParams;
use thyllore_avatar_core::cloth_setup::RootAttachment;
use thyllore_avatar_core::cloth_setup::{SubmeshKey, SubmeshRole};
use thyllore_avatar_core::humanoid::HumanoidRole;
use thyllore_avatar_core::vrchat::Platform;

use crate::asset::AssetStorage;
use crate::ecs::events::{send_dialog_request, DialogRequest, UiCommand};
use crate::ecs::resource::{AssetEditCommand, AssetEditQueue};
use crate::ecs::systems::model_load_systems::find_active_model_entity;
use crate::ecs::systems::{
    compute_hidden_triangles, export_unity_avatar, fit_body_colliders, open_avatar_setup,
    rebuild_humanoid_rig, save_humanoid_mapping, save_material_textures, select_submesh_entity,
    set_avatar_rank_platform, set_body_collider_fit, set_chain_gen_settings, set_humanoid_role,
    set_material_texture, set_submesh_attachment, set_submesh_role, use_existing_bones_as_springs,
};
use crate::ecs::world::World;
use thyllore_anim_core::BoneId;
use thyllore_avatar_core::cloth_setup::{ChainGenRequest, ChainGenSettings};
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum AvatarSetupEvent {
    OpenAvatarSetup,
    SetHumanoidRole {
        role: HumanoidRole,
        bone: Option<usize>,
    },
    SaveHumanoidMapping,
    SetAvatarRankPlatform(Platform),
    SetBodyColliderFit(CapsuleFitParams),
    ExportUnityAvatar,
    UseExistingBonesAsSprings {
        root: BoneId,
        min_joints: u32,
    },
    FitBodyColliders {
        params: CapsuleFitParams,
    },
    PickMaterialTexture {
        material: String,
    },
    ClearMaterialTexture {
        material: String,
    },
    SaveMaterialTextures,
    SetSubmeshRole {
        key: SubmeshKey,
        role: SubmeshRole,
    },
    SetSubmeshAttachment {
        key: SubmeshKey,
        attachment: Option<RootAttachment>,
    },
    SelectSubmesh {
        key: SubmeshKey,
    },
    GenerateChainBones {
        request: ChainGenRequest,
    },
    SetChainGenSettings {
        settings: ChainGenSettings,
    },
    ComputeHiddenTriangles {
        params: HiddenMaskParams,
    },
}

impl UiCommand for AvatarSetupEvent {
    fn apply(
        self: Box<Self>,
        world: &mut World,
        assets: &mut AssetStorage,
        graphics: &GraphicsResources,
    ) {
        match *self {
            AvatarSetupEvent::OpenAvatarSetup => open_avatar_setup(world),
            AvatarSetupEvent::SetHumanoidRole { role, bone } => {
                set_humanoid_role(world, role, bone)
            }
            AvatarSetupEvent::SaveHumanoidMapping => {
                save_humanoid_mapping(world);
                if let Some(model_entity) = find_active_model_entity(world) {
                    rebuild_humanoid_rig(world, assets, model_entity);
                }
            }
            AvatarSetupEvent::SetAvatarRankPlatform(platform) => {
                set_avatar_rank_platform(world, platform)
            }
            AvatarSetupEvent::SetBodyColliderFit(body_collider_fit) => {
                set_body_collider_fit(world, body_collider_fit)
            }
            AvatarSetupEvent::ExportUnityAvatar => export_unity_avatar(world, assets, graphics),
            AvatarSetupEvent::UseExistingBonesAsSprings { root, min_joints } => {
                use_existing_bones_as_springs(world, assets, root, min_joints)
            }
            AvatarSetupEvent::FitBodyColliders { params } => {
                fit_body_colliders(world, assets, graphics, &params)
            }
            AvatarSetupEvent::PickMaterialTexture { material } => {
                send_dialog_request(world, DialogRequest::PickMaterialTexture { material })
            }
            AvatarSetupEvent::ClearMaterialTexture { material } => {
                set_material_texture(world, &material, None)
            }
            AvatarSetupEvent::SaveMaterialTextures => save_material_textures(world),
            AvatarSetupEvent::SetSubmeshRole { key, role } => set_submesh_role(world, key, role),
            AvatarSetupEvent::SetSubmeshAttachment { key, attachment } => {
                set_submesh_attachment(world, key, attachment)
            }
            AvatarSetupEvent::SelectSubmesh { key } => {
                select_submesh_entity(world, assets, graphics, &key)
            }
            AvatarSetupEvent::GenerateChainBones { request } => {
                world
                    .resource_mut::<AssetEditQueue>()
                    .push(AssetEditCommand::GenerateChainBones { request });
            }
            AvatarSetupEvent::SetChainGenSettings { settings } => {
                set_chain_gen_settings(world, settings)
            }
            AvatarSetupEvent::ComputeHiddenTriangles { params } => {
                compute_hidden_triangles(world, assets, graphics, &params)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::events::EventQueue;

    #[test]
    fn test_pick_material_texture_sends_dialog_request() {
        let mut world = World::new();
        world.insert_resource(EventQueue::<DialogRequest>::default());
        let mut assets = AssetStorage::new();
        let graphics = GraphicsResources::default();

        Box::new(AvatarSetupEvent::PickMaterialTexture {
            material: "test_material".to_string(),
        })
        .apply(&mut world, &mut assets, &graphics);

        let requests: Vec<DialogRequest> = world
            .resource_mut::<EventQueue<DialogRequest>>()
            .drain()
            .collect();
        assert_eq!(
            requests,
            vec![DialogRequest::PickMaterialTexture {
                material: "test_material".to_string(),
            }]
        );
    }
}
