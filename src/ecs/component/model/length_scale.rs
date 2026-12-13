/// The uniform factor baked into the lengths of a model entity, relative to the lengths its file holds.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ModelLengthScale {
    pub factor: f32,
}
