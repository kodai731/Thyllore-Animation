use std::collections::VecDeque;

use anyhow::{anyhow, Result};
use imgui::{Key, MouseButton};

use crate::ecs::resource::{
    InjectedClick, InjectedDrag, InjectedInput, InjectedKeyPress, KeyChordModifiers,
};
use crate::ecs::world::World;

use super::batch_action::BatchAction;

const PRESS_KEY_PREFIX: &str = "press_key=";
const FOCUS_WINDOW_PREFIX: &str = "focus_window=";
const MOVE_MOUSE_PREFIX: &str = "move_mouse=";
const CLICK_PREFIX: &str = "click=";
const RIGHT_CLICK_PREFIX: &str = "right_click=";
const DRAG_PREFIX: &str = "drag=";

#[derive(Debug)]
pub struct PressKey(pub InjectedKeyPress);

#[derive(Debug)]
pub struct FocusWindow(pub String);

impl BatchAction for PressKey {
    fn name(&self) -> &'static str {
        "press_key"
    }
    fn apply(&self, world: &mut World) {
        world
            .resource_mut::<InjectedInput>()
            .pending_presses
            .push(self.0);
    }
}

impl BatchAction for FocusWindow {
    fn name(&self) -> &'static str {
        "focus_window"
    }
    fn apply(&self, world: &mut World) {
        world.resource_mut::<InjectedInput>().pending_window_focus = Some(self.0.clone());
    }
}

#[derive(Debug)]
pub struct MoveMouse(pub [f32; 2]);

#[derive(Debug)]
pub struct Click(pub [f32; 2]);

#[derive(Debug)]
pub struct RightClick(pub [f32; 2]);

impl BatchAction for MoveMouse {
    fn name(&self) -> &'static str {
        "move_mouse"
    }
    fn apply(&self, world: &mut World) {
        world.resource_mut::<InjectedInput>().pending_mouse_move = Some(self.0);
    }
}

impl BatchAction for Click {
    fn name(&self) -> &'static str {
        "click"
    }
    fn apply(&self, world: &mut World) {
        queue_click(world, self.0, MouseButton::Left);
    }
}

impl BatchAction for RightClick {
    fn name(&self) -> &'static str {
        "right_click"
    }
    fn apply(&self, world: &mut World) {
        queue_click(world, self.0, MouseButton::Right);
    }
}

#[derive(Debug)]
pub struct Drag(pub InjectedDrag);

impl BatchAction for Drag {
    fn name(&self) -> &'static str {
        "drag"
    }
    fn apply(&self, world: &mut World) {
        world.resource_mut::<InjectedInput>().pending_drag = Some(self.0.clone());
    }
}

fn queue_click(world: &mut World, position: [f32; 2], button: MouseButton) {
    world.resource_mut::<InjectedInput>().pending_click = Some(InjectedClick { position, button });
}

/// `640,360`: a window-space pixel position.
pub fn parse_mouse_position(text: &str) -> Result<[f32; 2]> {
    let (x, y) = text
        .split_once(',')
        .ok_or_else(|| anyhow!("mouse position '{text}' must be <x>,<y>"))?;
    let parse = |axis: &str| {
        axis.trim()
            .parse::<f32>()
            .map_err(|_| anyhow!("invalid coordinate '{axis}' in mouse position '{text}'"))
    };
    Ok([parse(x)?, parse(y)?])
}

/// `Ctrl+Shift+Delete`: zero or more modifiers, then an `imgui::Key` variant name.
pub fn parse_key_chord(text: &str) -> Result<InjectedKeyPress> {
    let mut tokens: Vec<&str> = text.split('+').map(str::trim).collect();
    let key_name = tokens
        .pop()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| anyhow!("key chord '{text}' names no key"))?;
    let key = parse_key_name(key_name)?;

    let mut modifiers = KeyChordModifiers::default();
    for token in tokens {
        match token.to_ascii_lowercase().as_str() {
            "ctrl" => modifiers.ctrl = true,
            "shift" => modifiers.shift = true,
            "alt" => modifiers.alt = true,
            other => return Err(anyhow!("unknown modifier '{other}' in key chord '{text}'")),
        }
    }

    Ok(InjectedKeyPress { key, modifiers })
}

fn parse_key_name(name: &str) -> Result<Key> {
    serde_json::from_value(serde_json::Value::String(name.to_string()))
        .map_err(|_| anyhow!("unknown key '{name}', expected an imgui::Key variant name"))
}

fn press_key_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let chord = text.strip_prefix(PRESS_KEY_PREFIX)?;
    Some(parse_key_chord(chord).map(|press| Box::new(PressKey(press)) as Box<dyn BatchAction>))
}

fn focus_window_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let title = text.strip_prefix(FOCUS_WINDOW_PREFIX)?.trim();
    Some(if title.is_empty() {
        Err(anyhow!("{FOCUS_WINDOW_PREFIX} needs a window title"))
    } else {
        Ok(Box::new(FocusWindow(title.to_string())) as Box<dyn BatchAction>)
    })
}

fn move_mouse_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let position = text.strip_prefix(MOVE_MOUSE_PREFIX)?;
    Some(parse_mouse_position(position).map(|p| Box::new(MoveMouse(p)) as Box<dyn BatchAction>))
}

