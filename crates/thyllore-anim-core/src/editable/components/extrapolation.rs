use super::blend::BlendMode;

/// What a clip instance contributes outside its time range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thyllore_history_core::HeldMemory)]
pub enum Extrapolation {
    Nothing,
    Hold,
    HoldForward,
}

impl Extrapolation {
    pub const ALL: [Extrapolation; 3] = [
        Extrapolation::Nothing,
        Extrapolation::Hold,
        Extrapolation::HoldForward,
    ];

    pub fn default_for(blend_mode: BlendMode) -> Self {
        match blend_mode {
            BlendMode::Override => Extrapolation::Hold,
            BlendMode::Additive => Extrapolation::HoldForward,
        }
    }

    /// What an instance placed after the first one starts with: it never poses the time before it.
    pub fn without_start_hold(self) -> Self {
        match self {
            Extrapolation::Hold => Extrapolation::HoldForward,
            Extrapolation::Nothing | Extrapolation::HoldForward => self,
        }
    }

    /// Stable name persisted in scene files.
    pub fn name(&self) -> &'static str {
        match self {
            Extrapolation::Nothing => "Nothing",
            Extrapolation::Hold => "Hold",
            Extrapolation::HoldForward => "HoldForward",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Extrapolation::ALL
            .into_iter()
            .find(|extrapolation| extrapolation.name() == name)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Extrapolation::Nothing => "Nothing",
            Extrapolation::Hold => "Hold",
            Extrapolation::HoldForward => "Hold Forward",
        }
    }

    pub fn holds_start(&self) -> bool {
        match self {
            Extrapolation::Hold => true,
            Extrapolation::Nothing | Extrapolation::HoldForward => false,
        }
    }

    pub fn holds_end(&self) -> bool {
        match self {
            Extrapolation::Hold | Extrapolation::HoldForward => true,
            Extrapolation::Nothing => false,
        }
    }
}
