/// The expression presets of the model entity that carries it, as edited since they were read from its file.
#[derive(Default, Clone, PartialEq, thyllore_history_core::Recorded)]
pub struct ModelExpressionLibrary {
    pub library: thyllore_avatar_core::expression::ExpressionLibrary,
}
