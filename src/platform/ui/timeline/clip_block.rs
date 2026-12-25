use super::layout::{CLIP_ADDITIVE_STRIPE_COLOR, CLIP_ADDITIVE_STRIPE_SPACING};
use crate::ecs::component::ClipInstanceSnapshot;
use crate::ecs::resource::{TimelineInteractionState, TimelineState};
use crate::ecs::systems::phases::event_dispatch::clip_instance::ClipInstanceEvent;
use crate::ecs::world::{Entity, World};
use crate::platform::ui::theme::truncate_label;
use thyllore_anim_core::editable::BlendMode;

pub(super) fn handle_clip_mute_button(
    ui: &imgui::Ui,
    world: &World,
    entity: Entity,
    inst: &ClipInstanceSnapshot,
    inst_idx: usize,
    entry_idx: usize,
) {
    let label = if inst.muted { "M##muted" } else { "M##unmuted" };
    let button_id = format!("{}_{}_{}", label, entry_idx, inst_idx);

    ui.same_line();
    if inst.muted {
        let _color_token = ui.push_style_color(imgui::StyleColor::Button, [0.5, 0.2, 0.2, 1.0]);
        if ui.small_button(&button_id) {
            world.send_command(ClipInstanceEvent::ToggleMute {
                entity,
                instance_id: inst.instance_id,
            });
        }
    } else if ui.small_button(&button_id) {
        world.send_command(ClipInstanceEvent::ToggleMute {
            entity,
            instance_id: inst.instance_id,
        });
    }
}

pub(super) fn draw_clip_block(
    draw_list: &imgui::DrawListMut,
    block_min: [f32; 2],
    block_max: [f32; 2],
    fill_color: [f32; 4],
    border_color: [f32; 4],
    inst: &ClipInstanceSnapshot,
) {
    draw_list
        .add_rect(block_min, block_max, fill_color)
        .filled(true)
        .build();

    match inst.blend_mode {
        BlendMode::Override => {}
        BlendMode::Additive => draw_additive_stripes(draw_list, block_min, block_max),
    }

    draw_list
        .add_rect(block_min, block_max, border_color)
        .build();

    let text_x = block_min[0] + 4.0;
    let text_y = block_min[1] + 2.0;
    let available_width = block_max[0] - block_min[0] - 8.0;

    if available_width > 10.0 {
        let label = match inst.blend_mode {
            BlendMode::Override => format!("{} [{:.2}]", inst.clip_name, inst.weight),
            BlendMode::Additive => format!("+ {} [Additive {:.2}]", inst.clip_name, inst.weight),
        };
        let display = truncate_label_by_width(&label, available_width);
        draw_list.add_text([text_x, text_y], [1.0, 1.0, 1.0, 1.0], &display);
    }
}

/// Diagonal stripes mark a block that adds to the tracks below instead of replacing them.
fn draw_additive_stripes(draw_list: &imgui::DrawListMut, block_min: [f32; 2], block_max: [f32; 2]) {
    let visible_min = draw_list.clip_rect_min();
    let visible_max = draw_list.clip_rect_max();
    let is_row_visible = block_min[1] < visible_max[1] && visible_min[1] < block_max[1];
    if !is_row_visible {
        return;
    }

    let block_height = block_max[1] - block_min[1];
    let visible_stripes = find_visible_stripes(
        block_min[0],
        block_height,
        visible_min[0].max(block_min[0]),
        visible_max[0].min(block_max[0]),
    );

    let _block_clip = draw_list.push_clip_rect(block_min, block_max, true);
    for stripe in visible_stripes {
        let bottom_x = block_min[0] - block_height + (stripe as f32) * CLIP_ADDITIVE_STRIPE_SPACING;
        draw_list
            .add_line(
                [bottom_x, block_max[1]],
                [bottom_x + block_height, block_min[1]],
                CLIP_ADDITIVE_STRIPE_COLOR,
            )
            .build();
    }
}

/// The stripes that cross the visible stretch of a block; stripe 0 ends at the block's left edge.
fn find_visible_stripes(
    block_left: f32,
    block_height: f32,
    visible_left: f32,
    visible_right: f32,
) -> std::ops::Range<usize> {
    if visible_right <= visible_left {
        return 0..0;
    }

    let first_stripe = ((visible_left - block_left) / CLIP_ADDITIVE_STRIPE_SPACING).floor();
    let last_stripe =
        ((visible_right - block_left + block_height) / CLIP_ADDITIVE_STRIPE_SPACING).floor();

    first_stripe.max(0.0) as usize..last_stripe.max(0.0) as usize + 1
}

pub(super) fn compute_block_color(
    base_color: [f32; 4],
    inst: &ClipInstanceSnapshot,
    interaction: &TimelineInteractionState,
    entity: Entity,
) -> [f32; 4] {
    let alpha = if inst.muted { 0.4 } else { base_color[3] };

    let is_dragging = interaction
        .dragging_clip
        .as_ref()
        .map(|d| d.entity == entity && d.instance_id == inst.instance_id)
        .unwrap_or(false);

    let brightness = if is_dragging { 1.3 } else { 1.0 };

    [
        (base_color[0] * brightness).min(1.0),
        (base_color[1] * brightness).min(1.0),
        (base_color[2] * brightness).min(1.0),
        alpha,
    ]
}

pub(super) fn compute_border_color(
    inst: &ClipInstanceSnapshot,
    state: &TimelineState,
    entity: Entity,
) -> [f32; 4] {
    let is_selected = state
        .selected_clip_instance
        .map(|(e, id)| e == entity && id == inst.instance_id)
        .unwrap_or(false);

    if is_selected {
        [1.0, 1.0, 0.4, 1.0]
    } else {
        [0.6, 0.6, 0.6, 0.5]
    }
}

pub(super) fn truncate_label_by_width(name: &str, available_width: f32) -> String {
    let approx_char_width = 7.0;
    let max_chars = (available_width / approx_char_width) as usize;
    truncate_label(name, max_chars.saturating_sub(1)).into_owned()
}

pub(super) fn is_point_in_rect(point: [f32; 2], rect_min: [f32; 2], rect_max: [f32; 2]) -> bool {
    point[0] >= rect_min[0]
        && point[0] <= rect_max[0]
        && point[1] >= rect_min[1]
        && point[1] <= rect_max[1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_inside_the_view_gets_every_stripe() {
        let stripes = find_visible_stripes(100.0, 16.0, 100.0, 180.0);

        assert_eq!(stripes, 0..13);
    }

    #[test]
    fn a_long_block_gets_only_the_stripes_of_the_visible_stretch() {
        let block_left = -400_000.0;
        let stripes = find_visible_stripes(block_left, 16.0, 0.0, 800.0);

        assert_eq!(stripes.len(), 103);
        let first_bottom_x =
            block_left - 16.0 + stripes.start as f32 * CLIP_ADDITIVE_STRIPE_SPACING;
        assert!(first_bottom_x + 16.0 >= 0.0 && first_bottom_x <= 0.0);
    }

    #[test]
    fn a_block_outside_the_view_gets_no_stripe() {
        assert!(find_visible_stripes(2000.0, 16.0, 2000.0, 800.0).is_empty());
    }

    #[test]
    fn a_multibyte_label_is_cut_between_characters() {
        let input = "歩き [1.00]";
        let result = truncate_label_by_width(input, 60.0);

        assert!(result.starts_with("歩き"));
        assert!(result.chars().count() < input.chars().count());
    }
}
