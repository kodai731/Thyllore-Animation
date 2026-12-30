use super::icon::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, thyllore_history_core::HeldMemory)]
pub enum EntityIcon {
    #[default]
    Empty,
    Model,
    Mesh,
    Light,
    Camera,
    Grid,
    Gizmo,
    Billboard,
    Effect(Icon),
}

impl EntityIcon {
    pub fn kind_name(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Model => "model",
            Self::Mesh => "mesh",
            Self::Light => "light",
            Self::Camera => "camera",
            Self::Grid => "grid",
            Self::Gizmo => "gizmo",
            Self::Billboard => "billboard",
            Self::Effect(_) => "effect",
        }
    }
}

#[derive(
    Clone, Debug, Default, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(view)]
pub struct EditorDisplay {
    pub icon: EntityIcon,
    pub expanded: bool,
}

impl EditorDisplay {
    pub fn new(icon: EntityIcon) -> Self {
        Self {
            icon,
            expanded: false,
        }
    }

    pub fn with_expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }
}
