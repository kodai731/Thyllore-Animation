use std::collections::BTreeMap;

use thyllore_anim_core::spring_bone::CapsuleFitParams;
use thyllore_avatar_core::cloth_setup::{ChainGenReport, ChainGenSettings, RootAttachment};
use thyllore_avatar_core::cloth_setup::{SubmeshKey, SubmeshRole};
use thyllore_avatar_core::humanoid::BoneInput;
use thyllore_avatar_core::humanoid::GeometryWarning;
use thyllore_avatar_core::humanoid::MappingIssue;
use thyllore_avatar_core::humanoid::RestPose;
use thyllore_avatar_core::humanoid::{HumanoidMapping, UnresolvedRole};
use thyllore_avatar_core::stats::AvatarStats;
use thyllore_avatar_core::vrchat::{Platform, RankReport};

/// The avatar setup of the model entity that carries it: what the user edits and what is derived from it.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct AvatarSetupState {
    pub bones: Vec<BoneInput>,
    pub mapping: HumanoidMapping,
    pub unresolved: Vec<UnresolvedRole>,
    pub issues: Vec<MappingIssue>,
    pub geometry_warnings: Vec<GeometryWarning>,
    pub rest_pose: RestPose,
    pub missing_bone_names: Vec<String>,
    pub stats: AvatarStats,
    pub platform: Platform,
    pub rank: Option<RankReport>,
    pub submesh_roles: BTreeMap<SubmeshKey, SubmeshRole>,
    pub submesh_attachments: BTreeMap<SubmeshKey, RootAttachment>,
    pub hidden_triangles: BTreeMap<SubmeshKey, Vec<u32>>,
    pub chain_gen: ChainGenSettings,
    pub chain_gen_report: Option<ChainGenReport>,
    pub body_collider_fit: CapsuleFitParams,
}
