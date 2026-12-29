use anyhow::Result;

use crate::ecs::context::EcsContext;
use crate::ecs::resource::UpdatePhaseTimings;
use crate::ecs::systems::phases::{
    run_animation_phase_ecs, run_first_phase, run_input_phase, run_onion_skin_phase,
    run_render_prep_phase, run_skinning_phase, run_timeline_phase, run_transform_propagate_phase,
    run_view_phase_ecs, SkinningInputs,
};
use crate::ecs::systems::{
    capture_saved_resources, close_edit_scope, open_edit_scope, report_simulation_writes,
    PosedNodeMesh, PosedSkinnedMesh,
};
use crate::ecs::FrameContext;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteKind {
    Authoring,
    Simulation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramePhase {
    EventDispatch,
    First,
    Input,
    View,
    Timeline,
    Animation,
    TransformPropagate,
    Skinning,
    OnionSkin,
    RenderPrep,
    Last,
}

impl FramePhase {
    pub fn name(self) -> &'static str {
        match self {
            Self::EventDispatch => "event_dispatch",
            Self::First => "first",
            Self::Input => "input",
            Self::View => "view",
            Self::Timeline => "timeline",
            Self::Animation => "animation",
            Self::TransformPropagate => "transform_propagate",
            Self::Skinning => "skinning",
            Self::OnionSkin => "onion_skin",
            Self::RenderPrep => "render_prep",
            Self::Last => "last",
        }
    }

    /// Whether what the phase writes is the user's edit, which the history records, or the engine's own.
    pub fn writes(self) -> WriteKind {
        match self {
            Self::EventDispatch | Self::Input => WriteKind::Authoring,
            Self::First
            | Self::View
            | Self::Timeline
            | Self::Animation
            | Self::TransformPropagate
            | Self::Skinning
            | Self::OnionSkin
            | Self::RenderPrep
            | Self::Last => WriteKind::Simulation,
        }
    }

    fn edit_label(self) -> &'static str {
        match self {
            Self::Input => "Viewport edit",
            Self::EventDispatch
            | Self::First
            | Self::View
            | Self::Timeline
            | Self::Animation
            | Self::TransformPropagate
            | Self::Skinning
            | Self::OnionSkin
            | Self::RenderPrep
            | Self::Last => self.name(),
        }
    }

    pub fn runs_in_update(self) -> bool {
        !matches!(self, Self::EventDispatch | Self::Last)
    }
}

pub const FRAME_SCHEDULE: [FramePhase; 11] = [
    FramePhase::EventDispatch,
    FramePhase::First,
    FramePhase::Input,
    FramePhase::View,
    FramePhase::Timeline,
    FramePhase::Animation,
    FramePhase::TransformPropagate,
    FramePhase::Skinning,
    FramePhase::OnionSkin,
    FramePhase::RenderPrep,
    FramePhase::Last,
];

pub fn update_phases() -> impl Iterator<Item = FramePhase> {
    FRAME_SCHEDULE
        .iter()
        .copied()
        .filter(|phase| phase.runs_in_update())
}

#[derive(Default)]
struct Carry {
    updated_meshes: Vec<usize>,
    recolored_meshes: Vec<usize>,
    posed_skinned_meshes: Vec<PosedSkinnedMesh>,
    posed_node_meshes: Vec<PosedNodeMesh>,
}

pub unsafe fn run_frame(ctx: &mut FrameContext) -> Result<()> {
    let mut stages: Vec<(String, f32)> = Vec::new();
    let mut carry = Carry::default();
    let mut saved_resources = capture_saved_resources(ctx.world);

    for phase in update_phases() {
        let t = std::time::Instant::now();
        let ran = match phase.writes() {
            WriteKind::Authoring => {
                open_edit_scope(ctx.world);
                let ran = run_update_phase(&phase, ctx, &mut carry);
                close_edit_scope(ctx.world, phase.edit_label());
                ran
            }
            WriteKind::Simulation => run_update_phase(&phase, ctx, &mut carry),
        };
        ran?;

        let saved_resources_after = capture_saved_resources(ctx.world);
        if phase.writes() == WriteKind::Simulation {
            report_simulation_writes(
                ctx.world,
                phase.name(),
                &saved_resources,
                &saved_resources_after,
            );
        }
        saved_resources = saved_resources_after;

        stages.push((phase.name().to_string(), t.elapsed().as_secs_f32() * 1000.0));
    }

    ctx.world.insert_resource(UpdatePhaseTimings { stages });
    Ok(())
}

