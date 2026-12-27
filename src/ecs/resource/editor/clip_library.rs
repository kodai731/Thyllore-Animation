use std::collections::{HashMap, HashSet};

use crate::asset::AssetId;
use crate::ecs::world::Entity;
use thyllore_anim_core::editable::{EditableAnimationClip, SourceClip, SourceClipId};

/// One load of a model entity; the clips it brought are that model's until the entity loads again or leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelLoad {
    owner: Entity,
    serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipOrigin {
    Model(ModelLoad),
    /// A bake produced the clip and it is still as baked.
    Bake,
    User,
}

#[derive(Clone, Debug)]
pub struct RemovedClip {
    pub source: SourceClip,
    pub origin: ClipOrigin,
}

/// A clip and whose clip it is, as an edit found it.
#[derive(Clone, Debug)]
pub struct ClipRevision {
    pub clip: EditableAnimationClip,
    pub origin: ClipOrigin,
}

#[derive(Clone, Debug, Default)]
pub struct ClipLibrary {
    pub source_clips: HashMap<SourceClipId, SourceClip>,
    pub dirty_sources: HashSet<SourceClipId>,
    pub next_source_id: SourceClipId,
    pub source_to_asset_id: HashMap<SourceClipId, AssetId>,
    model_clip_loads: HashMap<SourceClipId, ModelLoad>,
    unedited_bake_clips: HashSet<SourceClipId>,
    live_model_loads: HashMap<Entity, ModelLoad>,
    last_model_load_serial: u64,
    released_asset_ids: Vec<AssetId>,
    /// The clips each live load brought, in the order of the file and under the names of the file.
    brought_clips: HashMap<Entity, Vec<(SourceClipId, String)>>,
    /// The clips a model's release took, until the model's next load.
    released_model_clips: HashMap<Entity, Vec<ReleasedModelClip>>,
}

/// The clips of one model and the load that owns them, taken out of the library under their ids.
#[must_use]
#[derive(Debug)]
pub struct DetachedModelClips {
    owner: Entity,
    live_load: Option<ModelLoad>,
    brought_clips: Option<Vec<(SourceClipId, String)>>,
    released_clips: Option<Vec<ReleasedModelClip>>,
    clips: Vec<(SourceClipId, RemovedClip)>,
}

impl DetachedModelClips {
    pub fn clip_ids(&self) -> impl Iterator<Item = SourceClipId> + '_ {
        self.clips.iter().map(|(id, _)| *id)
    }

    pub fn holds_nothing(&self) -> bool {
        self.live_load.is_none()
            && self.brought_clips.is_none()
            && self.released_clips.is_none()
            && self.clips.is_empty()
    }
}

/// A clip a release took, named as the next load of its model finds it again.
#[derive(Clone, Debug)]
struct ReleasedModelClip {
    id: SourceClipId,
    name: String,
    same_name_position: usize,
}

