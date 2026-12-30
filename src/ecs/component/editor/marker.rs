#[derive(Clone, Copy, Debug, Default)]
pub struct GridMarker;

#[derive(Clone, Copy, Debug, Default)]
pub struct GridGizmoMarker;

#[derive(Clone, Copy, Debug, Default)]
pub struct LightGizmoMarker;

#[derive(Clone, Copy, Debug, Default)]
pub struct LightBillboardMarker;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct Animated;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct Skinned;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct Model;

#[derive(Clone, Copy, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct Constrained;

#[derive(Clone, Copy, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct WithSpringBone;

/// The entity mirrors an element of an asset, so generic entity code never deletes or reparents it by itself:
/// it leaves with the entity that owns it or through the edit of that asset.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct StructureLocked;

#[derive(Clone, Copy, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct DebugPrimitiveTag {
    pub kind: crate::ecs::events::DebugPrimitiveKind,
}

#[cfg(feature = "ml")]
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct WithInferenceActor;