unsafe fn run_update_phase(
    phase: &FramePhase,
    ctx: &mut FrameContext,
    carry: &mut Carry,
) -> Result<()> {
    match phase {
        FramePhase::First => {
            run_first_phase(ctx.world);
        }
        FramePhase::Input => {
            let mut ecs_ctx = EcsContext {
                time: ctx.time,
                delta_time: ctx.delta_time,
                image_index: ctx.image_index,
                swapchain_extent: ctx.swapchain_extent,
                world: ctx.world,
                assets: ctx.assets,
            };
            run_input_phase(&mut ecs_ctx)?;
        }
        FramePhase::View => {
            let mut ecs_ctx = EcsContext {
                time: ctx.time,
                delta_time: ctx.delta_time,
                image_index: ctx.image_index,
                swapchain_extent: ctx.swapchain_extent,
                world: ctx.world,
                assets: ctx.assets,
            };
            run_view_phase_ecs(&mut ecs_ctx);
        }
        FramePhase::Timeline => {
            run_timeline_phase(ctx);
        }
        FramePhase::Animation => {
            let animation_updates = run_animation_phase_ecs(ctx);
            carry.updated_meshes = animation_updates.updated_meshes;
            carry.recolored_meshes = animation_updates.recolored_meshes;
            carry.posed_skinned_meshes = animation_updates.posed_skinned_meshes;
            carry.posed_node_meshes = animation_updates.posed_node_meshes;
        }
        FramePhase::TransformPropagate => {
            run_transform_propagate_phase(ctx);
        }
        FramePhase::Skinning => {
            let inputs = SkinningInputs {
                posed_skinned_meshes: std::mem::take(&mut carry.posed_skinned_meshes),
                posed_node_meshes: std::mem::take(&mut carry.posed_node_meshes),
                updated_meshes: std::mem::take(&mut carry.updated_meshes),
                recolored_meshes: std::mem::take(&mut carry.recolored_meshes),
            };
            carry.updated_meshes = run_skinning_phase(ctx, inputs)?;
        }
        FramePhase::OnionSkin => {
            run_onion_skin_phase(ctx, &carry.updated_meshes)?;
        }
        FramePhase::RenderPrep => {
            run_render_prep_phase(ctx)?;
        }
        FramePhase::EventDispatch | FramePhase::Last => {
            unreachable!("App::drive_frame runs these around update");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_dispatch_opens_the_frame_and_last_closes_it() {
        assert_eq!(FRAME_SCHEDULE.first(), Some(&FramePhase::EventDispatch));
        assert_eq!(FRAME_SCHEDULE.last(), Some(&FramePhase::Last));
    }

    #[test]
    fn update_phases_are_the_schedule_between_event_dispatch_and_last() {
        let update: Vec<FramePhase> = update_phases().collect();
        assert_eq!(update, FRAME_SCHEDULE[1..FRAME_SCHEDULE.len() - 1]);
        assert!(update.iter().all(|phase| phase.runs_in_update()));
    }

    #[test]
    fn transform_propagate_runs_right_after_animation() {
        let animation_index = FRAME_SCHEDULE
            .iter()
            .position(|phase| *phase == FramePhase::Animation)
            .unwrap();
        assert_eq!(
            FRAME_SCHEDULE[animation_index + 1],
            FramePhase::TransformPropagate
        );
    }

    #[test]
    fn skinning_reads_the_transforms_propagated_in_the_same_frame() {
        let propagate_index = FRAME_SCHEDULE
            .iter()
            .position(|phase| *phase == FramePhase::TransformPropagate)
            .unwrap();
        assert_eq!(FRAME_SCHEDULE[propagate_index + 1], FramePhase::Skinning);
    }
}
