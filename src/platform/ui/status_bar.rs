use crate::asset::AssetStorage;
use crate::ecs::resource::{
    Camera, ClipLibrary, CpuFrameTimings, FrameClock, GpuPassTimings, TimelineState,
    ValidationReport, ViewportInput,
};
use crate::ecs::systems::phases::event_dispatch::overlay::OverlayEvent;
use crate::ecs::systems::{camera_fly_speed, sum_compute_ms, sum_wait_ms};
use crate::ecs::world::World;
use crate::hooks::ui_window::init_window_state;
use crate::platform::ui::message_window::{COLOR_ERROR, COLOR_WARNING};
use thyllore_vulkan_core::resource::GraphicsResources;

const FPS_BUFFER_SIZE: usize = 60;
const MEMORY_UPDATE_INTERVAL: u32 = 60;
const OVERLAY_PADDING: f32 = 6.0;
const BG_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.6];
const TEXT_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 0.9];
const WIDEST_DIGIT: char = '0';

/// Width the text occupies when every digit takes the widest glyph, so a changing number
/// moves nothing until its digit count changes.
fn stable_text_width(ui: &imgui::Ui, text: &str) -> f32 {
    let widest: String = text
        .chars()
        .map(|c| if c.is_ascii_digit() { WIDEST_DIGIT } else { c })
        .collect();
    ui.calc_text_size(&widest)[0]
}

/// Left edge of each item when they are laid out in a row with stable widths.
fn stable_item_offsets<'a>(ui: &imgui::Ui, items: impl Iterator<Item = &'a str>) -> Vec<f32> {
    let item_spacing = ui.clone_style().item_spacing()[0] * 2.0;
    let mut next_x = OVERLAY_PADDING;
    items
        .map(|text| {
            let x = next_x;
            next_x = x + stable_text_width(ui, text) + item_spacing;
            x
        })
        .collect()
}

#[derive(Debug)]
pub struct FrameTimeValues {
    pub cpu_ms: f32,
    pub wait_ms: f32,
    pub gpu_ms: Option<f32>,
}

#[derive(thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct StatusBarState {
    fps_buffer: [f32; FPS_BUFFER_SIZE],
    cpu_buffer: [f32; FPS_BUFFER_SIZE],
    wait_buffer: [f32; FPS_BUFFER_SIZE],
    write_index: usize,
    sample_count: usize,
    memory_mb: f32,
    memory_update_counter: u32,
    last_gpu_ms: f32,
}

impl Default for StatusBarState {
    fn default() -> Self {
        Self {
            fps_buffer: [0.0; FPS_BUFFER_SIZE],
            cpu_buffer: [0.0; FPS_BUFFER_SIZE],
            wait_buffer: [0.0; FPS_BUFFER_SIZE],
            write_index: 0,
            sample_count: 0,
            memory_mb: 0.0,
            memory_update_counter: 0,
            last_gpu_ms: 0.0,
        }
    }
}

impl StatusBarState {
    pub fn update_frame(&mut self, delta_time: f32, cpu_ms: f32, wait_ms: f32) {
        let i = self.write_index;
        self.fps_buffer[i] = delta_time;
        self.cpu_buffer[i] = cpu_ms;
        self.wait_buffer[i] = wait_ms;
        self.write_index = (i + 1) % FPS_BUFFER_SIZE;
        if self.sample_count < FPS_BUFFER_SIZE {
            self.sample_count += 1;
        }
    }

    pub fn average_fps(&self) -> f32 {
        if self.sample_count == 0 {
            return 0.0;
        }
        let sum: f32 = self.fps_buffer[..self.sample_count].iter().sum();
        let avg_dt = sum / self.sample_count as f32;
        if avg_dt > 0.0 {
            1.0 / avg_dt
        } else {
            0.0
        }
    }

    pub fn average_cpu_ms(&self) -> f32 {
        average_of(&self.cpu_buffer[..self.sample_count])
    }

    pub fn average_wait_ms(&self) -> f32 {
        average_of(&self.wait_buffer[..self.sample_count])
    }

