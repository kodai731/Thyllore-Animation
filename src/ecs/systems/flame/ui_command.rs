#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum FlameUiCommand {
    #[edit_label("Edit baked flame")]
    UpdateBaked(Box<thyllore_effect_core::flame::FlameBaked>),
    #[edit_label("Apply flame texture fit")]
    ApplyTextureFit {
        path: String,
        blend: f32,
        groups: [bool; 4],
        profile: bool,
    },
    #[edit_label("Apply flame style")]
    ApplyStyle {
        path: String,
        groups: [bool; 3],
    },
    #[edit_label("Save flame style")]
    SaveStyle {
        name: String,
    },
    #[edit_label("Toggle flame trail")]
    UpdateTrailEnabled(bool),
    #[edit_label("Edit flame trail fade")]
    UpdateTrailFade(f32),
    DumpWallProbe {
        viewport_size: [f32; 2],
    },
}
