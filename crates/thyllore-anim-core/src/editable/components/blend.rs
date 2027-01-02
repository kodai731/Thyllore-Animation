#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, thyllore_history_core::HeldMemory)]
pub enum BlendMode {
    #[default]
    Override,
    Additive,
}

impl BlendMode {
    pub const ALL: [BlendMode; 2] = [BlendMode::Override, BlendMode::Additive];

    /// Stable name persisted in scene files.
    pub fn name(&self) -> &'static str {
        match self {
            BlendMode::Override => "Override",
            BlendMode::Additive => "Additive",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        BlendMode::ALL
            .into_iter()
            .find(|blend_mode| blend_mode.name() == name)
    }

    pub fn label(&self) -> &'static str {
        match self {
            BlendMode::Override => "Override",
            BlendMode::Additive => "Additive",
        }
    }

    pub fn default_ease_in(&self) -> EaseType {
        match self {
            BlendMode::Override => EaseType::Linear,
            BlendMode::Additive => EaseType::Linear,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, thyllore_history_core::HeldMemory)]
pub enum EaseType {
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Stepped,
}

impl EaseType {
    /// Stable name persisted in scene files.
    pub fn name(&self) -> &'static str {
        match self {
            EaseType::Linear => "Linear",
            EaseType::EaseIn => "EaseIn",
            EaseType::EaseOut => "EaseOut",
            EaseType::EaseInOut => "EaseInOut",
            EaseType::Stepped => "Stepped",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [
            EaseType::Linear,
            EaseType::EaseIn,
            EaseType::EaseOut,
            EaseType::EaseInOut,
            EaseType::Stepped,
        ]
        .into_iter()
        .find(|ease_type| ease_type.name() == name)
    }
}