    pub fn update_memory(&mut self) {
        self.memory_update_counter += 1;
        if self.memory_update_counter >= MEMORY_UPDATE_INTERVAL {
            self.memory_update_counter = 0;
            self.memory_mb = read_rss_mb();
        }
    }
}

struct StatusBarInputs<'a> {
    delta_time: f32,
    times: FrameTimeValues,
    viewport: &'a ViewportInput,
    model_path: Option<&'a str>,
    timeline_state: &'a TimelineState,
    clip_duration: f32,
    errors: usize,
    warnings: usize,
}

fn draw_status_bar(
    ui: &imgui::Ui,
    state: &mut StatusBarState,
    inputs: &StatusBarInputs,
) -> Option<OverlayEvent> {
    state.update_frame(inputs.delta_time, inputs.times.cpu_ms, inputs.times.wait_ms);
    state.update_memory();

    let gpu_ms = match inputs.times.gpu_ms {
        Some(ms) => {
            state.last_gpu_ms = ms;
            ms
        }
        None => state.last_gpu_ms,
    };

    let fps = state.average_fps();
    let frame_rate = inputs.timeline_state.snap_settings.frame_rate;
    let current_frame = (inputs.timeline_state.current_time * frame_rate).round() as i32;
    let total_frames = (inputs.clip_duration * frame_rate).round() as i32;
    let current_time = inputs.timeline_state.current_time;
    let playback_icon = if inputs.timeline_state.playing {
        ">"
    } else {
        "||"
    };

    let model_text = format_model_status(inputs.model_path);
    let validation_text = format_validation_status(inputs.errors, inputs.warnings);
    let validation_color = validation_status_color(inputs.errors, inputs.warnings);

    let fps_text = format!("FPS:{:.0}", fps);
    let cpu_text = format!("CPU {:.1}ms", state.average_cpu_ms());
    let wait_text = format!("Wait {:.1}ms", state.average_wait_ms());
    let gpu_text = format!("GPU {:.1}ms", gpu_ms);
    let frame_text = format!("F:{}/{}", current_frame, total_frames);
    let time_text = format!("{:.3}s", current_time);
    let memory_text = format!("{:.0}MB", state.memory_mb);
    let items = [
        (model_text.as_str(), TEXT_COLOR),
        (fps_text.as_str(), TEXT_COLOR),
        (cpu_text.as_str(), TEXT_COLOR),
        (wait_text.as_str(), TEXT_COLOR),
        (gpu_text.as_str(), TEXT_COLOR),
        (frame_text.as_str(), TEXT_COLOR),
        (time_text.as_str(), TEXT_COLOR),
        (playback_icon, TEXT_COLOR),
        (memory_text.as_str(), TEXT_COLOR),
        (validation_text.as_str(), validation_color),
    ];
    let item_x = stable_item_offsets(ui, items.iter().map(|(text, _)| *text));
    let last_item_end = item_x[items.len() - 1] + stable_text_width(ui, validation_text.as_str());

    let vp_right = inputs.viewport.position[0] + inputs.viewport.size[0];
    let vp_bottom = inputs.viewport.position[1] + inputs.viewport.size[1];
    let window_width = last_item_end + OVERLAY_PADDING;
    let window_height = ui.text_line_height() + OVERLAY_PADDING * 2.0;
    let window_pos = [vp_right - window_width, vp_bottom - window_height];

    let clicked: bool = {
        let result: Option<bool> = ui
            .window("##status_bar")
            .position(window_pos, imgui::Condition::Always)
            .size([window_width, window_height], imgui::Condition::Always)
            .no_decoration()
            .no_nav()
            .bg_alpha(BG_COLOR[3])
            .focus_on_appearing(false)
            .save_settings(false)
            .build(|| {
                let text_y = ui.cursor_pos()[1];
                let mut validation_clicked = false;
                for (index, (&x, (text, color))) in item_x.iter().zip(&items).enumerate() {
                    ui.set_cursor_pos([x, text_y]);
                    ui.text_colored(*color, text);
                    if let (0, true, Some(model_path)) =
                        (index, ui.is_item_hovered(), inputs.model_path)
                    {
                        ui.tooltip_text(model_path);
                    }
                    if index == items.len() - 1 {
                        validation_clicked = ui.is_item_clicked();
                    }
                }
                validation_clicked
            });
        result.unwrap_or(false)
    };

    if clicked {
        Some(OverlayEvent::ShowValidationMessages)
    } else {
        None
    }
}

