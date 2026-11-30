#[derive(Clone, Copy, Debug, Default)]
pub struct GridMarker;

#[derive(Clone, Copy, Debug, Default)]
pub struct GridGizmoMarker;

#[derive(Clone, Copy, Debug, Default)]
pub struct LightGizmoMarker;

#[derive(Clone, Copy, Debug, Default)]
pub struct LightBillboardMarker;

#[derive(Clone, Copy, Debug, Default)]
pub struct Animated;

#[derive(Clone, Copy, Debug, Default)]
pub struct Skinned;

#[derive(Clone, Copy, Debug, Default)]
pub struct Model;

#[derive(Clone, Copy, Debug, Default)]
pub struct Constrained;

#[derive(Clone, Copy, Debug, Default)]
pub struct WithSpringBone;

/// The entity mirrors an element of an asset, so generic entity code never deletes or reparents it by itself:
/// it leaves with the entity that owns it or through the edit of that asset.
#[derive(Clone, Copy, Debug, Default)]
pub struct StructureLocked;

#[derive(Clone, Copy, Debug)]
pub struct DebugPrimitiveTag {
    pub kind: crate::ecs::events::DebugPrimitiveKind,
}

#[cfg(feature = "ml")]
#[derive(Clone, Copy, Debug, Default)]
pub struct WithInferenceActor;