fn click_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let position = text.strip_prefix(CLICK_PREFIX)?;
    Some(parse_mouse_position(position).map(|p| Box::new(Click(p)) as Box<dyn BatchAction>))
}

/// `640,360>700,360>700,400`: press the left button at the first position, visit one further position per frame, release after the last.
fn drag_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix(DRAG_PREFIX)?;

    Some(parse_drag(spec).map(|drag| Box::new(Drag(drag)) as Box<dyn BatchAction>))
}

fn parse_drag(spec: &str) -> Result<InjectedDrag> {
    let mut positions = spec
        .split('>')
        .map(parse_mouse_position)
        .collect::<Result<VecDeque<_>>>()?;

    let press_position = positions.pop_front();
    match press_position {
        Some(press_position) if !positions.is_empty() => Ok(InjectedDrag {
            press_position,
            later_positions: positions,
        }),
        _ => Err(anyhow!(
            "drag '{spec}' must be <x>,<y>><x>,<y>[><x>,<y>...]"
        )),
    }
}

fn right_click_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let position = text.strip_prefix(RIGHT_CLICK_PREFIX)?;
    Some(parse_mouse_position(position).map(|p| Box::new(RightClick(p)) as Box<dyn BatchAction>))
}

crate::batch_action!("press_key", press_key_parse);
crate::batch_action!("focus_window", focus_window_parse);
crate::batch_action!("move_mouse", move_mouse_parse);
crate::batch_action!("click", click_parse);
crate::batch_action!("drag", drag_parse);
crate::batch_action!("right_click", right_click_parse);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chord_names_its_key_and_modifiers() {
        let press = parse_key_chord("Ctrl+Shift+Delete").expect("valid chord");
        assert_eq!(press.key, Key::Delete);
        assert!(press.modifiers.ctrl);
        assert!(press.modifiers.shift);
        assert!(!press.modifiers.alt);
        assert_eq!(
            press.keys_in_press_order(),
            vec![Key::ModCtrl, Key::ModShift, Key::Delete]
        );
    }

    #[test]
    fn a_drag_presses_at_its_first_position_and_visits_the_rest_in_order() {
        let drag = parse_drag("10,20>30,40>50,60").expect("valid drag");

        assert_eq!(drag.press_position, [10.0, 20.0]);
        assert_eq!(drag.later_positions, [[30.0, 40.0], [50.0, 60.0]]);
    }

    #[test]
    fn a_drag_without_a_second_position_is_rejected() {
        assert!(parse_drag("10,20").is_err());
    }

    #[test]
    fn a_bare_key_has_no_modifiers() {
        let press = parse_key_chord("V").expect("valid chord");
        assert_eq!(press.key, Key::V);
        assert_eq!(press.modifiers, KeyChordModifiers::default());
    }

    #[test]
    fn unknown_keys_and_modifiers_are_rejected() {
        assert!(parse_key_chord("Nope").is_err());
        assert!(parse_key_chord("Meta+V").is_err());
        assert!(parse_key_chord("Ctrl+").is_err());
    }

    #[test]
    fn actions_queue_into_the_injected_input_resource() {
        let mut world = World::new();
        world.insert_resource(InjectedInput::default());

        let press = press_key_parse("press_key=Alt+F")
            .expect("prefix")
            .expect("valid");
        press.apply(&mut world);
        let focus = focus_window_parse("focus_window=Hierarchy")
            .expect("prefix")
            .expect("valid");
        focus.apply(&mut world);

        let injected = world.resource::<InjectedInput>();
        assert_eq!(injected.pending_presses.len(), 1);
        assert_eq!(injected.pending_presses[0].key, Key::F);
        assert!(injected.pending_presses[0].modifiers.alt);
        assert_eq!(injected.pending_window_focus.as_deref(), Some("Hierarchy"));
    }

    #[test]
    fn mouse_actions_queue_their_positions() {
        let mut world = World::new();
        world.insert_resource(InjectedInput::default());

        move_mouse_parse("move_mouse=10,20")
            .expect("prefix")
            .expect("valid")
            .apply(&mut world);
        click_parse("click=30.5, 40")
            .expect("prefix")
            .expect("valid")
            .apply(&mut world);

        let injected = world.resource::<InjectedInput>();
        assert_eq!(injected.pending_mouse_move, Some([10.0, 20.0]));
        assert_eq!(
            injected.pending_click,
            Some(InjectedClick {
                position: [30.5, 40.0],
                button: MouseButton::Left,
            })
        );
        drop(injected);

        right_click_parse("right_click=5,6")
            .expect("prefix")
            .expect("valid")
            .apply(&mut world);

        let injected = world.resource::<InjectedInput>();
        assert_eq!(
            injected.pending_click,
            Some(InjectedClick {
                position: [5.0, 6.0],
                button: MouseButton::Right,
            })
        );
        assert!(click_parse("click=30").expect("prefix").is_err());
        assert!(click_parse("click=a,b").expect("prefix").is_err());
    }

    #[test]
    fn an_empty_window_title_is_rejected() {
        assert!(focus_window_parse("focus_window=")
            .expect("prefix")
            .is_err());
        assert!(press_key_parse("press_key=").expect("prefix").is_err());
    }
}