fn validation_status_color(errors: usize, warnings: usize) -> [f32; 4] {
    if errors > 0 {
        COLOR_ERROR
    } else if warnings > 0 {
        COLOR_WARNING
    } else {
        TEXT_COLOR
    }
}

fn format_model_status(model_path: Option<&str>) -> String {
    let Some(model_path) = model_path else {
        return String::from("None  No model loaded");
    };

    let file_name = std::path::Path::new(model_path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| model_path.to_string());
    format!("{}  Loaded: {}", file_name, model_path)
}

fn format_validation_status(errors: usize, warnings: usize) -> String {
    format!("VK E:{} W:{}", errors, warnings)
}

fn average_of(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.iter().sum::<f32>() / samples.len() as f32
}

fn read_rss_mb() -> f32 {
    parse_rss_from_statm(&std::fs::read_to_string("/proc/self/statm").unwrap_or_default())
}

fn parse_rss_from_statm(content: &str) -> f32 {
    // Format: "total_pages rss_pages shared_pages ..."
    content
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u64>().ok())
        .map(|pages| (pages * 4096) as f32 / 1_048_576.0)
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_state() {
        let state = StatusBarState::default();
        assert_eq!(state.sample_count, 0);
        assert_eq!(state.average_fps(), 0.0);
        assert_eq!(state.memory_mb, 0.0);
    }

    #[test]
    fn test_fps_buffer_average() {
        let mut state = StatusBarState::default();
        // 60 FPS = 1/60 delta_time
        for _ in 0..10 {
            state.update_frame(1.0 / 60.0, 0.0, 0.0);
        }
        let fps = state.average_fps();
        assert!((fps - 60.0).abs() < 0.1);
    }

    #[test]
    fn test_fps_buffer_wraps() {
        let mut state = StatusBarState::default();
        // Fill 100 samples (exceeds buffer of 60)
        for _ in 0..100 {
            state.update_frame(1.0 / 30.0, 0.0, 0.0);
        }
        assert_eq!(state.sample_count, FPS_BUFFER_SIZE);
        let fps = state.average_fps();
        assert!((fps - 30.0).abs() < 0.1);
    }

    #[test]
    fn test_cpu_and_wait_average() {
        let mut state = StatusBarState::default();
        state.update_frame(1.0 / 60.0, 2.0, 1.0);
        state.update_frame(1.0 / 60.0, 4.0, 3.0);
        assert!((state.average_cpu_ms() - 3.0).abs() < 1e-6);
        assert!((state.average_wait_ms() - 2.0).abs() < 1e-6);
    }

    #[test]
    fn test_parse_rss() {
        // 100000 pages * 4096 / 1048576 = 390.625 MB
        let content = "200000 100000 5000 0 0 50000 0";
        let mb = parse_rss_from_statm(content);
        assert!((mb - 390.625).abs() < 0.01);
    }

    #[test]
    fn test_parse_rss_empty() {
        assert_eq!(parse_rss_from_statm(""), 0.0);
    }

    #[test]
    fn test_parse_rss_invalid() {
        assert_eq!(parse_rss_from_statm("abc def"), 0.0);
    }

    #[test]
    fn validation_status_color_errors_red() {
        let color = validation_status_color(1, 0);
        assert_eq!(color, COLOR_ERROR);
        let color = validation_status_color(5, 3);
        assert_eq!(color, COLOR_ERROR);
    }

    #[test]
    fn validation_status_color_warnings_yellow() {
        let color = validation_status_color(0, 1);
        assert_eq!(color, COLOR_WARNING);
        let color = validation_status_color(0, 10);
        assert_eq!(color, COLOR_WARNING);
    }

    #[test]
    fn validation_status_color_zero_white() {
        let color = validation_status_color(0, 0);
        assert_eq!(color, TEXT_COLOR);
    }

    #[test]
    fn model_status_names_the_file_and_its_path() {
        assert_eq!(
            format_model_status(Some("assets/models/robot.glb")),
            "robot.glb  Loaded: assets/models/robot.glb"
        );
        assert_eq!(format_model_status(None), "None  No model loaded");
    }

    #[test]
    fn format_validation_status_values() {
        assert_eq!(format_validation_status(0, 0), "VK E:0 W:0");
        assert_eq!(format_validation_status(3, 5), "VK E:3 W:5");
        assert_eq!(format_validation_status(1, 0), "VK E:1 W:0");
    }
}

