use std::collections::{HashMap, HashSet};

use crate::asset::{AssetId, AssetStorage};
use crate::ecs::resource::ClipPreview;
use thyllore_anim_core::editable::{EditableAnimationClip, SourceClipId};

#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct BakedHumanoidClips {
    pub by_key: HashMap<(SourceClipId, crate::ecs::world::Entity), BakedHumanoidClip>,
    pub failed: HashSet<(SourceClipId, crate::ecs::world::Entity)>,
    /// The rig revision of each model entity its baked clips were built with.
    pub rig_revisions: HashMap<crate::ecs::world::Entity, u64>,
    pub inferred_warned_revisions: HashMap<crate::ecs::world::Entity, u64>,
    pub scan_requested: bool,
    pub last_view: Option<(Option<SourceClipId>, ClipPreview, u32)>,
    /// The clips the schedules and the preview asked for at the last refresh, each with its model.
    pub last_needed_keys: HashSet<(SourceClipId, crate::ecs::world::Entity)>,
}

crate::startup_resource!(BakedHumanoidClips, Editor);

pub struct BakedHumanoidClip {
    pub fps: u32,
    pub asset_id: AssetId,
    pub clip: EditableAnimationClip,
}

impl BakedHumanoidClips {
    pub fn invalidate_source(&mut self, source_id: SourceClipId) -> Vec<AssetId> {
        self.failed.retain(|(sid, _)| *sid != source_id);
        let keys_to_remove: Vec<_> = self
            .by_key
            .keys()
            .filter(|(sid, _)| *sid == source_id)
            .copied()
            .collect();
        let mut asset_ids = HashSet::new();
        for key in keys_to_remove {
            if let Some(entry) = self.by_key.remove(&key) {
                asset_ids.insert(entry.asset_id);
            }
        }
        asset_ids.into_iter().collect()
    }

    /// Drops what was baked from a clip that left the library, with the playable assets of the bakes.
    pub fn release_source(&mut self, source_id: SourceClipId, assets: &mut AssetStorage) {
        for asset_id in self.invalidate_source(source_id) {
            assets.animation_clips.remove(&asset_id);
        }
    }

    pub fn invalidate_entity(&mut self, entity: crate::ecs::world::Entity) -> Vec<AssetId> {
        self.failed.retain(|(_, e)| *e != entity);
        let keys_to_remove: Vec<_> = self
            .by_key
            .keys()
            .filter(|(_, e)| *e == entity)
            .copied()
            .collect();
        let mut asset_ids = HashSet::new();
        for key in keys_to_remove {
            if let Some(entry) = self.by_key.remove(&key) {
                asset_ids.insert(entry.asset_id);
            }
        }
        asset_ids.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(
        _source_id: SourceClipId,
        _entity: crate::ecs::world::Entity,
        asset_id: AssetId,
    ) -> BakedHumanoidClip {
        BakedHumanoidClip {
            fps: 30,
            asset_id,
            clip: EditableAnimationClip::new(0, "test".to_string()),
        }
    }

    #[test]
    fn invalidate_source_removes_every_entity_entry() {
        let mut clips = BakedHumanoidClips::default();
        let source: SourceClipId = 1;
        let e1: crate::ecs::world::Entity = 0;
        let e2: crate::ecs::world::Entity = 1;
        clips.by_key.insert((source, e1), make_entry(source, e1, 1));
        clips.by_key.insert((source, e2), make_entry(source, e2, 2));

        let removed = clips.invalidate_source(source);

        assert_eq!(clips.by_key.len(), 0);
        assert_eq!(removed.len(), 2);
        assert!(removed.contains(&1));
        assert!(removed.contains(&2));
    }
}
