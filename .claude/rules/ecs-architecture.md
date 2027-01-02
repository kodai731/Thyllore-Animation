---
paths:
  - "src/**"
  - "crates/**"
---

# ECS Architecture

**IMPORTANT:** MUST follow these architecture rules when adding files, code, or planning new features.

This project uses an Entity-Component-System (ECS) architecture. The design follows these principles:

## Design Philosophy

1. **Data-Behavior Separation**: Data structures hold only data; all behavior is implemented as system functions
2. **Composition over Inheritance**: Build complex objects by combining simple components
3. **Single Responsibility**: Each component/system has one clear purpose
4. **Components/Systems Directory Separation**: Within a feature domain, data types and logic are separated
   into `components/` and `systems/` subdirectories (inspired by Unity DOTS and Flecs module patterns)
5. **Small, Atomic Components**: Prefer multiple small components over one large component.
   Components that are always accessed together may share a struct, but data accessed by different systems
   should be in separate components (Flecs design principle: reduces cache misses and unnecessary data loading)
6. **Module Independence**: Feature modules depend on shared component types, not on each other's system
   functions. Inter-module communication happens through components, resources, and events — never through
   direct system-to-system calls across module boundaries (Flecs module design). Shared infrastructure
   (`src/scene/`, `src/hooks/`, `src/app/`, `world.rs`) never names a feature: it consumes registries the
   features subscribe to and reflection the feature's declaration generates (`SceneComponent::TYPE_KEY`,
   `ScalarChannelDomain`, `UiParam`), see `hierarchy.md` "Feature isolation"

## Directory Structure

### Core ECS Layer (`src/ecs/`)

```
src/ecs/
├── component/           # Component definitions (data attached to entities)
├── resource/            # Global dynamic state (changes per frame), one file per resource
├── systems/             # System functions (behavior/logic), one file per domain
│   ├── phases/          # Phase coordinators (execution order); event dispatchers are in phases/event_dispatch/
│   ├── world/           # Engine lifecycle systems (batch run schedule / capture record / report)
│   ├── flame/, water/, wind/  # One directory per effect (spawn, time, preset, object_pick, passes, ...)
│   ├── animation/       # Animation pipeline (collect, evaluate, apply, post_process)
│   ├── curve_copilot/   # ML curve suggestion systems
│   └── world/frame.rs   # run_frame: the phase sequence (FRAME_SCHEDULE)
├── events/              # UiCommand / UiCommandQueue, DialogRequest
├── query/               # Query builder, filters, tuple fetch
├── storage/             # Sparse set component storage
├── registry/            # Component registry (type info)
├── context.rs           # EcsContext: World + assets + per-frame inputs for phases
├── frame_context.rs     # FrameContext: EcsContext + GPU resources (what run_frame takes)
├── effect_context.rs    # EffectContext: what the effect hooks take
├── pass_context.rs      # PassContext: what every RenderPassNode method takes
├── world.rs             # World container for entities and resources
└── mod.rs
```

Component and resource types that an effect exposes as parameters (flame, water, wind, lightning) are declared
once in `crates/thyllore-effect-core` via struct field attributes (`#[derive(thyllore_scene_core::SceneFields)]`, the
proc-macro nested at `crates/thyllore-scene-core/derive/` and re-exported by scene-core, usable by any scene component); `src/ecs/component/`
only wraps them. The effect struct carries `#[scene(key, tag, tags, snapshot, scalars, ui, overwrite, owner?, group?)]`,
a sub-struct carries `#[params(tag, owner?, group?)]`, and a field carries one of `#[persist(owner?, as?, with?,
curve?, debug_range?, renamed_from?, ui(...)?)]`, `#[runtime(ui(...)?)]` or `#[nested]` (`#[nested(runtime)]` for a sub-struct without persisted
fields). The tooltip is the field's `///` doc comment, the label is the title-cased public name, and a `[f32; 3]` with
`ui(...)` is a `Color` unless `kind = Absorption` / `Offset` says otherwise; no generated JSON is checked in. The scene form is nested by struct; the public parameter
name is the underscore-joined path (`noise.amplitude` → `noise_amplitude`) and is the one string used by
`ScalarChannel.cli_name`, the batch CLI, MCP and the Blender property identifier. `#[scene(key = ...)]` makes the
component a `thyllore_scene_core::SceneComponent` (type key + persisted field list), which is all the scene format
needs: it never names the effect (see `hierarchy.md`, "Feature isolation").

### Domain ECS Modules

Feature-specific domains that have their own data/logic separation follow the `components/` and `systems/`
pattern within their module directory. The editable animation domain lives in the pure crate
`crates/thyllore-anim-core`; it has no ECS dependency.

```
crates/thyllore-anim-core/src/editable/
├── components/          # Data types (structs, enums, type aliases)
│   ├── keyframe.rs      # EditableKeyframe, BezierHandle, TangentType, etc.
│   ├── curve.rs         # PropertyCurve, PropertyType (data + accessors only)
│   ├── track.rs         # BoneTrack (data + accessors only)
│   ├── clip.rs          # EditableAnimationClip (data + accessors only)
│   ├── clip_file.rs     # Clip file record
│   ├── blend.rs         # BlendMode, EaseType
│   ├── extrapolation.rs # Extrapolation (what a clip instance poses outside its range)
│   ├── clip_instance.rs # ClipInstance
│   ├── clip_group.rs    # ClipGroup, ClipGroupId
│   ├── source_clip.rs   # SourceClip
│   ├── keyframe_copy.rs # Clipboard record
│   ├── snap_settings.rs # Snap settings
│   ├── mirror.rs        # MirrorAxis, MirrorMapping (data types only)
│   └── mod.rs
│
├── systems/             # Logic and operations (pure functions)
│   ├── curve_ops.rs     # curve_sample, curve_add_keyframe, curve_set_key, curve_sort_keyframes
│   ├── clip_ops.rs      # clip-level edits
│   ├── tangent.rs       # sample_bezier, apply_auto_tangent, apply_tangent_by_type
│   ├── clip_convert.rs  # from_animation_clip, to_animation_clip
│   ├── bake.rs          # bake constraints / spring bones into keyframes
│   ├── mirror.rs        # build_mirror_mapping, mirror_keyframes
│   ├── snap.rs          # snap_time, compute_snap_threshold_time
│   └── mod.rs
│
└── mod.rs
```

