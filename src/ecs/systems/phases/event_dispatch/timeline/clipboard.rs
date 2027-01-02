use crate::ecs::resource::{ClipLibrary, KeyframeCopyBuffer, TimelineState};
use crate::ecs::systems::process_keyframe_clipboard_events;
use crate::ecs::world::World;

use super::TimelineEvent;

pub(super) fn dispatch_keyframe_clipboard_events(events: &[TimelineEvent], world: &mut World) {
    let timeline_state = world.resource::<TimelineState>();
    let mut clip_library = world.resource_mut::<ClipLibrary>();
    let mut copy_buffer = world.resource_mut::<KeyframeCopyBuffer>();
    process_keyframe_clipboard_events(events, &timeline_state, &mut clip_library, &mut copy_buffer);
}
