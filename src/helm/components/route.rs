//! Routes are what the router indexes: a tool combined with the enum arguments
//! that appear in an utterance. Expanding those enums into the route identity
//! leaves almost every route with no arguments left to extract, which is what
//! makes routing by similarity viable at all — a small model picks a
//! zero-argument target far more reliably than it fills one in.

use thyllore_avatar_core::motion::seed::MotionSide;
use thyllore_avatar_core::motion::seed::PoseTable;
use thyllore_scene_core::title_case_snake;

use super::open_request::OpenRequest;
use super::tool_call::{
    ComposeRequest, FocusTarget, MotionCategory, ObjectName, SeekPosition, ShotPreset, SpeedPreset,
    SpringTarget, ToolCall, VisibilityState,
};

const COMPOSE_MOTION_TOOL: &str = "compose_motion";
const GENERATE_SPRINGS_TOOL: &str = "generate_springs";
const REJECT_CLASS_ID: &str = "__escape__";
const OPEN_REQUEST_PREFIX: &str = "__ask__";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteKind {
    ReadOnly,
    Edit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    ObjectName,
}

/// A scale whose ends are separate routes. Two ends of one axis that both pass the
/// threshold are asked about, whatever the gap between their scores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoleAxis {
    SeekBound,
    SeekKeyDirection,
    PlaybackHalt,
    PlaybackDegree,
    EditHistory,
    Visibility,
    CameraDolly,
    CameraCrane,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelmMode {
    ReadOnly,
    AllowEdit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    ListObjects,
    DescribeSelection,
    GetPlaybackState,
    TakeScreenshot,
    PlayAnimation,
    PauseAnimation,
    StopAnimation,
    SetPlaybackSpeed(SpeedPreset),
    SeekTime(SeekPosition),
    ToggleLoop,
    SelectObject,
    SetObjectVisibility(VisibilityState),
    DeleteObject,
    FocusCamera(FocusTarget),
    Undo,
    Redo,
    SaveScene,
    GenerateMotion(MotionCategory),
    ComposeMotion(&'static str),
    CameraShot(ShotPreset),
    CameraDirection,
    GenerateSprings(SpringTarget),
    OpenRequest(OpenRequest),
    EscapeAnchor,
}

/// The routes the exported router index was evaluated on. `ComposeMotion` routes are not
/// here: their exemplars are the pose table's labels, embedded when the runtime loads.
pub const ALL_ROUTES: [Route; 37] = [
    Route::ListObjects,
    Route::DescribeSelection,
    Route::GetPlaybackState,
    Route::TakeScreenshot,
    Route::PlayAnimation,
    Route::PauseAnimation,
    Route::StopAnimation,
    Route::SetPlaybackSpeed(SpeedPreset::Slow),
    Route::SetPlaybackSpeed(SpeedPreset::Normal),
    Route::SetPlaybackSpeed(SpeedPreset::Fast),
    Route::SeekTime(SeekPosition::Start),
    Route::SeekTime(SeekPosition::End),
    Route::SeekTime(SeekPosition::NextKey),
    Route::SeekTime(SeekPosition::PrevKey),
    Route::ToggleLoop,
    Route::SelectObject,
    Route::SetObjectVisibility(VisibilityState::Show),
    Route::SetObjectVisibility(VisibilityState::Hide),
    Route::DeleteObject,
    Route::FocusCamera(FocusTarget::Selection),
    Route::FocusCamera(FocusTarget::Model),
    Route::FocusCamera(FocusTarget::Reset),
    Route::Undo,
    Route::Redo,
    Route::SaveScene,
    Route::GenerateMotion(MotionCategory::Walk),
    Route::GenerateMotion(MotionCategory::Run),
    Route::GenerateMotion(MotionCategory::Idle),
    Route::GenerateMotion(MotionCategory::Jump),
    Route::GenerateMotion(MotionCategory::Turn),
    Route::CameraShot(ShotPreset::LookAtSelection),
    Route::CameraShot(ShotPreset::OrbitAroundSelection),
    Route::CameraShot(ShotPreset::DollyIn),
    Route::CameraShot(ShotPreset::DollyOut),
    Route::CameraShot(ShotPreset::CraneUp),
    Route::CameraShot(ShotPreset::CraneDown),
    Route::CameraDirection,
];

/// One route per motion of the pose table, so the router scores each motion by its own labels.
pub fn compose_motion_routes() -> Vec<Route> {
    PoseTable::builtin()
        .motions()
        .iter()
        .map(|motion| Route::ComposeMotion(motion.name.as_str()))
        .collect()
}

/// One route per spring target; like the motions, their exemplars are labels embedded when the
/// runtime loads.
pub fn generate_springs_routes() -> Vec<Route> {
    SpringTarget::ALL
        .iter()
        .map(|target| Route::GenerateSprings(*target))
        .collect()
}

/// Values the router fills in before a route can become a `ToolCall`. Slots come
/// from name resolution, modifiers from `systems::modifier`.
#[derive(Clone, Debug, Default)]
pub struct RouteSlots {
    pub object_name: Option<String>,
    pub speed: Option<SpeedPreset>,
    pub side: Option<MotionSide>,
    pub count: Option<u32>,
}

impl RouteSlots {
    pub fn with_object_name(name: impl Into<String>) -> Self {
        Self {
            object_name: Some(name.into()),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindError {
    MissingObjectName(Route),
}

impl Route {
    pub fn id(self) -> String {
        match self {
            Route::SetPlaybackSpeed(speed) => format!("set_playback_speed:{}", speed.as_str()),
            Route::SeekTime(position) => format!("seek_time:{}", position.as_str()),
            Route::SetObjectVisibility(state) => {
                format!("set_object_visibility:{}", state.as_str())
            }
            Route::FocusCamera(target) => format!("focus_camera:{}", target.as_str()),
            Route::GenerateMotion(category) => format!("generate_motion:{}", category.as_str()),
            Route::ComposeMotion(motion) => format!("{COMPOSE_MOTION_TOOL}:{motion}"),
            Route::CameraShot(preset) => format!("camera_shot:{}", preset.as_str()),
            Route::CameraDirection => "camera_direction".to_string(),
            Route::GenerateSprings(target) => {
                format!("{GENERATE_SPRINGS_TOOL}:{}", target.as_str())
            }
            Route::OpenRequest(request) => format!("{OPEN_REQUEST_PREFIX}:{}", request.as_str()),
            Route::EscapeAnchor => REJECT_CLASS_ID.to_string(),
            other => other.tool_name().to_string(),
        }
    }

    /// The name shown to the user: the route id title-cased (`camera_shot:dolly_in` reads
    /// `Camera Shot: Dolly In`).
    pub fn operation_name(self) -> String {
        self.id()
            .split(':')
            .map(title_case_snake)
            .collect::<Vec<_>>()
            .join(": ")
    }

    pub fn from_id(route_id: &str) -> Option<Self> {
        if route_id == REJECT_CLASS_ID {
            return Some(Route::EscapeAnchor);
        }
        if let Some(request) = route_id
            .strip_prefix(OPEN_REQUEST_PREFIX)
            .and_then(|rest| rest.strip_prefix(':'))
        {
            return OpenRequest::ALL
                .into_iter()
                .find(|candidate| candidate.as_str() == request)
                .map(Route::OpenRequest);
        }
        if let Some(motion) = route_id
            .strip_prefix(COMPOSE_MOTION_TOOL)
            .and_then(|rest| rest.strip_prefix(':'))
        {
            return PoseTable::builtin()
                .motion(motion)
                .map(|found| Route::ComposeMotion(found.name.as_str()));
        }
        ALL_ROUTES
            .iter()
            .copied()
            .chain(generate_springs_routes())
            .find(|route| route.id() == route_id)
    }

    pub fn tool_name(self) -> &'static str {
        match self {
            Route::ListObjects => "list_objects",
            Route::DescribeSelection => "describe_selection",
            Route::GetPlaybackState => "get_playback_state",
            Route::TakeScreenshot => "take_screenshot",
            Route::PlayAnimation => "play_animation",
            Route::PauseAnimation => "pause_animation",
            Route::StopAnimation => "stop_animation",
            Route::SetPlaybackSpeed(_) => "set_playback_speed",
            Route::SeekTime(_) => "seek_time",
            Route::ToggleLoop => "toggle_loop",
            Route::SelectObject => "select_object",
            Route::SetObjectVisibility(_) => "set_object_visibility",
            Route::DeleteObject => "delete_object",
            Route::FocusCamera(_) => "focus_camera",
            Route::Undo => "undo",
            Route::Redo => "redo",
            Route::SaveScene => "save_scene",
            Route::GenerateMotion(_) => "generate_motion",
            Route::ComposeMotion(_) => COMPOSE_MOTION_TOOL,
            Route::CameraShot(_) => "camera_shot",
            Route::CameraDirection => "camera_direction",
            Route::GenerateSprings(_) => GENERATE_SPRINGS_TOOL,
            Route::OpenRequest(_) => OPEN_REQUEST_PREFIX,
            Route::EscapeAnchor => REJECT_CLASS_ID,
        }
    }

    /// Whether the route's exemplars are labels the engine declares and embeds with the raw
    /// encoder, instead of rows of the trained index.
    pub fn has_declared_labels(self) -> bool {
        matches!(self, Route::ComposeMotion(_) | Route::GenerateSprings(_))
    }

    pub fn kind(self) -> RouteKind {
        match self {
            Route::ListObjects
            | Route::DescribeSelection
            | Route::GetPlaybackState
            | Route::TakeScreenshot => RouteKind::ReadOnly,
            _ => RouteKind::Edit,
        }
    }

    pub fn is_available_in(self, mode: HelmMode) -> bool {
        match self {
            Route::EscapeAnchor | Route::OpenRequest(_) => true,
            _ => match mode {
                HelmMode::ReadOnly => self.kind() == RouteKind::ReadOnly,
                HelmMode::AllowEdit => true,
            },
        }
    }

    pub fn pole_axis(self) -> Option<PoleAxis> {
        match self {
            Route::SeekTime(SeekPosition::Start | SeekPosition::End) => Some(PoleAxis::SeekBound),
            Route::SeekTime(SeekPosition::NextKey | SeekPosition::PrevKey) => {
                Some(PoleAxis::SeekKeyDirection)
            }
            Route::PauseAnimation | Route::StopAnimation => Some(PoleAxis::PlaybackHalt),
            Route::SetPlaybackSpeed(
                SpeedPreset::Slow | SpeedPreset::Normal | SpeedPreset::Fast,
            ) => Some(PoleAxis::PlaybackDegree),
            Route::Undo | Route::Redo => Some(PoleAxis::EditHistory),
            Route::SetObjectVisibility(VisibilityState::Show | VisibilityState::Hide) => {
                Some(PoleAxis::Visibility)
            }
            Route::CameraShot(ShotPreset::DollyIn | ShotPreset::DollyOut) => {
                Some(PoleAxis::CameraDolly)
            }
            Route::CameraShot(ShotPreset::CraneUp | ShotPreset::CraneDown) => {
                Some(PoleAxis::CameraCrane)
            }
            Route::CameraShot(ShotPreset::LookAtSelection | ShotPreset::OrbitAroundSelection)
            | Route::ListObjects
            | Route::DescribeSelection
            | Route::GetPlaybackState
            | Route::TakeScreenshot
            | Route::PlayAnimation
            | Route::ToggleLoop
            | Route::SelectObject
            | Route::DeleteObject
            | Route::FocusCamera(_)
            | Route::SaveScene
            | Route::GenerateMotion(_)
            | Route::ComposeMotion(_)
            | Route::CameraDirection
            | Route::GenerateSprings(_)
            | Route::OpenRequest(_)
            | Route::EscapeAnchor => None,
        }
    }

    pub fn slot(self) -> Option<SlotKind> {
        match self {
            Route::SelectObject | Route::SetObjectVisibility(_) | Route::DeleteObject => {
                Some(SlotKind::ObjectName)
            }
            _ => None,
        }
    }

    pub fn bind(self, slots: &RouteSlots) -> Result<ToolCall, BindError> {
        let speed = slots.speed.unwrap_or(SpeedPreset::Normal);
        match self {
            Route::ListObjects => Ok(ToolCall::ListObjects),
            Route::DescribeSelection => Ok(ToolCall::DescribeSelection),
            Route::GetPlaybackState => Ok(ToolCall::GetPlaybackState),
            Route::TakeScreenshot => Ok(ToolCall::TakeScreenshot),
            Route::PlayAnimation => Ok(ToolCall::PlayAnimation),
            Route::StopAnimation => Ok(ToolCall::StopAnimation),
            Route::SetPlaybackSpeed(preset) => Ok(ToolCall::SetPlaybackSpeed(preset)),
            Route::SeekTime(position) => Ok(ToolCall::SeekTime(position)),
            Route::ToggleLoop => Ok(ToolCall::ToggleLoop),
            Route::Undo => Ok(ToolCall::Undo),
            Route::Redo => Ok(ToolCall::Redo),
            Route::SaveScene => Ok(ToolCall::SaveScene),
            Route::FocusCamera(target) => Ok(ToolCall::FocusCamera(target)),
            Route::GenerateMotion(category) => Ok(ToolCall::GenerateMotion(category, speed)),
            Route::ComposeMotion(motion) => Ok(ToolCall::ComposeMotion(ComposeRequest {
                motion,
                side: slots.side.unwrap_or(MotionSide::Right),
                count: slots.count.unwrap_or(1),
                speed,
            })),
            Route::CameraShot(preset) => Ok(ToolCall::CameraShot(preset, speed)),
            Route::CameraDirection => unreachable!(),
            Route::GenerateSprings(target) => Ok(ToolCall::GenerateSprings(target)),

            Route::SelectObject => Ok(ToolCall::SelectObject(self.take_object_name(slots)?)),
            Route::SetObjectVisibility(state) => Ok(ToolCall::SetObjectVisibility(
                self.take_object_name(slots)?,
                state,
            )),
            Route::DeleteObject => Ok(ToolCall::DeleteObject(self.take_object_name(slots)?)),

            Route::EscapeAnchor | Route::OpenRequest(_) => Err(BindError::MissingObjectName(self)),
            Route::PauseAnimation => Ok(ToolCall::PauseAnimation),
        }
    }

    fn take_object_name(self, slots: &RouteSlots) -> Result<ObjectName, BindError> {
        slots
            .object_name
            .as_ref()
            .filter(|name| !name.trim().is_empty())
            .map(|name| ObjectName(name.clone()))
            .ok_or(BindError::MissingObjectName(self))
    }
}

/// Read Only mode does not reject edit routes — it never puts them in the index,
/// so the router has no way to produce one.
pub fn routes_for_mode(mode: HelmMode) -> Vec<Route> {
    ALL_ROUTES
        .iter()
        .copied()
        .chain(compose_motion_routes())
        .chain(generate_springs_routes())
        .filter(|route| route.is_available_in(mode))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// The router index in `AnimationModelTraining scripts/helm_router/route_schema.py` must expand
    /// to exactly these ids, or the measured accuracy does not describe this build.
    const EXPECTED_ROUTE_IDS: [&str; 37] = [
        "list_objects",
        "describe_selection",
        "get_playback_state",
        "take_screenshot",
        "play_animation",
        "pause_animation",
        "stop_animation",
        "set_playback_speed:slow",
        "set_playback_speed:normal",
        "set_playback_speed:fast",
        "seek_time:start",
        "seek_time:end",
        "seek_time:next_key",
        "seek_time:prev_key",
        "toggle_loop",
        "select_object",
        "set_object_visibility:show",
        "set_object_visibility:hide",
        "delete_object",
        "focus_camera:selection",
        "focus_camera:model",
        "focus_camera:reset",
        "undo",
        "redo",
        "save_scene",
        "generate_motion:walk",
        "generate_motion:run",
        "generate_motion:idle",
        "generate_motion:jump",
        "generate_motion:turn",
        "camera_shot:look_at_selection",
        "camera_shot:orbit_around_selection",
        "camera_shot:dolly_in",
        "camera_shot:dolly_out",
        "camera_shot:crane_up",
        "camera_shot:crane_down",
        "camera_direction",
    ];

    #[test]
    fn spring_routes_round_trip_through_their_ids() {
        for route in generate_springs_routes() {
            assert_eq!(Route::from_id(&route.id()), Some(route));
            assert!(route.has_declared_labels());
            assert!(!route.is_available_in(HelmMode::ReadOnly));
        }
    }

    #[test]
    fn route_ids_match_the_evaluated_index() {
        let actual: Vec<String> = ALL_ROUTES.iter().map(|route| route.id()).collect();
        assert_eq!(actual, EXPECTED_ROUTE_IDS);
    }

    #[test]
    fn operation_names_are_title_cased_route_ids() {
        assert_eq!(Route::PauseAnimation.operation_name(), "Pause Animation");
        assert_eq!(
            Route::CameraShot(ShotPreset::OrbitAroundSelection).operation_name(),
            "Camera Shot: Orbit Around Selection"
        );
    }

    #[test]
    fn route_ids_are_unique() {
        let routes = routes_for_mode(HelmMode::AllowEdit);
        let ids: HashSet<String> = routes.iter().map(|route| route.id()).collect();
        assert_eq!(ids.len(), routes.len());
    }

    #[test]
    fn compose_motion_routes_cover_the_pose_table_and_round_trip_their_ids() {
        let routes = compose_motion_routes();
        assert_eq!(routes.len(), PoseTable::builtin().motions().len());
        for route in &routes {
            assert_eq!(route.tool_name(), "compose_motion");
            assert_eq!(route.slot(), None);
            assert_eq!(route.kind(), RouteKind::Edit);
            assert_eq!(Route::from_id(&route.id()), Some(*route));
        }
        assert!(routes.contains(&Route::ComposeMotion("wave")));
        assert_eq!(Route::from_id("compose_motion:moonwalk"), None);
    }

    #[test]
    fn compose_motion_binds_side_count_and_speed_from_slots() {
        let slots = RouteSlots {
            object_name: None,
            speed: Some(SpeedPreset::Slow),
            side: Some(MotionSide::Left),
            count: Some(3),
        };
        assert_eq!(
            Route::ComposeMotion("wave").bind(&slots),
            Ok(ToolCall::ComposeMotion(ComposeRequest {
                motion: "wave",
                side: MotionSide::Left,
                count: 3,
                speed: SpeedPreset::Slow,
            }))
        );
        assert_eq!(
            Route::ComposeMotion("wave").bind(&RouteSlots::default()),
            Ok(ToolCall::ComposeMotion(ComposeRequest {
                motion: "wave",
                side: MotionSide::Right,
                count: 1,
                speed: SpeedPreset::Normal,
            }))
        );
    }

    #[test]
    fn only_object_routes_carry_a_slot() {
        let with_slot: Vec<String> = ALL_ROUTES
            .iter()
            .filter(|route| route.slot().is_some())
            .map(|route| route.id())
            .collect();
        assert_eq!(
            with_slot,
            [
                "select_object",
                "set_object_visibility:show",
                "set_object_visibility:hide",
                "delete_object"
            ]
        );
    }

    #[test]
    fn read_only_mode_excludes_every_edit_route() {
        let routes = routes_for_mode(HelmMode::ReadOnly);
        assert_eq!(routes.len(), 4);
        assert!(routes
            .iter()
            .all(|route| route.kind() == RouteKind::ReadOnly));
        assert!(!routes.contains(&Route::PlayAnimation));
        assert!(!routes.contains(&Route::SaveScene));
    }

    #[test]
    fn allow_edit_mode_exposes_every_route() {
        assert_eq!(
            routes_for_mode(HelmMode::AllowEdit).len(),
            ALL_ROUTES.len() + compose_motion_routes().len() + generate_springs_routes().len()
        );
    }

    #[test]
    fn every_slotless_route_binds_without_slots() {
        let slots = RouteSlots::default();
        for route in ALL_ROUTES
            .iter()
            .filter(|route| route.slot().is_none() && !matches!(route, Route::CameraDirection))
        {
            assert!(route.bind(&slots).is_ok(), "{} failed to bind", route.id());
        }
    }

    #[test]
    fn object_routes_reject_a_missing_name() {
        let slots = RouteSlots::default();
        assert_eq!(
            Route::SelectObject.bind(&slots),
            Err(BindError::MissingObjectName(Route::SelectObject))
        );
    }

    #[test]
    fn object_routes_reject_a_blank_name() {
        let slots = RouteSlots::with_object_name("   ");
        assert_eq!(
            Route::SelectObject.bind(&slots),
            Err(BindError::MissingObjectName(Route::SelectObject))
        );
    }

    #[test]
    fn object_routes_bind_the_supplied_name() {
        let slots = RouteSlots::with_object_name("Hero");
        assert_eq!(
            Route::SetObjectVisibility(VisibilityState::Hide).bind(&slots),
            Ok(ToolCall::SetObjectVisibility(
                ObjectName("Hero".to_string()),
                VisibilityState::Hide
            ))
        );
    }

    #[test]
    fn generate_motion_defaults_to_normal_speed_without_a_modifier() {
        let slots = RouteSlots::default();
        assert_eq!(
            Route::GenerateMotion(MotionCategory::Walk).bind(&slots),
            Ok(ToolCall::GenerateMotion(
                MotionCategory::Walk,
                SpeedPreset::Normal
            ))
        );
    }

    #[test]
    fn generate_motion_takes_the_speed_modifier_when_present() {
        let slots = RouteSlots {
            speed: Some(SpeedPreset::Slow),
            ..RouteSlots::default()
        };
        assert_eq!(
            Route::GenerateMotion(MotionCategory::Walk).bind(&slots),
            Ok(ToolCall::GenerateMotion(
                MotionCategory::Walk,
                SpeedPreset::Slow
            ))
        );
    }
}