The same split is used by `crates/thyllore-effect-core` (`flame/`, `water/`, `wind/`: `effect/` data,
`analytic/` pure math, `gpu/` UBO structs, `presets.rs`, `settings.rs`).

### What Goes in `components/`

- Struct and enum definitions (data types)
- `new()`, `Default`, `Clone`, `Serialize`/`Deserialize` derives
- Simple accessors: `get_*()`, `set_*()`, field access helpers
- Computed properties that read but do not mutate (e.g., `effective_duration()`, `is_empty()`)
- Collection helpers on owned data (e.g., `contains_instance()`, `add_instance()` for Vec operations)

### What Goes in `systems/`

- Pure functions that compute, transform, or sample data (e.g., `curve_sample`, `sample_bezier`)
- Functions that mutate state across multiple data structures (e.g., `recalculate_tangent_at`)
- Format conversion functions (e.g., `from_animation_clip`, `to_animation_clip`)
- I/O operations (e.g., `save_to_file`, `load_from_file`)
- Functions that coordinate operations across multiple components

## Core Concepts

### Components

Data-only structs attached to entities. Located in `ecs/component/`.

### Resources

Global state that changes per frame. Located in `ecs/resource/`. **Only use for dynamic data.**

A resource that belongs in the scene file declares its persisted fields with `declare_scene_format!`
(runtime-only fields stay out of the table) and registers with `scene_resource!(Type)` in its own file;
`src/scene/` never mirrors it (see `hierarchy.md`, "Feature isolation"). A new resource's default value
registration is done by writing `crate::startup_resource!(T, Editor)` etc. next to the type definition,
without editing `src/app/init/`.

A resource holds what exists once in the scene. State that exists once per model (imported data, humanoid
rig, avatar setup, expression library, material texture slots) is a component of the model entity, and a
system reaches the one the editor works on through `find_active_model_entity` (`model-loading.md`).

Resources correspond to **singleton components** in other ECS frameworks:
- Flecs: singletons (component added to its own entity)
- Unity DOTS: singleton components (`GetSingleton<T>()`)
- EnTT: context variables (`registry.ctx()`)

### Systems

Pure functions that operate on components and resources. Located in `ecs/systems/`.

```rust
pub fn camera_rotate(camera: &mut Camera, delta: Vector2<f32>);
pub fn animation_update(playback: &mut AnimationPlayback, registry: &mut AnimationRegistry, dt: f32);
```

### Spawning

There is no `bundle/` directory. Entities are spawned by a `spawn_*` system in the owning domain
(`src/ecs/systems/flame/spawn.rs`, `water/spawn.rs`, `mesh_systems.rs`, ...) which inserts the component set.

## Phase Pipeline

`FRAME_SCHEDULE` (`src/ecs/systems/world/frame.rs`) is the one list of phases. `App::drive_frame`
(`src/app/frame.rs`, called from `src/platform/events/frame.rs` once the imgui frame is built) runs it:
EventDispatch first, then `begin_frame`, the update phases through `run_frame()`, the render, and Last
once the image is presented. The slots are:

```
EventDispatch → run_event_dispatch_phase()   # DispatchPrepHooks (worker polls), UI commands → World; dialog requests; apply commands
First         → run_first_phase()            # FrameClock.frame += 1, batch schedule
Input         → run_input_phase()            # Input handling, gizmo interaction
View          → run_view_phase_ecs()         # Camera, light gizmo, billboard
Timeline      → run_timeline_phase()         # Timeline / clip schedule advance, motion path sync
Animation     → run_animation_phase_ecs()    # Animation evaluation, blending; the pose is written to the bone entities' Transform
TransformPropagate → run_transform_propagate_phase()  # Transform -> GlobalTransform, bones included
Skinning      → run_skinning_phase()         # Skin palette from the bones' GlobalTransform, vertex upload staging
OnionSkin     → run_onion_skin_phase()       # Ghost frame generation
RenderPrep    → run_render_prep_phase()      # Uniforms, gizmo meshes, frame prep hooks, TLAS refresh
                (App::render: record, submit, present)
Last          → run_last_phase()             # Requested BatchCapture readbacks + scheduled screenshot
```

`run_frame()` runs `update_phases()`, the slots between EventDispatch and Last; `App::drive_frame`
owns the two ends because they need `App` (file dialogs and queued commands before, the presented image
after).

### Phase Design Principles (from Flecs, Unity DOTS, Bevy)

- **Phases are sequential**: Each phase completes before the next begins
- **Systems within a phase may have internal ordering**: Expressed through call sequence in the phase
  coordinator function
- **Animation completes before Transform propagation**: Standard in all major engines
  (Bevy: `.before(TransformSystems::Propagate)`, Unity DOTS: animation in SimulationSystemGroup
  before TransformSystemGroup). Animation writes the bone entities' `Transform`, propagation derives their
  `GlobalTransform`, and the Skinning phase builds each skin palette from them in model space
  (`inverse(model GlobalTransform) × bone GlobalTransform × inverse bind`).
