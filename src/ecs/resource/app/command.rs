use std::path::PathBuf;
use std::rc::Rc;

use glam::Vec3;

use thyllore_avatar_core::cloth_setup::ChainGenRequest;

use crate::ecs::resource::SkeletonSnapshot;
use crate::ecs::world::Entity;
use crate::hooks::batch_capture::BatchCapture;
use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::{BoneId, SkeletonId};
use thyllore_model_core::BoneRemap;

/// Commands recorded during event dispatch and applied by `App`, one queue per stage of the apply order.
pub struct CommandQueue<C> {
    commands: Vec<C>,
}

impl<C> Default for CommandQueue<C> {
    fn default() -> Self {
        Self {
            commands: Vec::new(),
        }
    }
}

impl<C> CommandQueue<C> {
    pub fn push(&mut self, command: C) {
        self.commands.push(command);
    }

    pub fn take(&mut self) -> Vec<C> {
        std::mem::take(&mut self.commands)
    }

    pub fn retain(&mut self, keeps: impl FnMut(&C) -> bool) {
        self.commands.retain(keeps);
    }
}

pub type EntityRemovalQueue = CommandQueue<EntityRemovalCommand>;
pub type SceneLoadQueue = CommandQueue<SceneLoadCommand>;
pub type AssetEditQueue = CommandQueue<AssetEditCommand>;
pub type OutputQueue = CommandQueue<OutputCommand>;

crate::startup_resource!(EntityRemovalQueue, Editor);
crate::startup_resource!(SceneLoadQueue, Editor);
crate::startup_resource!(AssetEditQueue, Editor);
crate::startup_resource!(OutputQueue, Editor);

/// Applied first: the entity ids were collected from the scene as it was before any load.
#[derive(Clone, Debug)]
pub enum EntityRemovalCommand {
    DeleteEntities { entities: Vec<u64> },
}

#[derive(Clone, Debug)]
pub enum SceneLoadCommand {
    LoadModel {
        entity: crate::ecs::world::Entity,
    },
    #[cfg(feature = "auto-rig")]
    LoadModelFromMemory {
        glb_data: Vec<u8>,
        source: crate::ecs::events::ModelLoadSource,
        /// The model the bytes were made from; it leaves the scene with the generated models.
        replaced_model: Option<crate::ecs::world::Entity>,
    },
    SpawnDebugPrimitive {
        kind: crate::ecs::events::DebugPrimitiveKind,
    },
}

/// Applied after the loads: these edit assets of the model that is loaded.
#[derive(Clone, Debug)]
pub enum AssetEditCommand {
    LoadClipFromFile {
        path: PathBuf,
    },
    AssignMaterialTexture {
        material: String,
        path: PathBuf,
    },
    AddBone {
        skeleton_id: SkeletonId,
        parent: BoneId,
        name: String,
        local_offset: Vec3,
    },
    /// Every bone leaves with its subtree, as one edit.
    RemoveBones {
        skeleton_id: SkeletonId,
        bones: Vec<BoneId>,
    },
    /// `parent` is a bone of the same skeleton, or `None` for the skeleton root; one edit moves every bone.
    ReparentBones {
        skeleton_id: SkeletonId,
        bones: Vec<BoneId>,
        parent: Option<BoneId>,
    },
    SetBoneOffset {
        skeleton_id: SkeletonId,
        bone: BoneId,
        local_offset: Vec3,
    },
    /// Names bones of the displayed skeleton; they are resolved when the edit runs, after the edits queued
    /// before it.
    EditSkeletonByName(NamedSkeletonEdit),
    /// `bones_in_snapshot` tells where each bone of the current skeleton is in the snapshot's.
    RestoreSkeletonSnapshot {
        snapshot: Box<SkeletonSnapshot>,
        bones_in_snapshot: BoneRemap,
    },
    ApplyModelScale {
        edit: ModelScaleEdit,
        history: ScaleHistory,
    },
}

/// A skeleton edit as the batch command line names it.
#[derive(Clone, Debug)]
pub enum NamedSkeletonEdit {
    AddBone {
        parent: String,
        name: String,
        local_offset: Vec3,
    },
    RemoveBone {
        bone: String,
    },
    ReparentBone {
        bone: String,
        parent: Option<String>,
    },
    SetBoneOffset {
        bone: String,
        local_offset: Vec3,
    },
}

/// A uniform factor baked into the lengths of one model and of the clips that model brought or baked.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelScaleEdit {
    pub model: Entity,
    pub factor: f32,
    pub clips: Vec<SourceClipId>,
}

impl ModelScaleEdit {
    pub fn inverse(&self) -> Self {
        Self {
            model: self.model,
            factor: 1.0 / self.factor,
            clips: self.clips.clone(),
        }
    }
}

/// Whether a model scale is a new edit, its redo, or its undo that puts the model's entity scale back.
#[derive(Clone, Debug, PartialEq)]
pub enum ScaleHistory {
    Record,
    Replay,
    Revert { entity_scale: Vec3 },
}

/// Applied last: these only read the scene the earlier stages produced.
#[derive(Clone, Debug)]
pub enum OutputCommand {
    TakeScreenshot,
    #[cfg(debug_assertions)]
    DebugShadowInfo,
    #[cfg(debug_assertions)]
    DebugBillboardDepth,
    DumpDebugInfo,
    DumpAnimationDebug,
    CaptureNow(Rc<dyn BatchCapture>),
    SaveClipToFile {
        source_id: u64,
        path: PathBuf,
    },
    SaveSpringBoneBake {
        baked_id: u64,
        path: PathBuf,
    },
    ExportClipFbx {
        source_id: u64,
        path: PathBuf,
    },
    ExportClipGltf {
        source_id: u64,
        path: PathBuf,
    },
    ExportClipGltfAnimationOnly {
        source_id: u64,
        path: PathBuf,
    },
    ExportModelGltf {
        path: PathBuf,
    },
    ExportModelFbx {
        path: PathBuf,
    },
    GenerateChainBones {
        request: ChainGenRequest,
    },
    ApplyHiddenTriangles {
        meshes: Vec<(usize, Vec<u32>)>,
    },
}
