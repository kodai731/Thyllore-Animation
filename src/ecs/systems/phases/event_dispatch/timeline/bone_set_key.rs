use crate::asset::AssetStorage;
use crate::ecs::resource::BoneGizmoData;
use crate::ecs::resource::{ClipLibrary, HumanoidRigState, TimelineState};
use crate::ecs::systems::{
    discard_pending_bone_edits, find_skeleton_owner, pending_bone_edits, process_bone_set_key,
};
use crate::ecs::world::World;

use super::history::ClipSnapshot;
use super::TimelineEvent;

pub(super) fn dispatch_bone_set_key_events(
    events: &[TimelineEvent],
    world: &mut World,
    assets: &AssetStorage,
) {
    if !events
        .iter()
        .any(|e| matches!(e, TimelineEvent::BoneSetKey))
    {
        return;
    }

    let skeleton_id = world
        .get_resource::<BoneGizmoData>()
        .and_then(|bg| bg.cached_skeleton_id);
    let Some(skel_id) = skeleton_id else { return };
    let Some(owner) = find_skeleton_owner(world, skel_id) else {
        return;
    };

    let pending_edits = pending_bone_edits(world, owner, skel_id);
    if pending_edits.is_empty() {
        return;
    }

    let Some(skeleton) = assets.get_skeleton_by_skeleton_id(skel_id) else {
        return;
    };
    let skeleton = skeleton.clone();

    let snapshot;
    let modified = {
        let timeline_state = world.resource::<TimelineState>();
        let mut clip_library = world.resource_mut::<ClipLibrary>();
        let rig_state = world.resource::<HumanoidRigState>();
        snapshot = ClipSnapshot::capture(&timeline_state, &clip_library);
        process_bone_set_key(
            &pending_edits,
            &mut clip_library,
            &timeline_state,
            &skeleton,
            rig_state.rig.as_ref(),
        )
    };
    if !modified {
        return;
    }

    if let Some(snapshot) = snapshot {
        snapshot.record(world, "bone set key");
    }
    discard_pending_bone_edits(world, assets, owner, skel_id);
}
