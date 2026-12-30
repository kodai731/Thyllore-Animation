use crate::ecs::resource::AnimationType;

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct AnimationMeta {
    pub animation_type: AnimationType,
    pub node_animation_scale: f32,
}
