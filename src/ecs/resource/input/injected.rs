use std::collections::VecDeque;

use imgui::{Key, MouseButton};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyChordModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// One key chord a headless run presses as if it came from the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InjectedKeyPress {
    pub key: Key,
    pub modifiers: KeyChordModifiers,
}

impl InjectedKeyPress {
    /// Modifiers first, then the key, in the order the imgui input queue expects them to go down.
    pub fn keys_in_press_order(&self) -> Vec<Key> {
        let mut keys = Vec::with_capacity(4);
        if self.modifiers.ctrl {
            keys.push(Key::ModCtrl);
        }
        if self.modifiers.shift {
            keys.push(Key::ModShift);
        }
        if self.modifiers.alt {
            keys.push(Key::ModAlt);
        }
        keys.push(self.key);
        keys
    }
}

/// One mouse click a headless run makes at a window-space pixel position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InjectedClick {
    pub position: [f32; 2],
    pub button: MouseButton,
}

/// One left-button drag a headless run makes along window-space pixel positions, one position per frame.
#[derive(Clone, Debug, PartialEq)]
pub struct InjectedDrag {
    pub press_position: [f32; 2],
    pub later_positions: VecDeque<[f32; 2]>,
}

/// Keyboard, mouse and focus input queued by batch actions; the platform layer feeds it to imgui.
#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct InjectedInput {
    pub pending_presses: Vec<InjectedKeyPress>,
    pub held_presses: Vec<InjectedKeyPress>,
    pub pending_window_focus: Option<String>,
    pub pending_mouse_move: Option<[f32; 2]>,
    pub pending_click: Option<InjectedClick>,
    pub held_click_button: Option<MouseButton>,
    pub pending_drag: Option<InjectedDrag>,
    pub held_drag_positions: Option<VecDeque<[f32; 2]>>,
}

crate::startup_resource!(InjectedInput, Editor);
