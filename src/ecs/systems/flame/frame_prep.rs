use crate::ecs::component::{
    FlameBaked, FlameEffect, FlameTemporalAccum, FlameTrail, FlameTrailRun,
};
use crate::ecs::resource::{FlameDumpSink, FlameHistorySnapshotState};
use crate::ecs::FrameContext;

use super::{
    accumulate_flame_history, field_manifest_sync, flame_bone_attach_sync, flame_dump_system,
    flame_time_advance, flame_trail_advance, publish_heat_distortion,
};

crate::frame_prep_hook!("flame", Advance, flame_advance);
crate::frame_prep_hook!("flame", Accumulate, flame_accumulate);

fn flame_advance(ctx: &mut FrameContext) {
    flame_bone_attach_sync(ctx);
    flame_time_advance(ctx);
    field_manifest_sync(ctx);
    flame_trail_advance(ctx);
    publish_heat_distortion(&mut ctx.world);
}

fn flame_accumulate(ctx: &mut FrameContext) {
    dump_flame_frame(ctx);
    accumulate_flame_history(&mut ctx.world);
}

fn dump_flame_frame(ctx: &mut FrameContext) {
    let (Some(mut sink), Some(temporal)) = (
        ctx.world.get_resource_mut::<FlameDumpSink>(),
        ctx.world.get_resource::<FlameHistorySnapshotState>(),
    ) else {
        return;
    };

    let flame_entities = ctx.world.entities_with::<FlameEffect>();
    let effects: Vec<(FlameEffect, FlameBaked, FlameTemporalAccum)> = flame_entities
        .iter()
        .filter_map(|e| {
            let effect = ctx.world.get_component::<FlameEffect>(*e).cloned()?;
            let baked = ctx
                .world
                .get_component::<FlameBaked>(*e)
                .cloned()
                .unwrap_or_default();
            let temporal_accum = ctx
                .world
                .get_component::<FlameTemporalAccum>(*e)
                .cloned()
                .unwrap_or_default();
            Some((effect, baked, temporal_accum))
        })
        .collect();
    let trails: Vec<(FlameTrail, FlameTrailRun)> = flame_entities
        .iter()
        .map(|entity| {
            (
                ctx.world
                    .get_component::<FlameTrail>(*entity)
                    .map(|trail| *trail)
                    .unwrap_or_default(),
                ctx.world
                    .get_component::<FlameTrailRun>(*entity)
                    .cloned()
                    .unwrap_or_default(),
            )
        })
        .collect();

    flame_dump_system(&mut sink, &*temporal, &effects, &trails);
}