- **UI events are applied before the update, outputs to the platform after it**: the UI is immediate
  mode, so the events it recorded are dispatched into `World` at the start of the frame and the update
  sees them the same frame (Bevy: input and `bevy_egui` input in `PreUpdate`, Unreal: the message pump
  routes Slate input before `UWorld::Tick`). The file dialogs the engine asks of the platform are
  `DialogRequest`s that `src/platform/events/file_dialog.rs` drains right after the dispatch; what `App` must do is pushed to a command queue and applied by `App` before
  `begin_frame`; readbacks of the finished image are Last (Bevy `PostUpdate` egui output, Unreal
  `ProcessLocalPlayerSlateOperations` after the world tick)
- **Commands are queued by stage, not returned**: a dispatcher or system pushes to the `CommandQueue<C>`
  resource of its command type (`src/ecs/resource/app/command.rs`) and never returns commands to its
  caller. One queue exists per stage whose order is required, and `App` drains them in that order
  (`src/app/command.rs::apply_queued_commands`): `EntityRemovalQueue` (ids of the scene before any load)
  → `SceneLoadQueue` (model loads, spawns) → `AssetEditQueue` (edits of the loaded model's assets) →
  `HistoryQueue` (undo and redo, after every edit of the frame) →
  `OutputQueue` (screenshots, dumps, saves, exports, which only read). Between the history and the outputs
  `App` brings the device state that follows the scene up to date (`rewrite_stale_hidden_masks`,
  `bring_scene_gpu_state_up_to_date`), with no queue: nothing asks for it. Inside a queue the order is
  unspecified; a command that needs a new ordering guarantee gets a new queue, not a position in a list

### Adding New Phases

Add a new variant to `FramePhase`, place it in `FRAME_SCHEDULE`, and create its coordinator in
`phases/<name>_phase.rs`.

## Query Pattern

Use query functions instead of storing entity IDs:

```rust
pub fn query_grid(world: &World) -> Option<Entity>;
pub fn query_selectable_entities(world: &World) -> Vec<Entity>;
```

For frequently called queries, consider caching results in a resource to avoid repeated iteration
(analogous to Flecs cached queries vs uncached queries).

## RefCell-Based Interior Mutability

```rust
let camera = app.resource::<Camera>();           // ResRef<Camera> (immutable)
let mut camera = app.resource_mut::<Camera>();   // ResMut<Camera> (mutable)
```

## Adding New Scene Objects

1. Define components in `ecs/component/` (effect parameters: declare them in `thyllore-effect-core`)
2. Add a marker component for queries
3. Implement system functions in `ecs/systems/<domain>/`
4. Add a `spawn_*` system (a thin wrapper over `hooks::scene::spawn_scene_owner`) and call it from the
   event dispatcher or initialization; runtime-only companions (baked data, accumulators) are inserted by
   the domain's per-frame system when missing, so a loaded entity and a spawned one converge
5. Persist it: give the effect parameter component `#[scene(key = ...)]` (resource: `declare_scene_format!`) and write
   `scene_owner!(C { icon, placement, prepare_loaded? })` in its `ecs/component/` file; provenance
   components (applied preset / style) implement `SceneComponent` and write `scene_attachment!(P)`.
   Registration happens at link time; neither `src/scene/` nor `subscription.rs` is edited. For an
   animatable scalar, add `curve` to the field's `#[persist(...)]` (effect-core); nothing in `src/`
   changes and no number is assigned (see `ui.md`).

## Adding New Domain Features

When a feature domain has enough data types and logic to warrant separation:

1. Create `<domain>/components/` for data types
2. Create `<domain>/systems/` for logic functions
3. Keep `<domain>/mod.rs` for re-exports only
4. Data types must not depend on system functions
5. System functions import and operate on data types

## Layer Boundary Rules

**IMPORTANT:** ECS business logic MUST live inside `src/ecs/systems/`. Code outside `src/ecs/` (especially
`src/platform/`, `src/app/`) must NOT contain ECS domain logic.

### Dependency Direction

Following Flecs module design, dependencies flow in one direction:

```
Platform Layer (src/platform/, src/app/)
    │  reads resources, sends events, calls phase entry points
    ▼
ECS Systems Layer (src/ecs/systems/)
    │  calls pure domain functions, operates on components/resources
    ▼
Domain Layer (crates/thyllore-anim-core, thyllore-effect-core, thyllore-model-core, ...)
    │  pure data types and pure functions, no World dependency
    ▼
Core Types (src/ecs/component/, src/ecs/resource/)
    data definitions only
```

**Allowed in platform layer** (`src/platform/`):
- Reading resources for UI display (immutable access)
- Sending UI commands with `World::send_command` and dialog requests with `send_dialog_request`
- Calling a single ECS dispatch entry point (e.g., `run_event_dispatch_phase`)
- Platform-specific I/O (file dialogs, window management, imgui orchestration)
- Converting file dialog results into commands and pushing them to their `CommandQueue` (applied by `App`,
  never by the platform layer)

**NOT allowed in platform layer**:
- Directly calling multiple ECS system functions to process events
- Match-dispatching UI command variants to mutate `World`/`AssetStorage` (that is the command's `apply`)
- Implementing event handler logic inline
- Using `resource_mut` or `get_component_mut` for business logic mutations

### Domain Layer Independence

Domain crates (`crates/thyllore-anim-core`, `thyllore-effect-core`, ...) must be **pure** — no dependency on
`World`, `Entity`, `AssetStorage`, or `GraphicsResources`. This enables:
- Unit testing without ECS infrastructure
- Reuse across different ECS contexts
- Clear separation between "what the data is" and "how the engine uses it"

## Event System

UI input follows a **record-then-apply** pattern (similar to Unity DOTS EntityCommandBuffer and Flecs
deferred events):

1. **Platform layer** sends commands with `World::send_command(command)` (immutable World access only)
2. **Event dispatch phase** drains the one `UiCommandQueue` and calls `apply` on each command, in send order
3. **Structural changes** (entity creation/destruction) happen only during that apply

A UI command is a per-feature enum that implements `UiCommand` (`src/ecs/events/ui_command.rs`:
`apply(self: Box<Self>, world, assets, graphics)`), declared in the file that applies it
(`src/ecs/systems/phases/event_dispatch/<feature>.rs`; a feature behind a cargo feature keeps the whole file under
`#![cfg(...)]`, see `event_dispatch/ml/`). Adding a UI interaction touches that file (variant + match arm) and the
sending window, nothing else: the phase never names a feature, there is no registration and no stage. Two commands
that must apply in order within one frame are sent in that order (or merged into one command); the queue is FIFO.
File-dialog requests are not commands: the window sends `DialogRequest` (`src/ecs/events/dialog_request.rs`,
`send_dialog_request`) and `src/platform/events/file_dialog.rs` drains them after the phase.

Editor windows are the other half: each file in `src/platform/ui/` registers its window with `ui_window!`
(`src/hooks/ui_window.rs`), reads `LayoutSnapshot` / `ViewportInput` and its own state resource from `World`, and
sends commands. When to use a hook and when a command is decided in `hierarchy.md`, "Hook or command?".

## Undo History

An undo returns the scene to the state before the edit, ids included. Whether a write is recorded is decided
by the type and by when it is written, never by the code that edits.

- Every component and resource type derives `thyllore_history_core::Recorded` (`Clone + PartialEq`) or
  `Unrecorded` with its reason: `view` (viewpoint, selection, panels, playback position), `derived` (rebuilt
  from other state), `transient` (queues, requests, worker state), `asset` (a container whose contents are
  recorded one by one, such as `ClipLibrary`). A type with neither cannot be a component or a resource.
- The storage captures the value of a `Recorded` type before its first write inside an edit scope
  (`src/ecs/edit_journal.rs`), and the scope closes into one history entry holding only what changed. A scope
  is one `UiCommand::apply`, the Input phase, one command of an `App` command stage or one dispatch prep hook
  (`src/ecs/systems/edit_scope.rs`); a command or system never opens one and never calls a record function.
  That a component or a resource is absent is a value too: adding or removing one inside a scope is undone
  and redone like any other write (`ComponentEdit` and `ResourceEdit` hold `None` for the absent side).
- The phases whose writes are edits are declared by `FramePhase::writes`. A write of a simulation phase is
  not recorded, so an edit never happens there. A debug build runs every simulation phase under a journal
  that records nothing and warns once for each `Recorded` type, component or resource, the phase changed
  (`report_simulation_writes`, `src/ecs/systems/world/simulation_write_check.rs`). A simulation system that
  writes a `Recorded` value by design wraps that write in `without_history`: the pose of the bone entities
  (`run_animation_phase_ecs`), the time, placement and keyed scalars of an effect (`advance_effect_time`),
  the pose the curves and the aim give a camera entity (`advance_camera_rig`), a
  companion or a sidecar a per-frame system gives an entity that has none (`ensure_flame_runtime_components`,
  `sync_avatar_setup`). There is no list of exempt types. Edits a batch run asks for
  (`PendingBatchAnimEdits`) are applied by a dispatch prep hook (`batch_anim_edits`), never by the Timeline
  phase.
- An edit whose other side is more than a value (entities that leave with their GPU meshes, a skeleton edit
  with its `BoneRemap`) builds its own `HistoryEntry` and hands it over with
  `note_edit`. An entry has one `swap`, which is both its undo and its redo.
- Deleting a clip is a write like any other (`delete_library_clip`): the clip leaves the library, the
  schedules that played it, its pose (`PoseLibrary`) and its spring bakes are edited, and the model left
  without a clip takes a successor, all inside the scope of the command. The scope's entry holds every one
  of those values, so its redo puts back what the deletion left and never runs the deletion again.
- `without_history` is the only way around the capture: for state another entry of the same scope already
  holds, and for writes that are not the user's (applying an entry, opening a scene, a simulation write).
  A step that runs many domains' code (a model load with its hooks) is never paused as a whole: a domain
  that writes a recorded value there would be missed. The entry that holds part of what such a step
  writes says so to the journal instead (`World::hold_contents_in_entry`: the descendants of an entity and
  its components of the given types; `World::adopt_into_edit_scope`: an entity an earlier scope spawned
  unrecorded joins the scene in this one), and everything else the step writes is captured.
- A command that fails after it wrote leaves its writes as an entry the user can undo. Only a command
  whose contract is that a failure changes nothing takes them back (`roll_back_edit_scope`: the scope's
  entry is swapped once and released, both stacks stay as they were); today that is a model load.
- A scope that leaves an entry also holds the clip the timeline showed when it opened and when it closed
  (`ShownClip`, added by `close_edit_scope`), so an undo and a redo show the clip of their side; the clip on
  display stays view state, and a scope that only changes it leaves no entry. An edit never notes it.
- The scopes of one pointer gesture that wrote the same values stay one entry (`EditGesture`); a widget or a
  gizmo does nothing for it.
- What the history calls an edit is the `EditLabel` of its command: `#[derive(EditLabel)]` reads the name of
  the command struct or of the enum variant as a sentence (`MoveKeyframes` → `Move keyframes`), and
  `#[edit_label("..")]` on the struct or the variant replaces a name that does not say what the edit is.
  `UiCommand` and `AssetEditCommand` require it; there is no table of labels.
- The entry trait, the stack, gesture merging and the memory budget are `crates/thyllore-history-core`, which
  does not know `World`; the entry types that touch the scene are in `src/ecs/resource/editor/history/`.

### Held memory

What the history keeps alive is measured by the types, never by a function an entry writes.

- `HeldMemory::held_bytes` is the memory a value owns outside its own bytes, as CPU and device bytes. It has
  no default: `#[derive(HeldMemory)]` adds up every field of a struct or of the enum variant, and a field of
  a type without `HeldMemory` does not compile. Adding a field therefore counts it or fails the build.
- `HistoryEntry`, `Recorded` and `Component` require it. `#[derive(Recorded)]` generates it; an
  `Unrecorded` component derives `HeldMemory` itself, because a removed entity takes it into the history.
  An `Unrecorded` resource needs nothing: no entry ever holds one.
- A type nested in such a value derives `HeldMemory` in the crate that defines it. Numbers, `glam` values,
  `String`, `Box`, `Option`, tuples, arrays and the std collections are measured by
  `thyllore-history-core` (`held_memory.rs`).
- A field is left out only by its declaration: `#[held(skip = "reason")]` for memory the history does not
  keep alive (a value shared with the scene), `#[held(with = path)]` for a type that cannot implement the
  trait. A hand-written `impl HeldMemory` is for a leaf the derive cannot see into (`DetachedMesh`: device
  buffers; `TakenComponent`: a component behind `dyn Any`, measured when it is taken).

```rust
// Good: the declaration is the whole measure
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct ClipEdit {
    clip_id: SourceClipId,
    other: ClipRevision,
    description: &'static str,
}

// Bad: a sum beside the fields, which the next field is missing from
fn held_bytes(&self) -> HeldBytes {
    HeldBytes { cpu: self.other.clip.heap_bytes() as u64, gpu: 0 }
}
```

### What undo covers

Undo covers the document and nothing else. A new type is classified by the first question below that it
answers with yes; the questions follow what Unreal (transactional objects, their serializable properties),
Unity (serialized properties of scene objects; baked data follows the authoring data) and Blender (the
data-blocks: "only data is stored, not UI changes") put on their undo stacks. The research is
`${DocumentPath}/Rust_Rendering/Design/20261227_undo_history_redesign/comparison.md`.

| # | Question | Derive | Examples |
|---|---|---|---|
| 1 | Is it what the user authored: would work be lost if it vanished, or would a render or an export of the scene differ? | `Recorded` | component values of scene entities, clips and keys, skeleton edits, constraints, spring setup, avatar setup, render settings, a camera entity, the entity selection (`EntitySelection`) |
| 2 | Is it how the user looks at the document or drives the editor? | `Unrecorded(view)` | viewport camera, expansion, scroll and search of a tree, panel layout, the clip or curve on display, playback position and state, tool modes, application preferences |
| 3 | Is it computed from state of question 1? | `Unrecorded(derived)` | `GlobalTransform`, pose caches, simulation state, GPU targets |
| 4 | Is it a message or a job in flight? | `Unrecorded(transient)` | command queues, dialog requests, worker state and responses |
| 5 | Is it a container whose contents answer question 1 one by one? | `Unrecorded(asset)` | `ClipLibrary`, whose clips are captured by its own journal |

- Whether a file stores the value does not decide the class. Authored state no file holds yet (a constraint
  added in the Inspector, avatar setup before its sidecar is written) is question 1. View state the scene file
  stores so that the scene reopens as it was left (the viewport camera, the timeline's displayed clip, the
  panel layout) stays question 2, and registers with the scene through `Persisted`.
- The test between 1 and 2 is the result, not the widget: a value that changes a rendered frame or an
  exported file is authored. A camera entity (`CameraComponent`) is authored; the viewport camera that looks
  at the scene is view.
- What leaves the process is not undone and not recorded: writing, overwriting or deleting a file, an export,
  a screenshot, a request sent to a server. The in-memory edit before it is recorded as usual (Unreal does not
  undo asset creation or deletion either). Whether authored state matches its file is therefore never a
  field of the `Recorded` type: the file's side is its own `Unrecorded(derived)` value and the state is
  compared with it (`SavedMaterialTextures::save_state`), so an undo across a save shows unsaved changes.
- Which entities are selected is recorded although it changes no render: the next edit applies to the selection,
  so undoing an edit without the selection it was made on leaves the user somewhere else (Blender and Unity
  record it for the same reason). It is its own resource, apart from the view state of the window that shows
  it (`HierarchyState`: search, scroll, tab). A removal clears the selection inside its edit scope, so its
  undo selects the entities again.
- `Unrecorded(structure)` is not a class to choose: it marks `Parent` and `Children`, which the entries that
  detach and attach entity trees restore.
- A type that fits two questions takes the earlier one, and a type in doubt is `Recorded`: a step too many
  costs one key press, a step missing loses work.
- The class is stated only by the derive on the type. An edit path never decides it by skipping the record,
  and `without_history` is not a way to make an authored value view state.
- Simulation state that an authored component mirrors is its own `Unrecorded(derived)` component: the
  running time of an effect is `EffectClock` (`advance_effect_time` writes it into the effect's `time` every
  frame), so an undo that puts the effect back does not rewind it. `apply_effect_update` removes the clock,
  which restarts at the time the user's edit holds. A flame's trail is split the same way: `FlameTrail`
  holds what the user sets (enabled, fade time) and `FlameTrailRun` the samples and the time last advanced.
- What a clip poses is never written into the authored value it poses. `MorphWeights` holds the weights the
  user set, and an edit writes only the channels it names (`set_morph_channel_weights`) together with the
  timeline time they were edited at (`MorphClipOverride`); `ShownMorphWeights` is derived from it every frame
  (`pose_morph_weights`): a channel the clip keys shows the clip, except a channel edited at that time while
  the timeline is stopped. The Inspector and the mesh read the shown weights; a key and a captured preset
  derive them when they are taken (`evaluate_shown_morph_weights`), because the frame has not posed an edit
  made earlier in the same frame.
- A camera shot poses the camera entity in the frames after it, through the aim and the keys it adds. Its
  entry therefore holds the `Transform` the shot found (`hold_camera_pose_before_shot`), and the undo puts
  the camera back there, as Unity's undo of an added constraint does. `Transform` itself is not split into
  an authored and a posed value.

### Derived state follows its inputs

State computed from `Recorded` values is never told that an input changed. An edit, an undo, a redo and a load
write the input the same way, and none of them knows what was computed from it; the generic
`ComponentEdit::swap` cannot make the call an edit handler makes.

- A derived value keeps the inputs it was built from and is rebuilt where it is used once they differ:
  `SpringBoneState::simulation_of` compares the `SpringBoneSetup` and the `Skeleton` a simulation started from.
- A derived collection is reconciled with what is needed where it is used: `refresh_baked_humanoid_clips`
  bakes every needed clip that has no bake and drops the bakes of a clip that left the library or of a rig
  that was rebuilt (`allocate_rig_revision` gives every build of a rig a revision no rig had), and
  `SpringBoneState::keep_simulations_of` drops the simulations of the models that no longer simulate.
- Derived state on the device is the same: a mesh holds what was applied to it, next to the buffers, and
  travels with it through a detach. `MeshBuffer::hidden_triangles` is what the index buffer hides, compared
  with `AvatarSetupState::hidden_triangles` once per frame (`find_stale_hidden_masks`);
  `MeshBuffer::weight_colored_bone` is the bone whose weights the vertex colors show, compared with the
  heatmap setting (`update_weight_heatmap`). The vertex buffers follow the rest geometry the same way
  (`MeshBuffer::owes_vertex_upload`), and the box of a procedural primitive is compared with the one the
  acceleration structures were given (`BuiltGpuPrimitives`, advanced only when a frame is submitted).
- A rebuild that can fail is a `DeviceFollowed<Input>` (`thyllore-vulkan-core`
  `resource/device_followed.rs`): it holds the input the device took and the input it refused, `owes`
  asks for a needed input that is neither, and `settle` is the only way to mark an input applied.
  `MeshBuffer::hidden_mask`, the rest revision behind `owes_vertex_upload` and the structures of
  `SceneAcceleration` are the three; a fourth is a field of that type, never a hand-written
  `refused_*` value beside an applied one. The input is what the device is given, compared as a value: a
  request that is an event (an edit left the structures stale) is counted into it
  (`SceneAcceleration::ask`), and the GPU primitives of the scene are part of it as they are. A refusal is
  dropped once the needed input is the applied one again, so returning to the refused input asks the
  device again. A device that cannot be asked (`wait_idle` fails) refuses everything that was owed
  (`refuse`). A refusal is reported once, and a stage that follows a refused one still runs (the
  acceleration structures are rebuilt after a refused vertex upload). Never retry a refused input every
  frame, and never mark an input applied before the device took it.
- Do not add a `reset_*` / `request_*` / `forget_*` call after a write of an input, in an edit handler or in
  a `HistoryEntry::swap`, and do not queue the rebuild either.

## Bones are entities; the skeleton is an asset

- The skeleton's structure (parent links, bind pose, names) is the `Skeleton` asset (`Skeleton.bones`), shared
  by every instance that uses it.
- Each bone of a loaded model is an entity carrying `BoneEntity { skeleton_id, bone_id }`, parented like the
  bones (`src/ecs/systems/bone_entity_systems.rs`, a model load hook). The root bones hang under one
  skeleton root entity per skeleton (`SkeletonBoneTable::root`), a child of the model entity whose `Transform`
  is `Skeleton::root_transform`, so a bone's `GlobalTransform` needs no further factor.
- `SkeletonBones` on the model entity is the one `BoneId` → `Entity` table. `BoneId` stays the persistent id
  (clip tracks, sidecars, import / export); resolve it to the entity through that table, never by name.
- Asset or entity: if editing one copy must change the other, it is an asset; if not, it is an entity.
- The pose of a bone is its entity's `Transform` (local to the parent bone) and nowhere else: the animation
  phase writes it (`write_bone_pose`), propagation derives `GlobalTransform`, and skinning, gizmos and every
  reader take the bone's world transform from there (`bone_world_transforms`, `bone_model_transforms`). An
  edit of the skeleton asset respawns the bone entities (`rebuild_bone_entities`), and each bone id takes the
  entity it had (`SkeletonBoneTable::spare_entities` keeps the entities of bone ids the skeleton lost), so
  the selection and every history entry that names a bone entity names the same bone once the skeleton is
  as it was.
- A user edit of an animation-driven entity is a `PendingTransformEdit` on that entity, never a direct
  `Transform` write: the gizmo and the Inspector go through `write_edited_transform`, evaluation uses the
  pending value in place of the curve sample, setting a key removes the edits of the keyed skeleton and
  starting playback removes all of them. The edit is `Recorded`: an undo takes an un-keyed pose back, the
  removal by a set key is undone with the key, and the removal by playback is an edit of its own
  (`Discard un-keyed poses`), so every entry before it finds the pose it left. A bone that loses its edit
  takes its rest transform until a pose is evaluated for it (`rest_bone_transform`; `PosedByPendingEdit` marks the bones whose `Transform` is their
  edit, so the animation phase rests one whose edit an undo took). A model with a `ClipSchedule` is posed every frame, from its rest
  pose when no layer poses that time. In a frame that evaluates no pose for a skeleton (no `ClipSchedule`),
  the animation phase writes its pending edits to the bones' `Transform`
  (`write_pending_edits_of_unposed_bones`). The meshes of a model are posed from its bone entities every
  frame, whether or not a pose was evaluated for them.
  A pending bone edit is in the lengths of its skeleton: baking a model scale scales its translation
  (`scale_pending_bone_edit_translations`).
  A bone the spring simulation writes is read-only (`TransformEditTarget::ReadOnly`): its edit is dropped and
  the transform gizmo is not shown for it.
- A selected bone is a selected entity: `HierarchyState` holds the one selection and there is no bone selection
  state. Readers that need a `BoneId` derive it (`active_selected_bone`, `selected_bones`); the bone gizmo's
  highlight adds the descendants (`bone_highlight`). Only the clicked bone is selected; deleting it removes its
  subtree through the skeleton edit (`AssetEditCommand::RemoveBones`), never through generic entity removal.
  A selection that is not empty has an active entity: when the active bone leaves with an edit, the lowest
  remaining selected entity becomes active.
  What the user left on a bone entity (selection, expansion, pending edit) is one `CarriedBoneState`, named
  by bone: `rebuild_bone_entities` carries it over to the respawned entities, a skeleton edit that renumbers
  bones calls `renumber_bone_state` for its skeleton first, and a snapshot restore holds it across the rebuild.
- The hierarchy window shows one entity tree through two tabs (`query_hierarchy_tree`): the Entities tab leaves
  out every skeleton root with its bones, the Bones tab starts at the root bones. A bone row is an entity row:
  its expansion is the bone entity's `EditorDisplay.expanded`, part of the `CarriedBoneState`. There is no
  bone row type, bone expansion set or per-entity "hidden" flag.
- Whether the bone gizmo shows a bone is the bone entity's `BoneGizmoVisible`. Render prep derives it every
  frame from the draw mode, the highlight and the spring chain bones (`compute_shown_bones`,
  `write_bone_visibility`); the gizmo meshes, the bone pick and the spring gizmo read it back
  (`displayed_bone_visibility`). There is no per-bone flag list in `BoneGizmoData`. `Visible` stays a user
  value: no system derives it, so a bone entity does not carry one for the gizmo.
- A bone changes parent through the skeleton edit (`AssetEditCommand::ReparentBones`, `Skeleton::reparent_bone`):
  the new parent is a bone of the same skeleton or the skeleton root, the rest pose in skeleton space is kept,
  and the bones are renumbered only when the parent-before-child order needs it (skins and every bone
  reference follow the `BoneRemap`). A move whose rest pose under the new parent would be sheared is refused
  (`SkeletonEditError::ShearedLocalPose`). The keys of the moved bone follow the change of parent frame in every
  clip (`track_change_parent_frame`, which keeps held segments held); a humanoid role bone is keyed in the
  standard space and needs none. Whether the keys can follow is decided before the skeleton is touched
  (`keyed_parent_frame_change`), with the rig's role bones named by their ids before the edit. Its pending
  edit follows the same change (`pending_edit_change_parent_frame`).
  A rotation channel is followed along its keyed motion, so a keyed turn of more than half a revolution keeps
  its direction and count. A snapshot restore (undo, redo, the rollback of a failed edit) takes the pending
  edit of every bone whose parent differs back through `Skeleton::parent_frame_changes_to`.
  The Bones tab sends it from a row drag (`HierarchyEvent::ReparentBone`); dragging a selected bone moves
  every topmost selected bone in one edit, except a selected bone the new parent is or hangs under. A drop
  onto the dragged bone or its own subtree moves nothing.
- A skeleton edit command names its target by `SkeletonId` and `BoneId` (`AssetEditCommand::AddBone`,
  `RemoveBones`, `ReparentBones`, `SetBoneOffset`); bones that leave or move together are one command, so the
  ids are those of the skeleton before the edit. Only the batch command line names bones as text
  (`AssetEditCommand::EditSkeletonByName`), resolved when the edit runs, after the edits queued before it.
  An offset changes no bone id, skin weight or clip, so its entry holds only the rest transforms of the
  moved subtree (`RecordedBoneOffset`) and the steps of one drag merge like any gesture.
  An edit that adds, removes or reparents records the `BoneRemap` of its steps (`SkeletonEdit`); undo passes its inverse and redo the remap itself to `restore_skeleton_snapshot`, so the
  selection, the expansion and the timeline rows stay on the same bones. Each side of the edit also holds
  the `CarriedBoneState` of its skeleton (`SkeletonRevision`): a bone the edit removed gets its selection,
  expansion and pending edit back when the undo returns it (`restore_skeleton_revision`).
- Bone entities and skeleton roots carry `StructureLocked`: their existence and parent mirror the `Skeleton`
  asset. Generic entity code (selection delete, any future entity reparent) checks the marker and never deletes
  or reparents such an entity by itself; it leaves with its owner (deleting the model entity takes the tree)
  or through the asset edit (`RemoveBones`, `ReparentBones`, `rebuild_bone_entities`). An entity that mirrors
  another asset's structure takes the same marker instead of a new check in the generic code.

## Reference Projects

### Tier 1: Industry Standard (Production-Proven)

- **[Unity DOTS (Entities)](https://docs.unity3d.com/Packages/com.unity.entities@1.0/manual/)**
  - Archetype ECS with chunk-based memory layout
  - 3 root SystemGroups: Initialization → Simulation → Presentation
  - `UpdateBefore`/`UpdateAfter` attributes for system ordering within groups
  - EntityCommandBuffer for deferred structural changes (record → playback)
  - Singleton components for global state (equivalent to this project's Resources)
  - Baker/Authoring pattern: separates editor data from runtime ECS data
  - **Primary reference for**: phase ordering, deferred action pattern, directory layout

- **[Unreal Mass Entity](https://dev.epicgames.com/documentation/en-us/unreal-engine/mass-entity-in-unreal-engine)**
  - Plugin-per-feature (MassMovement, MassRepresentation)
  - Fragments (Components) and Processors (Systems) co-located per plugin
  - **Primary reference for**: feature-per-plugin organization

### Tier 2: High-Quality ECS Libraries

- **[Flecs](https://github.com/SanderMertens/flecs)** (C/C++, ~7k stars)
  - Archetype ECS with 8 built-in pipeline phases
  - `DependsOn` relationships for topological sort of phase ordering
  - Module design: components are shared types; systems depend only on components, not other systems
  - Small atomic components recommended (Position + Rotation + Scale, not Transform)
  - Relationship system (ChildOf, IsA) with cleanup traits
  - Observer system with lifecycle events (OnAdd, OnRemove, OnSet)
  - [Design with Flecs](https://www.flecs.dev/flecs/md_docs_2DesignWithFlecs.html) — essential reading
  - **Primary reference for**: module boundary design, phase pipeline, component granularity

- **[EnTT](https://github.com/skypjack/entt)** (C++, ~10k stars)
  - Sparse set ECS (vs archetype): O(1) component add/remove, fast single-component queries
  - Registry as coordinator (not monolithic container)
  - View (flexible, no ownership) vs Group (high-performance, owns component pools)
  - Signal system: on_construct, on_update, on_destroy per component type
  - Context variables for singleton/resource data
  - No prescribed project structure — library, not framework
  - **Primary reference for**: sparse set trade-offs, signal/event patterns, minimal API design

- **[Bevy Engine](https://github.com/bevyengine/bevy)** (Rust, ~44k stars)
  - Archetype ECS with Schedule + SystemSet for execution ordering
  - Feature-per-crate, data and systems co-located within each crate
  - Animation pipeline: 6 chained systems in PostUpdate, before TransformSystems::Propagate
  - Plugin architecture for modular feature registration
  - **Primary reference for**: Rust ECS patterns, animation pipeline phases, system ordering

### Tier 3: Specialized References

- **[Fyrox](https://github.com/FyroxEngine/Fyrox)** (Rust)
  - Scene graph + Generational Arena (Pool), not pure ECS
  - Animation Blending State Machine (ABSM): layers + states + transitions + blend nodes
  - Each layer has its own state machine; all layers blend to final pose
  - Plugin system with hot-reload support
  - **Primary reference for**: animation blending architecture (ABSM, layers)

- **[Hecs](https://github.com/Ralith/hecs)** (Rust, ~1.2k stars)
  - Minimal archetype ECS. Clean, small codebase
  - **Primary reference for**: understanding core ECS internals

### Architecture Comparison

| Feature | This Project | Flecs | Unity DOTS | EnTT | Bevy |
|---------|-------------|-------|------------|------|------|
| Storage | Sparse Set (`src/ecs/storage/`) | Archetype | Archetype (Chunk) | Sparse Set | Archetype |
| Data/Logic Split | Separate dirs | Separate modules | Flat per feature | Free-form | Mixed per crate |
| Organization Unit | Directory | Module | Directory | Free-form | Crate |
| Phase System | Coordinator fns | DependsOn pipeline | SystemGroup hierarchy | User-defined | Schedule + SystemSet |
| Global State | Resource | Singleton | Singleton Component | Context Variable | Resource |
| Events | `UiCommandQueue` (FIFO of `Box<dyn UiCommand>`) | Observer + emit | ECB + SystemGroup | Signal (sigh/sink) | Event\<T\> + EventReader |
| Deferred Changes | `CommandQueue<C>` per stage | Sync point flush | EntityCommandBuffer | - | Commands |

### Key Patterns Adopted from Each

| Pattern | Source | Implementation in This Project |
|---------|--------|-------------------------------|
| components/ + systems/ directory split | Flecs, Unity DOTS | `thyllore-anim-core/src/editable/components/` + `systems/` |
| Phase pipeline with explicit ordering | Flecs, Unity DOTS, Bevy | `phases/` directory with coordinator functions |
| Resources for global state | All (unanimous) | `ecs/resource/` |
| Record-then-dispatch events | Unity DOTS (ECB), Flecs (deferred) | `UiCommandQueue` → `event_dispatch_phase` |
| Module depends on types only, not logic | Flecs | Platform layer reads resources, sends events only |
| Pure domain layer (no World dependency) | Bevy (per-crate), Flecs (module independence) | `thyllore-anim-core` / `thyllore-effect-core` have no ECS dependency |
| Contiguous memory for bulk data | Flecs, Bevy, Unreal | `Vec<Bone>`, `Vec<Keyframe>` for animation data |
| Animation before Transform propagation | Bevy, Unity DOTS | `run_animation_phase_ecs` before `run_transform_propagate_phase`, skinning after it |
