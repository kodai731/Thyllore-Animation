---
paths:
  - "src/ecs/systems/model_load_systems/**"
  - "src/app/scene_rebuild.rs"
  - "src/app/init/startup_scene.rs"
  - "src/ecs/systems/world/startup_scene.rs"
  - "crates/thyllore-importer-core/**"
---

# Model Loading

- Importers (glTF / FBX / PNG) live in `crates/thyllore-importer-core` and return pure model-core + anim-core
  types; the engine uses them as `thyllore_importer_core::`.
- The FBX scene data both the importer and the exporter use (`FbxModel`, `FbxData`, `BoneNode`, ...) lives in
  `crates/thyllore-file-format-core`; `thyllore-exporter-core` depends on that crate and names
  `thyllore-importer-core` only in tests, never the other way round.
- A model is a scene entity: `ModelSource { path }` (`src/ecs/component/model/source.rs`, `scene_owner!`, type
  key `model_source`) names the file, and the model's mesh entities are that entity's children. The path is
  relative to the scene's assets directory (`SceneState::assets_dir`: two levels above the scene file, `assets`
  without a scene) or absolute when the file lies outside it. A scene file outside a `scenes` directory has no
  assets tree (`SceneState::assets_tree`), so a model added to it is always stored absolute. `scene_assets_dir`
  (`src/scene/scene_io.rs`) is the one definition of that directory for models and clip files. A generated mesh
  has no `ModelSource`; its entity carries `GeneratedGlb` (the bytes it was built from) and is not persisted.
- A scene holds any number of models. Everything a load brings belongs to its model entity: the mesh and
  bone entities are its descendants, `ImportedModel` (`src/ecs/component/model/imported.rs`: nodes, the ids of
  its skeletons, what the importer reported) and `ImportedFbx` are its components, and its clips are owned
  through `ClipLibrary` (`begin_model_load` / `adopt_model_clip` / `model_clip_owner`). `SkeletonId` is unique
  in the scene: `ModelLoadResult::assign_skeleton_ids` takes the ids from `AssetStorage::allocate_skeleton_id`
  before anything is registered. State that is per model is a component of the model entity or a map keyed by
  it (`ModelHumanoidRig`, `ConstraintSet`, `SpringBoneState.simulations`, `SpringBake`, `AvatarSetupState`,
  `ModelExpressionLibrary`, `MaterialTextureState`), never one resource for "the model".
- Whether a model is loaded is computed, never stored: a `ModelSource` entity without `Children` is not loaded,
  so nothing may add a child to an unloaded model entity.
  `request_pending_model_loads` (`src/ecs/systems/model_load_systems/source.rs`, a `dispatch_prep_hook!`) pushes
  one `SceneLoadCommand::LoadModel { entity }` for every model that waits, so startup and runtime loads share
  one path and the order of the loads carries no meaning. `App` asks again before it starts a load
  (`confirm_model_load_request`, `src/app/command.rs`): a request whose model loaded or left since it was
  queued is logged and does nothing.
  To load a model, spawn the entity with `spawn_model_source`; never push the command or call the loader.
