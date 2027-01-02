use std::collections::HashMap;

use thyllore_anim_core::editable::PropertyType;
use thyllore_anim_core::BoneId;

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct CurveEditorBuffer {
    pub snapshots: HashMap<(BoneId, PropertyType), Vec<(f32, f32)>>,
}

crate::startup_resource!(CurveEditorBuffer, Editor);

impl CurveEditorBuffer {
    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    pub fn clear(&mut self) {
        self.snapshots.clear();
    }

    pub fn has_snapshot(&self, bone_id: BoneId, property_type: PropertyType) -> bool {
        self.snapshots.contains_key(&(bone_id, property_type))
    }

    pub fn get_snapshot(
        &self,
        bone_id: BoneId,
        property_type: PropertyType,
    ) -> Option<&Vec<(f32, f32)>> {
        self.snapshots.get(&(bone_id, property_type))
    }
}
