use thyllore_effect_core::flame::FieldManifest;

/// Attribute: this entity's look is field-driven; the manifest is attached by `field_manifest_sync`.
#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct FieldAffected {
    pub manifest: FieldManifest,
}