- `ModelLoadMark` (`src/ecs/component/model/load_mark.rs`, not persisted) holds what `Children` cannot say:
  `Added` (`spawn_model_source`: the user added the model to the open scene; the entity is spawned
  unrecorded and the edit scope of its load takes it in, `World::adopt_into_edit_scope`, so a load that
  succeeds is one entry with everything the load wrote outside the model, such as the user clips it bound
  to the model's bones), `ReloadRequested`
  (`request_model_reload`: the file is read again while the entity keeps its meshes) and `Failed`. The loader
  removes the mark when it starts (`begin_model_load`).
- `SceneLoadCommand::LoadModel { entity }` (`src/app/command.rs`) runs `load_scene_model` (`scene_model.rs`)
  through `App::rebuild_scene` (`src/app/scene_rebuild.rs`). The loader reads the file, takes what an
  earlier load gave the entity out of the scene into the reload's history entry
  (`detach.rs::detach_model_contents`: descendants, the GPU meshes and their `MeshAsset`s, skeletons, the
  model's clips, the components a load attached), uploads the meshes and attaches
  them with the animation (`replace.rs::attach_loaded_model`), runs `ModelLoadHooks`
  (`src/hooks/model_load.rs`) without naming a domain, and rebuilds the acceleration structures. The load
  runs inside the edit scope of its command with the journal capturing (`LoadRecord`: `Addition`, `Reload`;
  the first load of a model the scene names is `Unrecorded` and runs without history), so the scope's
  entry holds what the loader and every hook wrote. A rebuild that fails is a failed load: the scope is
  taken back (`roll_back_edit_scope`) and the structures are rebuilt again for the scene that leaves. The world is
  never reset: every other entity, the other models included, keeps its id and its contents. The only
  replacement is the reload of the same entity.
- An entity that leaves the scene is detached, not released: the undo history holds what it owned until
  the entry leaves the history, and only then are its GPU meshes, skeletons and clips freed. The mesh index
  of a detached mesh stays reserved; one freed for good is reused by the next upload, and code that walks
  `graphics.meshes` by index skips both kinds of empty slot. Only a failed load releases contents directly
  (`fail_model_load`), since no entry holds them.
- A failed load touches only its own model (`fail_model_load`): a model the user added (`Added`: drop, open
  button, batch `load_model=`) loses its entity, a model the scene file names keeps its `ModelSource` entity
  marked `ModelLoadMark::Failed`, so it is not requested again and saving the scene still names it. The error
  goes to the message log, and the undo and redo stacks stay as they were. A file without meshes is refused the same way. A failed reload leaves the model
  with the contents of the last load: one that fails before they are detached (the device cannot be
  waited for) releases nothing, and one that fails after (the upload, the rebuild) takes them back with
  its edit scope. A failed load releases only what it attached (`replace_model_contents`).
- A generated mesh (`SceneLoadCommand::LoadModelFromMemory`, `load_generated_mesh`) replaces the entities
  that carry `GeneratedGlb` and the model the command names (`replaced_model`: the model an auto-rig result
  was made from) and stands where that model stood (its `Transform`); every other file model stays. The
  replaced entities are detached like a removal (`apply_entity_tree_removal`) in the same edit scope as the
  addition and before the generated model loads, so a user clip only they played is free for it (kept as its
  clip, bound to its bones), and one undo takes the generated model out and puts them back. Bytes that do
  not parse change nothing. The removal and the generated model are written into the edit scope of the
  command; an upload or a rebuild that fails takes the scope back (`roll_back_edit_scope`), which puts the
  replaced entities back, leaves no generated entity and records nothing.
- The model clip a model plays is saved with its entity: `ModelClipRequest { clip_name }`
  (`src/ecs/component/model/clip_request.rs`, type key `model_clip`, `clip_request.rs`). A load schedules the
  clip of that name among the clips its file brought, and a reload asks for the clip the model was playing
  (`request_played_model_clip`). A model whose file brings no clip takes over a user clip no other entity
  plays, never a clip another model brought. There is no scene-wide clip request.
- The clip schedule of an entity is saved with it: `ClipScheduleRecord` (`src/ecs/component/animation/clip_schedule_record.rs`,
  type key `clip_schedule`, `src/ecs/systems/scheduled_clip_systems.rs`) holds every instance (track, times,
  blend mode, extrapolation) and the groups. An instance names its clip by file or name, or as a clip the
  entity's own model file brings (`brought_by_model`). A record that names model clips stays on the entity
  until the load registered them (`resolve_requested_clip_schedule`), and a reload keeps the layout the same
  way (`request_played_clip_schedule`, which leaves a record that still waits as it is); the record of a reload or of a removal
  (`ScheduleRecordReader::OpenScene`) also holds the id of each clip the entity's own file did not bring
  (`ScheduledClipRef::library_clip`, never saved), so user clips of one name stay apart and a clip another
  model brought stays scheduled; a scene file (`ScheduleRecordReader::SceneFile`) leaves the clip of another
  model out, also from a record that still waits. Clips of one name the model's file brings are told apart by
  their order in the file (`ScheduledClipRef::same_name_position`). The library notes that order when the load
  adopts the clips (`ClipLibrary::same_name_position`), so an edit of an earlier clip of the name moves no
  other. An instance whose clip is missing is left
  out. The older key `clip`
  (one clip from the start) is still read and never written.
- Selecting a clip (`TimelineEvent::SelectClip`) schedules it on one model: the model whose file brought the
  clip (`ClipLibrary::model_clip_owner`), otherwise the active model. Without either, no schedule changes.
  A selection that changes a schedule is an edit, and like every edit its entry holds the clip the timeline
  showed before and after it (`ShownClip`, `ecs-architecture.md` "Undo History"); a selection that changes no
  schedule only changes the view and records nothing.
- A spring bake names the clip it was made from as `SpringBakeSource`. A reload gives the model's clips new
  ids, so `release_spring_bake_source` keeps a released source by name and the `spring_bake` model load hook
  binds it to the reloaded clip of that name; a bake whose source does not come back is discarded
  (`src/ecs/systems/spring_bone_bake_systems.rs`).
- A baked clip belongs to the model that baked it (its tracks hold that model's bone ids). A model that
  leaves the scene takes the clip of an untouched bake with it (`detach_untouched_bake_clips`); one the
  user edited or saved to a clip file stays as a user clip. Which of the two it is, is the clip's origin in
  `ClipLibrary` (`ClipOrigin::Bake` until `get_mut` hands the clip out, given back by undo of an edit), never
  a flag an edit path sets. The file of a clip is not in the clip: `ClipLibrary` holds it beside the clips
  (`ClipFile`: `Read` from a load, `SavedByUser` from a save; `clip_file`, `bind_read_file`,
  `bind_saved_file`), no revision holds it, and a save is not an edit, so it leaves no entry and keeps the
  redo stack. A save from the clip browser or of the scene binds the file for a bake clip as for a model
  clip: a clip with a file of its own is the user's, and stays the user's across an undo (`set_origin`
  leaves a clip saved by the user alone). The name of a clip is not in the clip either: it is
  `SourceClip::name`, given when the clip is registered, and a clip with a file is named after the file
  (`clip_name_of_file`, applied by a load and by `bind_saved_file`); a clip file holds no name and no
  revision holds one, so an undo never changes it. A
  change that is not an edit (binding tracks to a rig or a changed skeleton) uses `rebind_mut`, and an edit
  that may change nothing uses `edit_clip`, which gives the origin back.
- A solo preview poses the clip's own model (`find_clip_model`: the model whose file brought the clip or that
  baked it), otherwise the model the selection names (`find_preview_owner`); it never poses the selected model
  with a clip of another model.
- A clip's playable asset is `clip_to_animation` of its editable clip and nothing else writes it: an edit
  marks the clip dirty (`ClipLibrary::get_mut`, or `rebind_mut` when the origin must stay) and
  `clip_library_sync_playable_assets` rewrites the asset in the timeline phase. On a humanoid model that
  asset holds role tracks in the standard space, so it is never sampled as a bone pose: whoever needs the
  pose of a model at a time asks `evaluate_clip_pose_at` (the layers of the playback, baked onto the model's
  bones), as the onion skin ghosts do.
- Where a model stands is saved with its entity: the `Transform` of the model entity, type key `transform`
  (`placement.rs`).
- A scale bake is state of the model entity, not only an edit of what is loaded: `ModelLengthScale { factor }`
  (`src/ecs/component/model/length_scale.rs`, type key `model_length_scale`, `length_scale.rs`) holds the
  factor the model's lengths differ by from its file, `apply_model_scale` and its undo / redo multiply it, and
  every load bakes it into what the file brought (`bake_held_length_scale` → `scale_loaded_model_lengths`,
  after the model load hooks). A clip that stays across a reload (a spring bake, a model clip the user edited)
  already holds the factor, so the load scales only the clips it brought.
- A reload gives the model's clips, skeletons and mesh entities new ids, and it is one entry of the undo
  history (`reload.rs`). `detach_replaced_contents` takes the contents of the last load out of the scene as
  one entry (`ModelContents`) and tells the journal that this entry holds the model's descendants, the
  components a load attaches (`loaded_component_types`) and the clips its file brings, so the new contents
  are not recorded a second time. Whatever the load writes outside the contents is captured as it is
  written, with no list of it anywhere: the entity selection, the `ClipSchedule` of the entities that stay,
  the model's `ClipScheduleRecord`, `ModelClipRequest` and `SpringBake`, a bake clip the load discards, the
  user clips it binds to the new bones (`ClipLibrary::rebind_mut` is captured and keeps the origin), and
  anything a model load hook writes. Its undo puts the former contents back under the ids they had, so no
  entry of the history is rebound or dropped by a reload. The first load of a model records no reload (a
  model the user added records its addition). A reload that fails takes the scope back, and the model
  holds its former contents with the bake clip and the user clips as the reload found them.
- An undo or redo waits in `HistoryQueue` only while a model load is pending.
- The removal of an entity is the same detach for its whole tree (`apply_entity_tree_removal`,
  `detach_entity_trees`): the entry holds every component of the tree, its GPU meshes with their slots,
  `MeshAsset`s, skeletons, the model's clips and the clip of an untouched bake as `DetachedEntities`, after
  the schedule edits of the entities that stay and played the leaving clips. The undo attaches all of it
  under the same ids in the frame it runs (`attach_entity_trees`); nothing is read from the file again, and
  what the file never held (constraints, spring setup, mesh visibility, unsaved textures, skeleton edits)
  comes back with it. State derived from the tree (spring simulation, baked humanoid clips, hidden triangles,
  heatmap colors) follows it by comparison (`ecs-architecture.md` "Derived state follows its inputs"); only
  the pose cache of the leaving mesh slots is dropped by the detach.
- What an entry keeps alive is its `HeldMemory::held_bytes` (`ecs-architecture.md`, "Held memory"): the sum
  of every field of the entry, so the skeletons, clips and components of detached entities, the value of a
  `ComponentEdit` or a `ResourceEdit`, the clip of a `ClipEdit`, and the snapshot of a `RecordedSkeletonEdit`
  count as CPU memory without the entry naming them. A detached mesh is the
  one hand-written measure (`DetachedMesh`): its vertex and index buffers, its skinning streams and palettes
  and its texture image count as device memory. The history measures an entry when it is pushed and after
  each swap, never per frame.
- A mesh whose rest geometry an edit or an entry rewrote (a length scale) says so itself
  (`MeshBuffer::note_rest_geometry_rewritten`, `owes_vertex_upload`), and `App` uploads every mesh that
  owes its vertices once the commands of the frame are applied (`bring_scene_gpu_state_up_to_date`). The
  mesh carries that through a detach, so nothing lists the uploads that wait.
- Detached contents are released when their entry leaves the history (pushed out by the entry limit or the
  memory budget of `limit_history_memory`, or dropped with the redo stack). Over the budget, the redo entry
  farthest from the present is released first, then the oldest undo entry; the nearest entry of each stack
  stays, and an entry that holds nothing is never released for memory: the entry hands them to
  `EditHistory`, and `App` destroys them after the history commands of the frame
  (`destroy_released_detached_entities`). Nothing else may drop a `DetachedEntities`.
- Save scene writes the open scene's own file (`SceneState::current_scene_path`, the default scene without one):
  a `ModelSource` path is relative to that scene's assets directory.
- The model the editor works on is derived, not stored (`find_active_model_entity`, `source.rs`): the model the
  active selection belongs to, otherwise the only loaded model, otherwise none. With several models and no
  selection there is no active model: the bone gizmo has no skeleton to show and the model panels are empty.
  `BoneGizmoData.visible` is the user's choice and only a model load that brings a skeleton turns it on; what is
  drawn is `BoneGizmoData::shows_skeleton`, so a change of selection never changes the choice.
  The bone ids of a clip are those of the model that brought it, otherwise of the entity that plays it
  (`find_clip_scheduler`): a rig sync rebinds a user clip only when no other entity plays it, and a scale bake
  takes the humanoid bones of each clip from that model's rig.
  The rig of a loaded model is built by its model load hook (`humanoid_rig`), before the load is recorded, so
  the entry of a reload holds the user clips the rig bound to the new bones; the animation phase's
  `sync_humanoid_rig` only covers a rig that was invalidated since.
  `find_active_model_file` / `_component` / `_nodes`, `find_active_skeleton` and `find_active_model_rig` read
  through it; sidecars, the expression library, the texture remap and exports key on that model's file. Code
  that must cover every model iterates `loaded_model_entities`, never "the first" model or skeleton.
- What does not need `World` or Vulkan lives in the crates: the mesh texture choice
  (`thyllore_importer_core::resolve_mesh_texture`), the clip kept across a load
  (`thyllore_anim_core::editable::select_kept_clip_id`) and the animation type
  (`classify_imported_animation`). Whether the selected clip is the user's own is a `ClipLibrary` method
  (`is_user_clip_selected`, `src/ecs/resource/editor/clip_library.rs`).
- The engine starts from a scene, not from a model: `load_startup_scene` (`src/app/init/startup_scene.rs`) reads
  `--batch-scene <path>` or `assets/scenes/default.scene.ron`, and `apply_startup_scene`
  (`src/ecs/systems/world/startup_scene.rs`) restores its resources and entities. Neither it, `src/scene/` nor
  `src/app/init/` knows what a model is: the scene's `model_source` entity is restored like any other owner and
  the first dispatch requests its load. There is no hard-coded model path; to change the default model, edit
  the scene file, not the code.
- Scene files are version 10 (`SCENE_FORMAT_VERSION`). A version 9 file is rejected and there is no migration
  script: `assets/scenes/` is not tracked by git and no scene had to be kept.
  A tool that writes a scene for a model uses `render_model_scene` (`tools/engine_harness.py`).
- Sample models live under `assets/models/<name>/`; textures are resolved relative to the model file
  (`thyllore-importer-core` `texture/search.rs`, `texture/resolve.rs`).
- At runtime the UI sends `CameraEvent::LoadModel { path }`, whose apply calls `spawn_model_source`; the load
  follows on the next dispatch through `SceneLoadQueue`, applied by `App` in `src/app/command.rs`.