impl ClipLibrary {
    pub fn new() -> Self {
        Self {
            source_clips: HashMap::new(),
            dirty_sources: HashSet::new(),
            next_source_id: 1,
            source_to_asset_id: HashMap::new(),
            model_clip_loads: HashMap::new(),
            unedited_bake_clips: HashSet::new(),
            live_model_loads: HashMap::new(),
            last_model_load_serial: 0,
            released_asset_ids: Vec::new(),
            brought_clips: HashMap::new(),
            released_model_clips: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.clear_editable();
    }

    pub fn clear_editable(&mut self) {
        self.source_clips.clear();
        self.dirty_sources.clear();
        self.source_to_asset_id.clear();
        self.unedited_bake_clips.clear();
    }

    /// Starts the one live load of `owner`; the clips it brings are adopted with the returned load.
    pub fn begin_model_load(&mut self, owner: Entity) -> ModelLoad {
        self.last_model_load_serial += 1;
        let load = ModelLoad {
            owner,
            serial: self.last_model_load_serial,
        };

        let unreleased_load = self.live_model_loads.insert(owner, load);
        debug_assert!(
            unreleased_load.is_none(),
            "model entity {owner} loads again before its clips were released"
        );
        self.brought_clips.insert(owner, Vec::new());
        load
    }

    /// Clips are adopted in the order the file brings them.
    pub fn adopt_model_clip(&mut self, id: SourceClipId, load: ModelLoad) {
        self.model_clip_loads.insert(id, load);
        self.note_brought_clip(id, load.owner);
    }

    fn note_brought_clip(&mut self, id: SourceClipId, owner: Entity) {
        let Some(name) = self.get(id).map(|clip| clip.name.clone()) else {
            return;
        };

        let brought_clips = self.brought_clips.entry(owner).or_default();
        let is_noted = brought_clips.iter().any(|(noted_id, _)| *noted_id == id);
        if !is_noted {
            brought_clips.push((id, name));
        }
    }

    fn is_live_load(&self, load: ModelLoad) -> bool {
        self.live_model_loads.get(&load.owner) == Some(&load)
    }

    /// Makes the clip one of `owner`'s model clips, as if the load that gave the model its meshes brought it.
    pub fn adopt_clip_of_model(&mut self, id: SourceClipId, owner: Entity) {
        let load = match self.live_model_loads.get(&owner) {
            Some(live_load) => *live_load,
            None => self.begin_model_load(owner),
        };

        self.adopt_model_clip(id, load);
    }

    /// Registers the clip as what a bake produced, until an edit makes it the user's clip.
    pub fn adopt_bake_clip(&mut self, id: SourceClipId) {
        if self.source_clips.contains_key(&id) {
            self.unedited_bake_clips.insert(id);
        }
    }

    pub fn is_unedited_bake_clip(&self, id: SourceClipId) -> bool {
        self.unedited_bake_clips.contains(&id)
    }

    /// Removes the clips `owner`'s file brought and ends its load; a clip the user edited stays.
    /// A release that takes no clip leaves what an earlier release of a model that has not loaded
    /// since recorded.
    pub fn release_model_clips(&mut self, owner: Entity) -> Vec<SourceClipId> {
        self.live_model_loads.remove(&owner);

        let mut released_ids: Vec<SourceClipId> = self
            .model_clip_loads
            .iter()
            .filter(|(_, load)| load.owner == owner)
            .map(|(id, _)| *id)
            .collect();
        released_ids.sort_unstable();
        let released_clips: Vec<ReleasedModelClip> = released_ids
            .iter()
            .filter_map(|id| {
                Some(ReleasedModelClip {
                    id: *id,
                    name: self.get(*id)?.name.clone(),
                    same_name_position: self.same_name_position(*id)?,
                })
            })
            .collect();
        if !released_clips.is_empty() {
            self.released_model_clips.insert(owner, released_clips);
        }
        self.brought_clips.remove(&owner);

        for id in &released_ids {
            self.remove(*id);
        }
        released_ids
    }

    /// The clips `owner`'s file brought that are still what the file brought, in id order.
    pub fn model_clip_ids(&self, owner: Entity) -> Vec<SourceClipId> {
        let mut clip_ids: Vec<SourceClipId> = self
            .model_clip_loads
            .iter()
            .filter(|(_, load)| load.owner == owner)
            .map(|(id, _)| *id)
            .collect();
        clip_ids.sort_unstable();
        clip_ids
    }

    /// Takes `owner`'s model clips and its load out, to be given back by `attach_model_clips`; a clip
    /// the user edited stays.
    pub fn detach_model_clips(&mut self, owner: Entity) -> DetachedModelClips {
        let clips = self
            .model_clip_ids(owner)
            .into_iter()
            .filter_map(|id| Some((id, self.remove(id)?)))
            .collect();

        DetachedModelClips {
            owner,
            live_load: self.live_model_loads.remove(&owner),
            brought_clips: self.brought_clips.remove(&owner),
            released_clips: self.released_model_clips.remove(&owner),
            clips,
        }
    }

    pub fn attach_model_clips(&mut self, detached: DetachedModelClips) {
        let owner = detached.owner;
        if let Some(live_load) = detached.live_load {
            self.live_model_loads.insert(owner, live_load);
        }
        if let Some(brought_clips) = detached.brought_clips {
            self.brought_clips.insert(owner, brought_clips);
        }
        if let Some(released_clips) = detached.released_clips {
            self.released_model_clips.insert(owner, released_clips);
        }

        for (id, removed) in detached.clips {
            self.restore(id, removed);
        }
    }

    /// The ids `owner`'s clips had before its last release, each with the id the clip of that name
    /// has now; clips of one name are paired by their position in the file. Asked once per load:
    /// the ids are forgotten afterwards.
    pub fn take_reloaded_model_clips(
        &mut self,
        owner: Entity,
    ) -> Vec<(SourceClipId, Option<SourceClipId>)> {
        let released_clips = self.released_model_clips.remove(&owner).unwrap_or_default();

        released_clips
            .iter()
            .map(|released| {
                let reloaded_id =
                    self.find_model_clip_at(owner, &released.name, released.same_name_position);

                (released.id, reloaded_id)
            })
            .collect()
    }

    /// Which of the clips of its name the file of its model brings the clip is, counted in the order
    /// of the file; an edit of an earlier clip of that name does not change it.
    pub fn same_name_position(&self, id: SourceClipId) -> Option<usize> {
        self.brought_clips.values().find_map(|brought_clips| {
            let position = brought_clips
                .iter()
                .position(|(brought_id, _)| *brought_id == id)?;
            let name = &brought_clips[position].1;
            let earlier_clips_of_name = brought_clips[..position]
                .iter()
                .filter(|(_, earlier_name)| earlier_name == name)
                .count();

            Some(earlier_clips_of_name)
        })
    }

    /// The clip at `same_name_position` among the clips named `clip_name` that `owner`'s file
    /// brought, while it is still what the file brought.
    pub fn find_model_clip_at(
        &self,
        owner: Entity,
        clip_name: &str,
        same_name_position: usize,
    ) -> Option<SourceClipId> {
        let clip_id = self
            .brought_clips
            .get(&owner)?
            .iter()
            .filter(|(_, name)| name == clip_name)
            .nth(same_name_position)
            .map(|(clip_id, _)| *clip_id)?;

        (self.model_clip_owner(clip_id) == Some(owner)).then_some(clip_id)
    }

    /// Forgets the released clips of every model that cannot load again.
    pub fn keep_released_clips_of(&mut self, can_load_again: impl Fn(Entity) -> bool) {
        self.released_model_clips
            .retain(|owner, _| can_load_again(*owner));
    }

    #[cfg(test)]
    pub(crate) fn adopt_model_clips_for_test(
        &mut self,
        ids: impl IntoIterator<Item = SourceClipId>,
    ) {
        const TEST_MODEL: Entity = 0;
        for id in ids {
            self.adopt_clip_of_model(id, TEST_MODEL);
        }
    }

    /// The model entity whose file brought the clip, while the clip is still what the file brought.
    pub fn model_clip_owner(&self, id: SourceClipId) -> Option<Entity> {
        let load = *self.model_clip_loads.get(&id)?;

        self.is_live_load(load).then_some(load.owner)
    }

    /// A loaded clip the model did not bring stays selected across a model load.
    pub fn is_user_clip_selected(&self, selected: Option<SourceClipId>) -> bool {
        selected.is_some_and(|id| self.get(id).is_some() && !self.is_model_clip(id))
    }

    /// A model clip is still what the model file brought, so the model file is its only source.
    pub fn is_model_clip(&self, id: SourceClipId) -> bool {
        self.model_clip_loads.contains_key(&id)
    }

    pub fn user_clip_ids(&self) -> Vec<SourceClipId> {
        let mut ids: Vec<SourceClipId> = self
            .all_clip_ids()
            .copied()
            .filter(|id| !self.is_model_clip(*id))
            .collect();
        ids.sort_unstable();
        ids
    }

    pub fn get(&self, id: SourceClipId) -> Option<&EditableAnimationClip> {
        self.source_clips.get(&id).map(|s| &s.editable_clip)
    }

    /// Editing a model clip or a bake clip makes it the user's clip.
    pub fn get_mut(&mut self, id: SourceClipId) -> Option<&mut EditableAnimationClip> {
        self.model_clip_loads.remove(&id);
        self.unedited_bake_clips.remove(&id);
        self.dirty_sources.insert(id);
        self.source_clips.get_mut(&id).map(|s| &mut s.editable_clip)
    }

    /// Binding a clip's tracks to a changed skeleton is not an edit: the clip keeps its origin.
    pub fn rebind_mut(&mut self, id: SourceClipId) -> Option<&mut EditableAnimationClip> {
        self.dirty_sources.insert(id);
        self.source_clips.get_mut(&id).map(|s| &mut s.editable_clip)
    }

    pub fn get_source(&self, id: SourceClipId) -> Option<&SourceClip> {
        self.source_clips.get(&id)
    }

    pub fn get_source_mut(&mut self, id: SourceClipId) -> Option<&mut SourceClip> {
        self.source_clips.get_mut(&id)
    }

    pub fn get_asset_id_for_source(&self, source_id: SourceClipId) -> Option<AssetId> {
        self.source_to_asset_id.get(&source_id).copied()
    }

    pub fn origin(&self, id: SourceClipId) -> ClipOrigin {
        match self.model_clip_loads.get(&id) {
            Some(load) => ClipOrigin::Model(*load),
            None if self.is_unedited_bake_clip(id) => ClipOrigin::Bake,
            None => ClipOrigin::User,
        }
    }

    pub fn revision(&self, id: SourceClipId) -> Option<ClipRevision> {
        let clip = self.get(id)?.clone();
        let origin = self.origin(id);

        Some(ClipRevision { clip, origin })
    }

    /// Undoing the edit that made a model clip or a bake clip the user's gives the clip its origin back.
    pub fn restore_revision(&mut self, id: SourceClipId, revision: ClipRevision) {
        let Some(source) = self.source_clips.get_mut(&id) else {
            return;
        };

        source.editable_clip = revision.clip;
        self.dirty_sources.insert(id);
        self.set_origin(id, revision.origin);
    }

    /// A clip of a model the scene no longer holds has no model to go back to and stays the user's.
    pub fn set_origin(&mut self, id: SourceClipId, origin: ClipOrigin) {
        if !self.source_clips.contains_key(&id) {
            return;
        }

        self.model_clip_loads.remove(&id);
        self.unedited_bake_clips.remove(&id);

        match origin {
            ClipOrigin::Model(load) if self.is_live_load(load) => {
                self.model_clip_loads.insert(id, load);
            }
            ClipOrigin::Bake => {
                self.unedited_bake_clips.insert(id);
            }
            ClipOrigin::Model(_) | ClipOrigin::User => {}
        }
    }

    /// The playable asset of the removed clip is released by the next playable asset sync.
    pub fn remove(&mut self, id: SourceClipId) -> Option<RemovedClip> {
        let origin = self.origin(id);

        self.dirty_sources.remove(&id);
        self.model_clip_loads.remove(&id);
        self.unedited_bake_clips.remove(&id);
        self.released_asset_ids
            .extend(self.source_to_asset_id.remove(&id));

        self.source_clips
            .remove(&id)
            .map(|source| RemovedClip { source, origin })
    }

    /// The restored clip gets its playable asset from the next playable asset sync.
    pub fn restore(&mut self, id: SourceClipId, removed: RemovedClip) {
        self.source_clips.insert(id, removed.source);
        self.dirty_sources.insert(id);
        self.set_origin(id, removed.origin);
    }

    pub fn take_released_asset_ids(&mut self) -> Vec<AssetId> {
        std::mem::take(&mut self.released_asset_ids)
    }

    pub fn is_dirty(&self, id: SourceClipId) -> bool {
        self.dirty_sources.contains(&id)
    }

    pub fn mark_clean(&mut self, id: SourceClipId) {
        self.dirty_sources.remove(&id);
    }

    pub fn mark_dirty(&mut self, id: SourceClipId) {
        if self.source_clips.contains_key(&id) {
            self.dirty_sources.insert(id);
        }
    }

    pub fn dirty_clip_ids(&self) -> impl Iterator<Item = &SourceClipId> {
        self.dirty_sources.iter()
    }

    pub fn all_clip_ids(&self) -> impl Iterator<Item = &SourceClipId> {
        self.source_clips.keys()
    }

    pub fn clip_count(&self) -> usize {
        self.source_clips.len()
    }

    pub fn find_source_by_name(&self, name: &str) -> Option<SourceClipId> {
        self.source_clips
            .iter()
            .find(|(_, s)| s.editable_clip.name == name)
            .map(|(id, _)| *id)
    }

    pub fn find_sources_by_name(&self, name: &str) -> Vec<SourceClipId> {
        let mut clip_ids: Vec<SourceClipId> = self
            .source_clips
            .iter()
            .filter(|(_, source)| source.editable_clip.name == name)
            .map(|(id, _)| *id)
            .collect();
        clip_ids.sort_unstable();
        clip_ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIP_ID: SourceClipId = 7;
    const ASSET_ID: AssetId = 107;
    const MODEL: Entity = 3;

    fn library_with_model_clip() -> ClipLibrary {
        let mut library = ClipLibrary::new();
        let clip = EditableAnimationClip::new(CLIP_ID, "clip".to_string());
        library
            .source_clips
            .insert(CLIP_ID, SourceClip::new(CLIP_ID, clip));
        library.source_to_asset_id.insert(CLIP_ID, ASSET_ID);
        let load = library.begin_model_load(MODEL);
        library.adopt_model_clip(CLIP_ID, load);
        library.dirty_sources.insert(CLIP_ID);
        library
    }

    #[test]
    fn remove_leaves_no_record_of_the_clip() {
        let mut library = library_with_model_clip();

        let removed = library.remove(CLIP_ID).expect("removed clip");

        assert_eq!(
            removed.origin,
            ClipOrigin::Model(library.live_model_loads[&MODEL])
        );
        assert!(library.get(CLIP_ID).is_none());
        assert!(!library.is_model_clip(CLIP_ID));
        assert!(!library.is_dirty(CLIP_ID));
        assert!(library.get_asset_id_for_source(CLIP_ID).is_none());
        assert_eq!(library.take_released_asset_ids(), vec![ASSET_ID]);
    }

    #[test]
    fn remove_of_an_unknown_clip_releases_nothing() {
        let mut library = ClipLibrary::new();

        assert!(library.remove(CLIP_ID).is_none());
        assert!(library.take_released_asset_ids().is_empty());
    }

    #[test]
    fn editing_a_model_clip_makes_it_a_user_clip() {
        let mut library = library_with_model_clip();

        library.get_mut(CLIP_ID).expect("clip").duration = 2.0;

        assert_eq!(library.origin(CLIP_ID), ClipOrigin::User);
    }

    #[test]
    fn restoring_the_revision_before_an_edit_gives_the_clip_back_to_the_model() {
        let mut library = library_with_model_clip();
        let before = library.revision(CLIP_ID).expect("revision");
        library.get_mut(CLIP_ID).expect("clip").duration = 2.0;

        library.restore_revision(CLIP_ID, before);

        assert!(library.is_model_clip(CLIP_ID));
        assert_eq!(library.get(CLIP_ID).expect("clip").duration, 0.0);
    }

    #[test]
    fn restoring_a_revision_after_the_model_was_replaced_keeps_the_clip_the_users() {
        let mut library = library_with_model_clip();
        let before = library.revision(CLIP_ID).expect("revision");
        library.get_mut(CLIP_ID).expect("clip").duration = 2.0;
        library.release_model_clips(MODEL);

        library.restore_revision(CLIP_ID, before);

        assert_eq!(library.origin(CLIP_ID), ClipOrigin::User);
        assert_eq!(library.get(CLIP_ID).expect("clip").duration, 0.0);
    }

    #[test]
    fn restoring_a_removed_clip_after_the_model_was_replaced_makes_it_the_users() {
        let mut library = library_with_model_clip();
        let removed = library.remove(CLIP_ID).expect("removed clip");
        library.release_model_clips(MODEL);

        library.restore(CLIP_ID, removed);

        assert_eq!(library.origin(CLIP_ID), ClipOrigin::User);
    }

    #[test]
    fn a_clip_adopted_for_a_loaded_model_joins_the_load_of_its_file_clips() {
        let mut library = library_with_model_clip();
        let adopted_clip_id = CLIP_ID + 1;

        library.adopt_clip_of_model(adopted_clip_id, MODEL);

        assert_eq!(library.origin(adopted_clip_id), library.origin(CLIP_ID));
    }

    fn library_with_bake_clip() -> ClipLibrary {
        let mut library = ClipLibrary::new();
        let clip = EditableAnimationClip::new(CLIP_ID, "clip_spring_baked".to_string());
        library
            .source_clips
            .insert(CLIP_ID, SourceClip::new(CLIP_ID, clip));
        library.adopt_bake_clip(CLIP_ID);
        library
    }

    #[test]
    fn editing_a_bake_clip_makes_it_a_user_clip() {
        let mut library = library_with_bake_clip();

        library.get_mut(CLIP_ID).expect("clip").duration = 2.0;

        assert_eq!(library.origin(CLIP_ID), ClipOrigin::User);
    }

    #[test]
    fn restoring_the_revision_before_an_edit_makes_a_bake_clip_unedited_again() {
        let mut library = library_with_bake_clip();
        let before = library.revision(CLIP_ID).expect("revision");
        library.get_mut(CLIP_ID).expect("clip").duration = 2.0;

        library.restore_revision(CLIP_ID, before);

        assert!(library.is_unedited_bake_clip(CLIP_ID));
    }

    #[test]
    fn rebinding_a_bake_clip_keeps_it_unedited() {
        let mut library = library_with_bake_clip();

        library.rebind_mut(CLIP_ID).expect("clip").tracks.clear();

        assert!(library.is_unedited_bake_clip(CLIP_ID));
    }

    #[test]
    fn a_bake_clip_is_not_a_model_clip() {
        let library = library_with_bake_clip();

        assert!(!library.is_model_clip(CLIP_ID));
    }

    #[test]
    fn a_removed_bake_clip_comes_back_unedited() {
        let mut library = library_with_bake_clip();
        let removed = library.remove(CLIP_ID).expect("removed clip");
        let is_unedited_while_removed = library.is_unedited_bake_clip(CLIP_ID);

        library.restore(CLIP_ID, removed);

        assert!(!is_unedited_while_removed);
        assert!(library.is_unedited_bake_clip(CLIP_ID));
    }

    #[test]
    fn rebinding_a_model_clip_keeps_its_origin() {
        let mut library = library_with_model_clip();
        library.mark_clean(CLIP_ID);

        library.rebind_mut(CLIP_ID).expect("clip").tracks.clear();

        assert!(library.is_model_clip(CLIP_ID));
        assert!(library.is_dirty(CLIP_ID));
    }

    #[test]
    fn origin_of_an_unknown_clip_is_not_recorded() {
        let mut library = ClipLibrary::new();

        let load = library.begin_model_load(MODEL);
        library.set_origin(CLIP_ID, ClipOrigin::Model(load));

        assert!(!library.is_model_clip(CLIP_ID));
    }

    #[test]
    fn restore_brings_back_the_clip_with_its_origin() {
        let mut library = library_with_model_clip();
        let removed = library.remove(CLIP_ID).expect("removed clip");

        library.restore(CLIP_ID, removed);

        assert!(library.get(CLIP_ID).is_some());
        assert!(library.is_model_clip(CLIP_ID));
        assert!(library.is_dirty(CLIP_ID));
    }

    #[test]
    fn a_reload_pairs_the_released_ids_with_the_clips_of_the_same_name() {
        let mut library = library_with_model_clip();
        let clip_name = library.get(CLIP_ID).expect("clip").name.clone();
        let reloaded_clip_id = CLIP_ID + 1;

        library.release_model_clips(MODEL);
        let reloaded_clip = EditableAnimationClip::new(reloaded_clip_id, clip_name);
        library.source_clips.insert(
            reloaded_clip_id,
            SourceClip::new(reloaded_clip_id, reloaded_clip),
        );
        library.adopt_clip_of_model(reloaded_clip_id, MODEL);

        assert_eq!(
            library.take_reloaded_model_clips(MODEL),
            vec![(CLIP_ID, Some(reloaded_clip_id))]
        );
        assert!(library.take_reloaded_model_clips(MODEL).is_empty());
    }

    fn adopt_model_clip_named(library: &mut ClipLibrary, clip_id: SourceClipId, name: &str) {
        let clip = EditableAnimationClip::new(clip_id, name.to_string());
        library
            .source_clips
            .insert(clip_id, SourceClip::new(clip_id, clip));
        library.adopt_clip_of_model(clip_id, MODEL);
    }

    #[test]
    fn a_reload_pairs_clips_of_one_name_in_the_order_the_file_brings_them() {
        let mut library = ClipLibrary::new();
        adopt_model_clip_named(&mut library, 5, "Take 001");
        adopt_model_clip_named(&mut library, 6, "Take 001");

        library.release_model_clips(MODEL);
        adopt_model_clip_named(&mut library, 8, "Take 001");
        adopt_model_clip_named(&mut library, 9, "Take 001");

        assert_eq!(
            library.take_reloaded_model_clips(MODEL),
            vec![(5, Some(8)), (6, Some(9))]
        );
    }

    #[test]
    fn the_released_clips_of_a_model_that_cannot_load_again_are_forgotten() {
        let mut library = library_with_model_clip();
        library.release_model_clips(MODEL);

        library.keep_released_clips_of(|owner| owner != MODEL);

        assert!(library.released_model_clips.is_empty());
    }

    #[test]
    fn a_reload_pairs_a_clip_with_its_place_in_the_file_after_an_edit_of_an_earlier_one() {
        let mut library = ClipLibrary::new();
        adopt_model_clip_named(&mut library, 5, "Take 001");
        adopt_model_clip_named(&mut library, 6, "Take 001");
        library.get_mut(5).expect("first take");

        let position_of_second_take = library.same_name_position(6);
        library.release_model_clips(MODEL);
        adopt_model_clip_named(&mut library, 8, "Take 001");
        adopt_model_clip_named(&mut library, 9, "Take 001");

        assert_eq!(position_of_second_take, Some(1));
        assert_eq!(library.take_reloaded_model_clips(MODEL), vec![(6, Some(9))]);
    }

    #[test]
    fn a_clip_the_user_edited_is_not_found_among_the_clips_the_file_brought() {
        let mut library = ClipLibrary::new();
        adopt_model_clip_named(&mut library, 5, "Take 001");
        adopt_model_clip_named(&mut library, 6, "Take 001");

        library.get_mut(5).expect("first take");

        assert_eq!(library.find_model_clip_at(MODEL, "Take 001", 0), None);
        assert_eq!(library.find_model_clip_at(MODEL, "Take 001", 1), Some(6));
    }

    #[test]
    fn a_release_without_clips_keeps_no_record() {
        let mut library = ClipLibrary::new();
        library.begin_model_load(MODEL);

        library.release_model_clips(MODEL);

        assert!(library.released_model_clips.is_empty());
    }

    #[test]
    fn a_release_of_a_model_that_has_not_loaded_since_keeps_the_released_clips() {
        let mut library = library_with_model_clip();
        let clip_name = library.get(CLIP_ID).expect("clip").name.clone();
        library.release_model_clips(MODEL);

        library.release_model_clips(MODEL);
        adopt_model_clip_named(&mut library, CLIP_ID + 1, &clip_name);

        assert_eq!(
            library.take_reloaded_model_clips(MODEL),
            vec![(CLIP_ID, Some(CLIP_ID + 1))]
        );
    }
}
