//! Requests worded the same way for different operations (「止めて」 pauses or stops). Each is a
//! class of the trained router index whose exemplars are the wordings that leave the reading open.

use super::route::Route;
use super::tool_call::{MotionCategory, ShotPreset};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenRequest {
    PlaybackHalt,
    Rotation,
    CameraRotation,
}

impl OpenRequest {
    pub const ALL: [OpenRequest; 3] = [
        OpenRequest::PlaybackHalt,
        OpenRequest::Rotation,
        OpenRequest::CameraRotation,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            OpenRequest::PlaybackHalt => "playback_halt",
            OpenRequest::Rotation => "rotation",
            OpenRequest::CameraRotation => "camera_rotation",
        }
    }

    /// The routes the request may mean, which the user is asked to choose between.
    pub fn readings(self) -> &'static [Route] {
        const TURN: Route = Route::GenerateMotion(MotionCategory::Turn);
        const ORBIT: Route = Route::CameraShot(ShotPreset::OrbitAroundSelection);

        match self {
            OpenRequest::PlaybackHalt => &[Route::PauseAnimation, Route::StopAnimation],
            OpenRequest::Rotation => &[TURN, ORBIT, Route::CameraDirection],
            OpenRequest::CameraRotation => &[ORBIT, Route::CameraDirection],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_open_request_offers_at_least_two_distinct_readings() {
        for request in OpenRequest::ALL {
            let readings = request.readings();
            assert!(readings.len() >= 2, "{request:?}");
            for (position, reading) in readings.iter().enumerate() {
                assert!(!readings[..position].contains(reading), "{request:?}");
                assert!(!matches!(reading, Route::OpenRequest(_)), "{request:?}");
            }
        }
    }
}
