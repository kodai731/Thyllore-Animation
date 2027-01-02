/// The clip of its own file a model entity plays once the file is loaded, named as the file names it.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    thyllore_history_core::Recorded,
)]
pub struct ModelClipRequest {
    pub clip_name: String,
}
