use std::ffi::CStr;

use crate::ecs::resource::{InjectedInput, UiFocusState};
use crate::ecs::world::World;

/// Releases last frame's injected chords and presses the queued ones before imgui starts the frame.
pub(super) fn feed_injected_keys(io: &mut imgui::Io, world: &World) {
    let mut injected = world.resource_mut::<InjectedInput>();

    for press in injected.held_presses.drain(..) {
        for key in press.keys_in_press_order().into_iter().rev() {
            io.add_key_event(key, false);
        }
    }

    let presses = std::mem::take(&mut injected.pending_presses);
    for press in &presses {
        for key in press.keys_in_press_order() {
            io.add_key_event(key, true);
        }
    }
    injected.held_presses = presses;

    feed_injected_mouse(io, &mut injected);
}

/// A click presses its button at its position and releases it on the next frame, so imgui sees a full press.
fn feed_injected_mouse(io: &mut imgui::Io, injected: &mut InjectedInput) {
    if let Some(button) = injected.held_click_button.take() {
        io.add_mouse_button_event(button, false);
    }
    if let Some(position) = injected.pending_mouse_move.take() {
        io.add_mouse_pos_event(position);
    }
    if let Some(click) = injected.pending_click.take() {
        io.add_mouse_pos_event(click.position);
        io.add_mouse_button_event(click.button, true);
        injected.held_click_button = Some(click.button);
    }

    feed_injected_drag(io, injected);
}

/// A held drag moves to its next position each frame and releases the button once none is left.
fn feed_injected_drag(io: &mut imgui::Io, injected: &mut InjectedInput) {
    if let Some(mut positions) = injected.held_drag_positions.take() {
        match positions.pop_front() {
            Some(position) => {
                io.add_mouse_pos_event(position);
                injected.held_drag_positions = Some(positions);
            }
            None => io.add_mouse_button_event(imgui::MouseButton::Left, false),
        }
    }

    if let Some(drag) = injected.pending_drag.take() {
        io.add_mouse_pos_event(drag.press_position);
        io.add_mouse_button_event(imgui::MouseButton::Left, true);
        injected.held_drag_positions = Some(drag.later_positions);
    }
}

pub(super) fn apply_injected_window_focus(ui: &imgui::Ui, world: &World) {
    let title = world
        .resource_mut::<InjectedInput>()
        .pending_window_focus
        .take();
    if let Some(title) = title {
        ui.set_window_focus(Some(&title));
    }
}

/// Records imgui's navigation window so a headless run can read back where its focus request landed.
pub(super) fn record_focused_window(_: &imgui::Ui, world: &World) {
    let focused_window = unsafe {
        let nav_window = (*imgui::sys::igGetCurrentContext()).NavWindow;
        (!nav_window.is_null()).then(|| {
            CStr::from_ptr((*nav_window).Name)
                .to_string_lossy()
                .into_owned()
        })
    };
    world.resource_mut::<UiFocusState>().focused_window = focused_window;
}