/// Wall-clock values (FPS, memory) are skipped under a fixed step so a reproducible frame stays identical.
fn draw_fly_speed_indicator(ui: &imgui::Ui, viewport: &ViewportInput, camera: &Camera) {
    if camera.fly_speed_indicator_seconds <= 0.0 {
        return;
    }
    let text = format!(
        "Fly speed x{:.2}  ({:.2} m/s)",
        camera.fly_speed_scale,
        camera_fly_speed(camera)
    );
    let window_width = stable_text_width(ui, &text) + OVERLAY_PADDING * 2.0;
    let window_height = ui.text_line_height() + OVERLAY_PADDING * 2.0;
    let window_pos = [
        viewport.position[0],
        viewport.position[1] + viewport.size[1] - window_height,
    ];

    ui.window("##fly_speed_indicator")
        .position(window_pos, imgui::Condition::Always)
        .size([window_width, window_height], imgui::Condition::Always)
        .no_decoration()
        .no_inputs()
        .bg_alpha(BG_COLOR[3])
        .focus_on_appearing(false)
        .save_settings(false)
        .build(|| ui.text_colored(TEXT_COLOR, &text));
}

fn build_status_bar(ui: &imgui::Ui, world: &World, _: &AssetStorage, _: &GraphicsResources) {
    if world.resource::<FrameClock>().is_fixed() {
        return;
    }
    draw_fly_speed_indicator(
        ui,
        &world.resource::<ViewportInput>(),
        &world.resource::<Camera>(),
    );

    let (frame_ms, frame_cpu_ms, frame_wait_ms) =
        world
            .get_resource::<CpuFrameTimings>()
            .map_or((0.0, 0.0, 0.0), |timings| {
                (
                    timings.dt_ms,
                    sum_compute_ms(&timings.compute),
                    sum_wait_ms(&timings.wait),
                )
            });
    let delta_time = (frame_ms / 1000.0).max(0.001);
    let times = FrameTimeValues {
        cpu_ms: frame_cpu_ms,
        wait_ms: frame_wait_ms,
        gpu_ms: world
            .get_resource::<GpuPassTimings>()
            .and_then(|timings| timings.frame_total_ms),
    };
    let viewport = world.resource::<ViewportInput>();
    let model_path = crate::ecs::systems::find_model_path(world);
    let timeline_state = world.resource::<TimelineState>();
    let clip_duration = {
        let clip_library = world.resource::<ClipLibrary>();
        crate::ecs::systems::timeline_effective_duration(&timeline_state, &clip_library)
    };

    let mut state = world.resource_mut::<StatusBarState>();
    let (errors, warnings) = world
        .get_resource::<ValidationReport>()
        .map(|report| (report.stats.errors, report.stats.warnings))
        .unwrap_or((0, 0));
    if let Some(event) = draw_status_bar(
        ui,
        &mut state,
        &StatusBarInputs {
            delta_time,
            times,
            viewport: &viewport,
            model_path: model_path.as_deref(),
            timeline_state: &timeline_state,
            clip_duration,
            errors,
            warnings,
        },
    ) {
        world.send_command(event);
    }
}

crate::ui_window!(
    "status_bar",
    Bottom,
    1,
    init = init_window_state::<StatusBarState>,
    build = build_status_bar
);
