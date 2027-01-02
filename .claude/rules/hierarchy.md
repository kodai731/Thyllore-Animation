---
paths:
  - "src/**"
  - "crates/**"
---

# Directory Hierarchy and File Responsibilities

Update this file whenever the directory layout changes. Before creating a file, decide its home with the
checklist at the end and never leave it in `src/app/` "for now".

## Dependency direction

```
crates/*-core            pure domain + GPU primitives, no ECS (vulkan-core knows Vulkan, nothing knows World)
    ▲
src/ecs/                 World, components, resources, systems, phases (all engine logic lives here)
    ▲
src/app/ , src/platform/ App lifecycle, Vulkan object ownership, frame driver, window / imgui / input
```

Lower layers never import upper ones: a crate never depends on `src/`, and `src/ecs/` never imports
`src/app/`. A system that needs GPU objects receives a context struct that borrows exactly what it uses
(`FrameContext`: device, instance, command pool, `World`, assets, graphics resources, raytracing data, frame
slot; `EffectContext`: instance, device, graphics resources, viewport extent and storage pool, HDR view,
raytracing data, pass image states, `World`; `PassContext`: device, graphics resources, buffer registry, pipelines, raytracing
data, the viewport's core buffers, the transient pool and this frame's slot map, onion skin state, `World`,
assets), never `App` or `AppData`. All three live in `src/ecs/` and `src/app/` builds them. If a system
seems to need `App`, it is either app wiring (move it to `src/app/`) or the context is missing a field (add
the field).

## crates/

A crate holds code that is meaningful without the engine: pure math, domain types and their pure
operations, GPU primitives, importers and exporters, codegen used by build scripts.

- Every crate is named `thyllore-<topic>-core` (or `-api`, `-debug`, `-client`, and `-derive` for the
  proc-macro companion of a `-core` crate; Rust forbids proc-macros inside a library crate, so a derive that
  belongs to one core crate nests in its directory and is re-exported by it like serde does:
  `thyllore-scene-core/derive/` is `#[derive(SceneFields)]`, `thyllore-effect-core/derive/` is `#[derive(UboPack)]`) and states its layer and what it must not depend on in
  `Cargo.toml` `description`. The two build-script helpers (`thyllore-shader-manifest`,
  `thyllore-spirv-reflect`) are named for the artefact they produce instead; no further exception.
- A crate never depends on `World`, `Entity`, `AssetStorage` or `App`.
- `vk::*` and `vulkanalia` exist only inside `thyllore-vulkan-core`: the root crate does not depend on
  vulkanalia and `RRDevice.device` is crate-private, so writing `vk::` elsewhere fails to compile. Code
  outside the crate names handles through `thyllore_vulkan_core::types` and describes intent with core enums
  (`AttachmentStart`, `AccessStage`, `Topology`, `ReadbackLayout`, ...); `thyllore-render-core` holds the
  data types World and GPU share and no traits.
- Effects (`thyllore-effect-core`) keep one directory per effect with the same split: `effect/` data,
  `analytic/` pure math mirrored by the shaders, `gpu/` UBO structs, `presets`, `settings`.
  Analytic pieces that more than one effect can use (`volume/`: ray knots, the wall shell, puffs) live
  beside the effect directories and mirror `shaders/include/`; an effect's `analytic/` only builds the
  shared structs from its own parameters and adds what is specific to it (wind: streak / eddy modulation).
- The whole of `thyllore-vulkan-core` never names an effect: no `Wind*` / `Flame*` / `Water*` types, no per-effect
  fields in `RayTracingData`, no per-effect descriptor set, record helper, buffer or push constants. Only the
  build.rs-generated `shader_bindings` may mention an effect by name. It offers generic primitives only
  (images and `VolumeImage`, samplers, `create_color_overlay_render_pass`, `OverlayNodeSpec` /
  `ReducedResolveTarget` / `OverlayUpsampleDescriptorSet` for fullscreen overlays, `HistoryTargets` (an HDR
  + history ping-pong render pass with its framebuffers, clear and destroy, parameterised by
  `HistoryTargetsDesc`: storage keys, format, sampler, history load op, optional scene depth),
  `AccumulationTarget` (a storage image kept in GENERAL), `ReflectedSetLayout`, `UniformBuffer<T>`,
  `PipelineBuilder`). Each effect's GPU part (descriptor sets, render targets with create / recreate /
  destroy, `record.rs` non-overlay commands) is in `src/ecs/systems/<effect>/` (`gpu_targets.rs`,
  `descriptors.rs`, `record.rs`) and is written only with the crate-owned types of
  `thyllore_vulkan_core::types` and the generic core API — never `vk::` / `vulkanalia` / a raw `Device`.
  `gpu_resource!` registration sits next to each resource's declaration. `types.rs` holds crate-owned newtypes
  / structs only (no `= vk::` alias); conversion to vulkanalia is crate-private (`raw()` / `from_raw`), so
  src can hold, compare and build them but never reach the vulkan value. Pipeline creation never lives in
  vulkan-core: effects build theirs in `src/ecs/systems/<effect>/pipeline.rs`, the core post-process passes in
  `src/app/post_process/pipelines.rs`, onion skin in `src/app/init/onion_skin.rs`.
- Domain crates use the `components/` (data) and `systems/` (pure functions) split, see
  `ecs-architecture.md`.
- `thyllore-avatar-core/src/cloth_setup/` is the outfit setup domain (submesh roles, the hidden skin mask and
  spring chain generation, which takes a root bone and a `RootAttachment` (Cap / Ring), never a garment kind);
  it is named after the setup, not after one role.
- `thyllore-avatar-core/src/collider/` is the collider domain shared by every generated chain: `components/`
  holds the shapes (`HeadCapsule`), `systems/` their estimators from skin geometry (`estimate_head_capsule`
  on top of math-core's `widest_cross_section`) and from the skeleton (`torso_volume`: pelvis and spine capsules
  for torso bones whose skin was removed). `body_fit::fit_body_capsules` is the one sequence that turns skins
  into a rig's body colliders (skin fit, body roles, the head along its bone centred on the skull's
  extents, torso fallback); the avatar-api bridge and the engine's
  `fit_body_colliders` only call it and write the result, so the addon and the engine cannot diverge. `cloth_setup/systems/chain_gen/` only decides which root gets
  one (`root_head_capsule`, a Head root); generic point-cloud geometry (tangent frames, cone fans, cross-sections,
  screen-space scale) lives in `thyllore-math-core`.
- `thyllore-avatar-core/src/vrm/` projects the avatar sidecar onto VRM 1.0: `vrm_magnitudes` (joint force →
  stiffness / gravity), `build_vrm_extensions` (`VRMC_vrm`, `VRMC_springBone`, the vendor `THYLLORE_avatar`
  carrying the whole sidecar) as `serde_json::Value`, with no `gltf` dependency; `vrm_meta_fields` is the
  one table of the editable `VRMC_vrm.meta` fields (keys, labels, choices) the addon builds its properties
  from, `t_pose_warnings` the one T-pose check, and `spring_end_nodes` the one rule for the terminal joint
  VRM needs when a chain ends on a leaf bone (a `<bone>_end` node continuing the last segment).
  `thyllore-exporter-core` (`systems/gltf/vrm.rs`, `write_vrm`) only derives the node skeleton from the GLB,
  appends those end nodes, merges the extensions into the root and encodes the GLB; the C# `VrmMagnitudes`
  of the Unity package follows the same projection.
- `thyllore-avatar-core/src/motion/seed/` is the text-to-motion seed layer: `PoseTable` (parsed from
  `data/pose_table.toml`, the motion vocabulary with the labels helm matches), `MotionSpec` (the slots a
  sentence resolves to) and `compose_motion` (slots → sparse role keys). The engine's batch `compose=` and
  helm's `compose_motion:<motion>` routes call the same function; nothing in `src/` holds angles or poses.
  `src/helm/systems/label_routes.rs` embeds each motion's labels (and the spring generation labels of
  `src/helm/data/spring_labels.json`) with the raw encoder into the raw index
  when the runtime loads (cached beside that encoder), `src/ecs/systems/helm/routing.rs` ranks them on the
  utterance without its slot words (`modifier.rs::strip_slot_terms`) and `compose_decision.rs` decides
  before the trained router runs; `HelmCommand::ComposeMotion` composes a new clip through
  `src/ecs/systems/motion_seed_systems.rs`.
- GPU object lifetime: every owner of Vulkan objects is a `#[must_use]` struct with
  `#[derive(GpuResource)]` (`resource/gpu_resource.rs`, `thyllore-vulkan-derive`). The derive destroys
  the fields in reverse declaration order, answers `is_destroyed` from them, warns from `Drop` while any
  field is still live, and refuses to compile without `#[must_use]`; `#[gpu_resource(skip)]` marks a
  borrowed handle or plain data. Raw handles (`vk::Image`, `vk::Buffer`, `vk::DeviceMemory`, `vk::Sampler`,
  `vk::Pipeline`, ...) implement `GpuResource` themselves, and a descriptor set is owned through
  `OwnedDescriptorSet` so destroying it returns the set to the device allocator. A type therefore never
  writes `destroy_image` / `free_memory` by hand or enumerates its fields: it lists them in destroy order
  (`SampledTexture`). A hand-written `impl GpuResource` is allowed only when destruction needs logic the
  derive cannot express (a pool that frees in bulk), and it must implement `is_destroyed` honestly from
  the handles its `destroy` nulls. `resource_name` is the type name, never a hand-written string. A
  `World` resource that owns GPU objects writes `gpu_resource!(Type)` next to its definition
  (`src/hooks/gpu_resource.rs`, link-time `inventory`); `App::destroy` runs every registration, then
  `AppData`, then the swapchain-level resources in fixed order, then the device, surface, messenger and
  instance, so the validation layer's leak check at `vkDestroyDevice` is the final proof and a
  `dropped without destroy_gpu()` warning in the log is a bug. A test in `src/hooks/gpu_resource.rs`
  fails when a file in `src/ecs/resource/` declares a GPU-owning field without `gpu_resource!`.

Rule of thumb: if the code needs neither `World` nor `vk::*`, it belongs in a crate. If it needs `vk::*`
but not `World`, it belongs in `thyllore-vulkan-core` (generic only; effect-specific GPU code →
`src/ecs/systems/<effect>/`).

### Crates as Blender addon build units

Some crates are also shipped standalone as Python wheels for the Blender addons, built with maturin
(`crate-type = ["cdylib", "rlib"]`, `python` feature, abi3-py310):

- `thyllore-ml-core` → the curve copilot addon (ONNX inference, feedback) and
  `thyllore-avatar-api` → the avatar setup addon (chain generation, spring edit and preview, colliders,
  clip bake, submesh roles, skin weight transfer, VRM export). Both live in `blender_addon/`; `scripts/collect_wheels.{sh,ps1}`
  builds both wheels (`--crate` picks one) and `scripts/build_blender_addon.{sh,ps1}` packages one product
  with `--product curve-copilot | avatar-setup`, keeping only that product's wheel. The two products are
  disjoint ZIPs with their own extension ids: the curve copilot ZIP excludes `blender_addon/avatar_setup/`,
  the avatar setup ZIP excludes the copilot operators, so one Blender never registers the shared property
  groups twice (`blender_avatar_setup_addon_build.yml` builds, validates and installs the avatar setup ZIP).
  A wheel crate is named after what it serves; avatar setup code never goes back into `thyllore-ml-core`.
  `thyllore-ml-api` holds the ABI marker both wheels export and the addon checks, the PyO3 helpers
  both wheels share (`python` feature) and the addon file logger (`debug-log` feature, forwarded by both
  wheel crates so a debug build of either product logs); changing the marker requires a coordinated wheel
  rebuild and end-user reinstall.
- `thyllore-effect-core` → the flame and water addons (`blender_addon/effects/<effect>/`, release workflows
  `blender_<effect>_addon_release.yml`). One crate serves every effect; the addon imports the analytic
  core and presets from it so the Blender preview and the engine share the same math.

Consequences for placement:

- Anything the addon needs (analytic math, presets, settings, scene format, UBO layouts, `pybindings/`)
  must live in one of these crates or their pure dependencies, never in `src/` or `thyllore-vulkan-core`.
- These crates must stay free of ECS, Vulkan and rendering-pipeline dependencies, or the wheel stops
  building.
- The `python` feature only adds the PyO3 facade; the same code compiles as an `rlib` for the engine, so
  the Rust API is the single source of truth for both.
- `blender_addon/` is a thin wrapper: it reads `bpy` data into the wheel's inputs, calls one wheel
  function, and writes the result back. Geometry (wire shapes, weight transfer, barycentric
  coordinates), solvers, tables (UI params, VRM meta fields, gizmo style) and constants live in a crate
  and reach Python through `pybindings/`; a Python module that recomputes any of them is a second
  definition and is replaced by a wheel call. The only computation Python keeps is the axis and unit
  conversion in `blender_addon/common/coordinates.py` (mirrored by `thyllore-math-core`
  `coordinate_system`, checked by `tests/test_coordinates_wheel_parity.py`), and every other Python
  file converts through that module (`tests/test_coordinates_single_source.py`).
- The Blender addon is the only consumer of `crate-type = "cdylib"`; do not add it to other crates.
- `thyllore-grpc-client` is exercised against Blender in CI (`blender_grpc_parity.yml`) but is not a
  wheel; it stays a plain library crate.

## src/ecs/

Everything that decides what the engine does: components and resources (data only), systems (logic, one
file per domain, one directory per effect), phases (execution order and event dispatch), `systems/world/`
(systems that drive the engine's own lifecycle rather than a domain: the batch run's schedule, capture
record and report, frame schedule (`world/frame.rs`), startup scene restore (`world/startup_scene.rs`)), and the ECS core (world, storage, query, registry, events). Rules are in
`ecs-architecture.md`.

No file here declares `impl App`, takes `&mut App` or imports `crate::app`. A system that needs
GPU resources as well as `World` takes `FrameContext` or a smaller context struct (`raytracing_systems.rs`:
per-frame TLAS refresh from `GlobalTransform` over `FrameContext`; `GpuSceneContext` for a rebuild outside
the frame loop: `rebuild_scene_acceleration` and the model load in `systems/model_load_systems/`, which
`src/app/` reaches through `AppData::scene_parts`). The `src/app/` side of a load is only the wiring that
fetches the command pool and swapchain and passes the context; if the work exists only for debugging (debug
primitive spawn / delete) it lives in `src/debugview/`.

`src/ecs/resource/` groups its files by domain:

| Path | Contents |
|---|---|
| `input/` | Mouse, keyboard modifiers, pointer and its capture, viewport, camera fly |
| `editor/` | Timeline, curves, clips, hierarchy, layout and its per-frame snapshot, history, keyframes, poses, constraints, avatar setup, blend shape inspector, expression library |
| `render/` | Camera, active camera entity, exposure, bloom, DOF, tone mapping, lens, onion skin, grid, light, billboard, temporal history snapshot |
| `timing/` | Frame clock, CPU and GPU frame timing, update phase, per-phase sub-steps |
| `gpu/` | Graphics assets, pipelines, post-process targets, picking readback, imgui capture and textures, trace |
| `ui/` | UI pointer owner, UI settings, widget animation and state, toast |
| `batch/` | Batch run schedule, helm batch rows, scheduled actions, pick and orbit capture, pending anim edits |
| `gizmo/` | Bone, constraint, grid, light, spring bone and transform gizmo state |
| `flame/` | Flame effect data, render targets, history snapshot, SDF source, UI state, batch capture |
| `lightning/` | Lightning GPU state, render targets, batch debug capture |
| `water/` | Water effect data, render targets, history snapshot, trace blocks, batch capture |
| `wind/` | Wind effect data, render targets, batch capture |
| `app/` | App command and exit, message log, scene state, Vulkan validation report |
| `animation/` | Pose apply cache, spring bone state, morph track playback, baked humanoid clips |
| `ml/` | Auto-rig, helm router state, gRPC server process, inference actor, text-to-animation / text-to-mesh state |

`mod.rs` re-exports every subdirectory, so `crate::ecs::resource::X` paths stay unchanged.

`src/ecs/component/` groups its files by domain:

| Path | Contents |
|---|---|
| `animation/` | animation meta, clip schedule, its scene record and track snapshot, constraint set, motion path, scalar channel and the effect scalar domain registry, spring bone, spring bake |
| `editor/` | entity icon and editor display, gizmo re-exports, markers, locator |
| `render/` | camera state, camera entity and its keyable params, render handles, field-driven look |
| `model/` | model source (the file a model entity loads), load mark (reload requested / failed), generated GLB, morph weights, and what a model owns: imported data (nodes, skeleton ids, FBX scene), humanoid rig, clip request, avatar setup, expression library, material texture slots |
| `ml/` | inference actor |
| `mesh/` | GPU mesh types |
| `flame/` | Flame effect components |
| `lightning/` | Lightning effect components |
| `water/` | Water effect components |
| `wind/` | Wind effect components |

Subdirectory modules are private and re-exported, so `crate::ecs::component::X` paths stay unchanged.

## src/hooks/

Generic hook infrastructure that lets a subsystem plug into the app lifecycle without being named by
`src/app/`. `effect.rs` holds the effect hook (setup and after_overrides take `(&mut EffectContext, &RRRender)`,
viewport resize takes `&mut EffectContext`, pass nodes) and the subscription list; `src/app/effect_hooks.rs`
builds the context and runs them in subscription order; GPU teardown is not a hook, it is the `gpu_resource!` registration
of the effect's resource (`gpu_resource.rs`: `GpuResourceHook`, `GpuResourceHooks::collect()`).
`batch_capture.rs` holds the `CaptureContext` and the `BatchCapture` contract: a request resource whose
presence in `World` asks for one readback at the batch capture frame, registered with
`batch_capture!(Type)` and named by its type (see "Feature isolation" below). `bootstrap.rs` holds the `BootstrapOverrides` contract (a subsystem's command-line configuration: a
`#[derive(clap::Args)]` struct with `NAME` and `apply(world, assets)`) and the `bootstrap_hook!`
registration (`inventory`); `ResolvedBootstrap::resolve(args)` parses every hook before the window exists so
a bad flag fails fast, and `src/app/bootstrap.rs` (called from `src/main.rs`) applies the engine's own
`EngineCliOverrides` and then every resolved hook without naming one. `src/main.rs` and `src/app/` never
mention a subsystem's flags: a subsystem that needs startup flags declares its struct and registers it
from its own directory. An effect keeps that struct and its world writes in
`src/ecs/systems/<effect>/cli.rs`: a flag is one field with `#[arg(long = "...")]`, its value type parses
itself (`FromStr` on the setting enum in `thyllore-effect-core`, a clap range, or a `value_parser` fn for a
composite value); there is no per-flag lookup code. `BootstrapOverrides::resolve` parses the hook in
isolation by keeping only the tokens its struct declares, which is what lets it coexist with the engine's
hand-parsed flags in `src/ecs/systems/batch_run_systems/`; two hooks declaring the same flag fail at startup. GPU work
that depends on those overrides (the flame SDF texture) is the effect's `after_overrides` hook, run by
`src/app/bootstrap.rs::finish_setup` after the overrides are applied. `pass.rs` holds the `RenderPassNode` contract (name,
stage, `transients` requested by slot and desc, reads / writes declared as `TargetUse`, `prepare`, record;
every method takes `PassContext`, `prepare` mutably),
the `PassStage` order (lighting → effect → post-process → final) and the `PassGraph` that keeps registered
nodes sorted by stage then registration order. The graph runner in `src/app/command_recording.rs` runs
three phases per frame: build (collect requests and uses, compute `TransientLifetimes`, acquire each slot
at its first use and release it after its last, `src/app/pass_targets.rs`), prepare (nodes bind the frame's
images into descriptors and framebuffers), record (`ImageStateTracker` in `thyllore-vulkan-core`
`renderer/pass_target.rs` emits the layout barriers). Pass code never acquires a transient or writes an
`ImageMemoryBarrier` for a declared target; `AppData.frame_transients` is the single map from slot to
handle. `scene.rs` holds the `SceneComponentHook` contract (type key, owner / attachment role,
entities, capture, apply), the `scene_owner!` / `scene_attachment!` macros that submit a hook to the
link-time registry (`inventory`), and `SceneComponentHooks::collect()` that `src/app/` stores as a
`World` resource for `src/scene/`; owners are applied before attachments. `scene_resource.rs` is the
same contract for world resources (`SceneResourceHook`, `scene_resource!`, `SceneResourceHooks`).
`dispatch_prep.rs` holds the `DispatchPrepHook` contract (name, run taking `(&mut World, &mut AssetStorage)`) and
the `dispatch_prep_hook!` macro: per-frame work that must reach `World` before the frame's UI commands apply
(draining a worker's responses, polling a server) is registered from its own file and
`run_event_dispatch_phase` runs `DispatchPrepHooks` in name order; the phase file carries no `cfg` and names no
feature. `ui_window.rs` holds the `UiWindowHook` contract (name, `UiPanel`, order, `init` that inserts the window's own
state resource once, `build` taking `(&imgui::Ui, &World, &AssetStorage, &GraphicsResources)`) and the
`ui_window!` macro: every editor window registers itself from its file in `src/platform/ui/`, `UiWindows::collect()`
sorts them by panel, order and name, and `src/platform/events/ui_windows.rs` publishes `LayoutSnapshot` and the
viewport image into `World` and runs the list without naming a window. A window reads everything from `World`
(`LayoutSnapshot`, `ViewportInput`, its own state resource) and never from `App`. `gpu_primitive.rs` holds the `GpuPrimitiveSource` contract (a component that describes its ray-tracing
instance as a `GpuPrimitive`, plus `effect_data_address(world, ordinal)` for the device address of the
instance block its closest hit shader reads through the hit record), the `gpu_primitive_source!`
registration and `collect_all(world)`, which the acceleration structure build and the per-frame TLAS
refresh both call so the instance order is one list (hooks sorted by type name, entities sorted by id).
`BuiltGpuPrimitives` holds the bounds of each primitive the structures hold an instance of. `App` rebuilds the
structures after the frame's commands only when a primitive joined or left the scene
(`SceneAcceleration::follow_gpu_primitives`); a primitive whose bounds changed keeps its instance, and render prep
asks for a refit of its BLAS and of its hit record in the frame's command buffer (`queue_procedural_refits`,
`PendingAnimatedMeshUploads::procedural_refits`), so a spawn hook or a parameter edit requests nothing and a
keyed parameter costs no rebuild. The refits are found again every frame by comparing each box with
`BuiltGpuPrimitives`, which takes the new box only once the frame is submitted
(`note_frame_uploads_submitted`); nothing carries a refit from one frame to the next.
The effect trace pass (`shaders/raytracing/`, `raytracing_systems.rs::ensure_effect_trace_pipeline`) is
shared by every effect: its descriptor set is effect independent and an effect's own data reaches its hit
shader only through that address, never through an extra descriptor set or push constant.
`model_load.rs` holds the `ModelLoadHook` contract (name, stage, apply) and the `model_load_hook!` macro:
a domain that needs to react once a model entity received its loaded contents (attach loaded constraints or spring
bones, reset a gizmo) registers its handler from its own system file at link time (`inventory`), rig
handlers run before display handlers, and `src/ecs/systems/model_load_systems/` runs `ModelLoadHooks` generically without
naming any domain. `effect_spawn.rs` holds the `EffectSpawnHook` contract (key, max instances, spawn
by ordinal, entities, `default_in_empty_scene`) and the `effect_spawn_hook!` macro: an effect registers
one hook constant from its `spawn.rs`, and every generic creator goes through the registry: the UI sends
`ScalarCurveEvent::AddEffect(key)` / `OverlayEvent::SelectEffectInstance { key, index }`, the batch `add_<key>`
action sends the same command, `src/ecs/systems/phases/event_dispatch/scalar_curve.rs` calls `spawn_effect_instance`, and `apply_startup_scene` (`src/ecs/systems/world/startup_scene.rs`) calls
`spawn_empty_scene_defaults` when no scene is loaded. Nothing outside the effect knows its component,
its instance limit or its placement. A removed entity needs no hook: `src/ecs/systems/entity_removal_systems.rs` detaches its tree with every
component into the undo history, whatever feature attached them. `frame_prep.rs` holds the `FramePrepHook` contract (name, `FramePrepStage`, run taking
`&mut FrameContext`) and the `frame_prep_hook!` macro: the per-frame work an effect does before the passes
record (time advance, bone attachment, trails at `Advance`; history accumulation and dump sinks at
`Accumulate`, which runs after the previous frame's GPU timings are written) is registered from
`src/ecs/systems/<effect>/` and `src/ecs/systems/phases/render_prep_phase.rs` runs `FramePrepHooks`
(a `World` resource collected at app start, sorted by stage then name) without naming an effect.
An effect's UI command enum is defined in its own directory (e.g. `src/ecs/systems/flame/ui_command.rs`),
implements `UiCommand`, and is sent via `World::send_command` — no registration is needed, the generic
`apply_queued_ui_commands` in `event_dispatch_phase.rs` applies it by trait dispatch. The generic event
dispatch phase therefore never names an effect.
`src/ecs/systems/effect_edit.rs` holds the `apply_effect_update` and `apply_effect_preset` functions: these provide
common logic for updating effects and applying presets across all effects (with transforms derived
from `SceneOwner::placement`). Each effect only needs to implement the `EffectPreset` trait in its
own directory to participate in this shared system. A hook
file describes a contract only; it never names a concrete effect. `startup.rs` holds the `StartupHook` contract
(`name`, `StartupPhase` enum with declaration order CoreResources / Editor / PostProcessing / Ml, and
`run: fn(&mut World)`) and the `startup_resource!(T, Phase)` macro (inserts `T::default()` if absent) and
`startup_hook!("Name", Phase, fn)` macro: a resource that needs a default value is inserted by writing
`startup_resource!(T, Editor)` next to its definition (an effect's settings and UI state in
`src/ecs/resource/<effect>/`), and `App::create` in `src/app/init/instance.rs` collects `StartupHooks` once
(a name registered twice fails startup) and calls `run_phase` exactly once per phase, in name order, without
naming a type; feature-gated resources register with `#[cfg(feature)]` in
their own file.

## Hook or command?

Two mechanisms let a feature take part without being named by shared code. Pick by the nature of the thing,
not by taste:

```
Does the thing exist for the whole run, as a fixed set known at link time
(a window, a pass node, a per-frame step or poll, a scene component type, a CLI flag group)?
  yes → it is a participant: register it with a hook (`inventory`, `*_hook!` / `ui_window!` /
        `scene_owner!`), collect once at startup into a World resource, iterate in a fixed order
        (stage / panel / order / name). The shared runner never names an entry.
  no  → Is it a piece of data produced at some moment that must be applied once, later, in order
        (a UI interaction, a batch action's request, a dialog result)?
          yes → it is a message: give it a type that applies itself (`UiCommand`, `BatchAction`,
                `CommandQueue<C>`), push it into the one World queue for its kind, drain in FIFO.
                No registration: the sender and the type's `apply` are the whole wiring.
          no  → it is state: a component or a resource, read by systems.
```

Consequences of the split:

- A hook has an identity (`name`, panel / stage) and an order; a command has neither, only its position in
  the queue. Two commands that must apply in order are sent in order or merged into one command; two hooks
  that must run in order get different stages / orders.
- A hook may carry `init: fn(&mut World)` to insert the state it owns once (`ui_window!` does); a command
  never inserts resources, it only mutates what the init of a hook or `src/app/init/` created.
- `cfg(feature)` / `debug_assertions` live in the file that registers the hook or declares the command type
  (`#![cfg]` at the top of the file), never in the runner or the queue.
- Wrong fits to recognise: a queue of "draw me" requests is a window list in disguise (use a hook); a hook
  whose body only forwards one event is a command in disguise (use the command's `apply`).

## src/effect/

The one place that subscribes the effects (`subscription.rs`): it lists the hook constants of flame, water
and any future effect for the `EffectHook` contract (GPU lifecycle and pass nodes). Scene components
are not listed here: they register at link time from their own files (`scene_owner!` /
`scene_attachment!`). `src/app/` runs the hooks generically and never names an effect; an effect's own
systems (`src/ecs/systems/<effect>/`) implement the hook and own the effect's GPU state as an ECS
resource. Adding an effect means adding its `EffectHook` constant to `subscription.rs`, nothing in
`src/app/` or `src/scene/`. Subscription order is also the record order of the effects' pass nodes
inside the effect stage.

## Feature isolation: no effect names outside the effect's own directories

Every feature (today the effects flame, water, wind) is a set of directories that only it may name. Code
outside those directories reaches a feature through a contract (`src/hooks/`), a registry it subscribes to
(`src/effect/subscription.rs`), or reflection metadata the feature's own declaration generates
(`#[derive(SceneFields)]` / `declare_scene_format!` → `SceneComponent::TYPE_KEY` / `PERSISTED_FIELDS`, `ScalarChannelDomain`,
`UiParam` tables). The rule is about generic files, not only about effects: a file whose job would not change if
one feature were deleted (a phase, a shared system, a resource module, a pass, an app init step) must
compile and behave the same without that feature, so it never names the feature's components, resources,
systems or constants, and never carries a per-feature match arm or field. What it may do is run a registry
the feature subscribed to, or iterate a generic component the feature attaches. Directory position decides
what a file may see:

| Directory | May name flame / water / wind |
|---|---|
| `crates/thyllore-effect-core/src/<effect>/`, `shaders/<effect>/` | its own effect only |
| `src/ecs/component/<effect>/`, `src/ecs/systems/<effect>/`, `src/ecs/resource/<effect>/` | its own effect only |
| `src/effect/subscription.rs` | every effect (the single `EffectHook` list; scene hooks self-register instead) |
| `src/platform/ui/` per-effect windows, `src/debugview/` per-effect dumps | the effect the file is for |
| `src/scene/`, `src/hooks/`, `src/ecs/systems/*.rs` (shared systems), `src/ecs/systems/phases/`, `src/ecs/systems/world/`, `src/ecs/systems/batch_run_systems/`, shared `src/ecs/component/*.rs` and `src/ecs/resource/*.rs`, `src/vulkanr/`, `src/platform/events/`, shared crates | none, tests included (`src/scene/` tests use `entities.rs::test_support`; effect round trips live in `src/ecs/systems/<effect>/tests.rs`) |
| `src/app/`, `src/ecs/world.rs` | none |

Concretely:

- `src/scene/` persists entities as `(name, components{type_key → value})`. It never writes
  `FlameSceneData`, `"water_torus"`, `apply_wind_state_to_world` or an effect field name (`column_height`,
  `sigma_t`). What it may do: iterate the `SceneComponentHooks` resource (`src/hooks/scene.rs`) that
  `src/effect/subscription.rs::subscribe_scene_components` filled, and decode through the
  `thyllore_scene_core::SceneComponent` trait. The hooks are generic:
  `SceneComponentHook::owner::<C>()` for a component that defines its entity (`C: SceneOwner`, the
  engine-side trait giving icon and placement, implemented in `src/ecs/component/<effect>.rs`) and
  `SceneComponentHook::attachment::<C>()` for anything restored by insertion; the type key comes from
  `<Effect>::TYPE_KEY`, which comes from the effect struct's `#[scene(key = ...)]` attribute (resource:
  `declare_scene_format!`). Hooks are
  registered at link time (`inventory`): `scene_owner!(Effect { icon, placement, prepare_loaded? })`
  and `scene_attachment!(C)` in the component's own file both submit the hook, and
  `SceneComponentHooks::collect()` gathers every submission at app start (duplicate keys fail there).
  There is no list of scene components anywhere.
- Adding a persisted parameter = one `#[persist(...)]` attribute on the field, in the struct that owns it (a
  sub-struct derives `SceneFields` with `#[params(tag = ...)]`, the effect marks it `#[nested]`); its public name
  is `<parent>_<field>` and its scene path `parent.field`. Nothing in `src/scene/` changes. Adding an effect = `scene_owner!` in its component file; a provenance component
  = `scene_attachment!`. Runtime-only companions (baked data, accumulators) are inserted by the effect's
  own per-frame system when missing, never by the loader.
- `src/hooks/` files describe contracts (`EffectHook`, `RenderPassNode`, `SceneComponentHook`,
  `BootstrapOverrides`); they take
  fn pointers and `&'static str` keys, never an effect type.
- `--batch-debug-action` names are a link-time registry too: a `BatchAction` implementation lives in
  `src/ecs/systems/<effect>/batch_actions.rs` (generic ones in `batch_run_systems/batch_action.rs`) and
  registers with `batch_action!`; `batch_run_systems/` parses and lists actions from that registry and
  never names one. `--batch-debug-action-at <frame>:<action>` runs the same action once `FrameClock`
  reaches the frame (`ScheduledBatchActions`, applied in the First phase), which is how a headless run
  performs steps that must follow the model load or each other (avatar edits:
  `src/ecs/systems/avatar_batch_actions.rs`). A batch run (`BatchRun`, `src/ecs/resource/batch/run.rs`, driven by
  `src/ecs/systems/world/batch_run.rs`) is only a capture schedule and its state. The run starts as
  `BatchRunState::Preparing` and the `batch_anim_edits` dispatch prep hook is the one place that ends the
  preparation: once no startup command and no model load is waiting it applies the run's animation edits
  and calls `BatchRun::finish_preparation`. The capture schedule reads only the state.
- A readback at the capture frame is a **request resource** under `src/ecs/resource/<effect>/batch.rs`
  (`WaterProbeCapture { path }`, `WindDebugCapture`, ...): inserting it is the request, there is no flag to
  check. The effect's `cli.rs` hook inserts it for a startup flag; a `dump_*` action is the generic
  `CaptureRequest<T>` registered with `capture_action!("dump_x", T)`, which inserts `T` inside a batch run
  and sends `CameraEvent::CaptureNow(T)` otherwise (the same command a debug window button sends). The
  request type implements `BatchCapture` (`src/hooks/batch_capture.rs`: `capture(&self, CaptureContext)`
  with device, command pool, `World`, HDR buffer, image index and capture slot) in the
  `src/debugview/<effect>_*.rs` file that owns the dump, next to `batch_capture!(T)` and its
  `capture_action!`. Adding a dump to an effect is therefore one request type and one debugview file;
  no per-effect action or hook file. The post-present `run_last_phase`
  (`src/ecs/systems/phases/last_phase.rs`, the last step of `App::drive_frame` in
  `src/app/frame.rs`) waits for the GPU, runs every registered request that is present
  and takes the schedule's screenshot. `src/platform/`, `src/app/` and the render passes never name
  `BatchRun`: what a reproducible run changes about a frame is expressed by `FrameClock`
  (`src/ecs/resource/timing/frame_clock.rs`: the frame counter and a wall-clock or fixed step; a fixed step means
  fixed delta, GPU readbacks synced to the previous frame, wall-clock UI skipped) and by `AppExit`
  (`src/ecs/resource/app/exit.rs`: the event loop stops when a system requested it). The batch run inserts
  a fixed `FrameClock` and requests `AppExit` when it completes; effect systems read `FrameClock` for their
  fixed-step time and never look for `BatchRun` either.
- `src/ecs/systems/phases/` orders work; it never calls an effect's system. Per-frame effect work reaches
  `render_prep_phase.rs` only through `FramePrepHooks` (`src/hooks/frame_prep.rs`): the effect registers
  `frame_prep_hook!("flame", Advance, flame_advance)` from its own directory and the phase runs every hook
  of a stage in name order, timing each under `<name>_<stage>`. A shared system that only touches one
  feature's components (the field manifest sync read `FlameEffect` alone) is that feature's system and
  lives in its directory, not in `src/ecs/systems/*.rs`.
- Animatable scalar fields reach the curve editor, timeline, batch CLI and clip files through
  `ScalarDomainSource` (`src/ecs/component/animation/effect_scalar_domain.rs`): each effect writes
  `scalar_channel_domain!(MY_DOMAIN)` next to its static domain and `scalar_channel_domains()` collects
  them at link time. A field becomes a channel with `#[persist(curve)]` in effect-core (every component of
  a `[f32; N]` exposed with `scalars` / `ui`); nothing carries a number. The `PropertyType::Custom` code
  of a channel is process-local: the registry gives each domain `CODES_PER_DOMAIN` codes by its position
  in name order and the channel takes its position in declaration order (`collect_scalars`, nested
  structs expanded in place), so adding, moving or removing a field renumbers nothing on disk. Clip files
  (`AnimationClipFile.scalar_curves`) key a curve by the channel's `cli_name`; `src/scene/clip_io.rs`
  resolves names on save and load, and a renamed channel keeps its old name loadable through
  `#[persist(renamed_from = [..])]` (one former name per component of a `[f32; N]`). Each effect builds
  its domain from one `scalar_domain.rs` (`src/ecs/component/<effect>/scalar_domain.rs`) implementing
  `ScalarDomainSource` (name, tables, local time); display name / debug range / get / set come from the
  effect-core derive (`#[persist(curve, debug_range = (lo, hi), ui(label = ..))]`). The registry tests
  only check that names are unique across domains and that a domain fits its code range; there is no
  golden table. Tests of the shared clip, timeline, dispatch and
  batch code use the test-only `Probe` domain and `"probe"` spawn hook of `scalar_clip_systems.rs::test_support`
  (built on the `ProbeOwner` of `src/scene/entities.rs`), never a concrete effect.
- A generic pass that needs one number an effect knows reads a generic resource the effect publishes,
  never the effect's component: the tonemap heat haze reads `HeatDistortionSource`
  (`src/ecs/resource/render/heat_distortion.rs`), which the flame `Advance` hook fills from its `HeatPlume`.
- Components and resources of an effect live in `src/ecs/component/<effect>/` and
  `src/ecs/resource/<effect>/` (`mod.rs` re-exports; `effect.rs`, `scalar_domain.rs`, `render_targets.rs`,
  `batch.rs`, ...), never as `<effect>_*.rs` files in the shared directory.
- `src/ecs/world.rs` offers generic component access (`iter_components::<C>`, `entities_with::<C>`,
  `insert_component`); it does not grow `with_<effect>()` builders or `query_<effect>s()` helpers.
- Crates depend downward only: `thyllore-effect-core` depends on `thyllore-scene-core` / `-math-core` /
  `-color-core`, never on a sibling feature crate or on `src/`. Two features never depend on each other's
  crate or module; anything two features share moves down into the shared parent
  (`crates/thyllore-effect-core/src/volume/`, `thyllore-scene-core`, `src/hooks/`).

```rust
// Bad: src/scene/ names an effect and one of its fields
pub struct WindSceneData { pub effect: WindTornadoEffect, pub preset: Option<String> }
fn apply_wind(world: &mut World, wind: &WindSceneData) { effect.column_height = wind.effect.column_height; }

// Good: src/scene/ iterates the registry; the effect registered its own hook
for hook in world.resource::<SceneComponentHooks>().ordered() {
    if let Some(value) = scene_entity.components.get(hook.type_key) {
        (hook.apply)(world, assets, entity, value)?;
    }
}
```

Test for it before finishing: `grep -rni "flame\|water\|wind" src/scene src/hooks src/ecs/systems/phases/render_prep_phase.rs`
must hit nothing but the stub pass names of `src/hooks/pass.rs` tests and the `window` / `windows(2)`
matches.

Resources follow the same rule. A resource is persisted by declaring its fields once
(`declare_scene_format!` in the resource's own file, or in its crate for `thyllore-render-core` settings)
and writing `scene_resource!(Type)` next to it; `SceneResourceHooks::collect()` gathers every registration
at link time and `src/scene/` writes them under `resources`. A resource whose persisted form needs `World`
context (the timeline names its active clip) submits a hand-written `SceneResourceHook` from its system
file. Enum fields are persisted by name through a `String` field (`ToneMapOperator::name` /
`from_name`), because a `ron::Value` cannot carry a unit variant.

## src/platform/

Window, input, imgui orchestration and the UI windows. Reads resources, sends `UiCommand`s
(`World::send_command`) and `DialogRequest`s, calls one dispatch entry point. Contains no business logic and no Vulkan commands beyond imgui rendering.
Each window in `src/platform/ui/` registers itself with `ui_window!` and keeps its window-local state in a
resource it inserts through the hook's `init`; `src/platform/events/` never lists windows, states or
`cfg` branches for them (a window behind a cargo feature or `debug_assertions` puts the `#![cfg]` at the top of
its own file).
A window that interprets the mouse itself (scrub, drag, pan, wheel) reads it through `src/platform/ui/pointer.rs`
and starts the drag with `ui_pointer_begin`, which resolves hover, active widgets and the `UiPointerOwner` held by
another drag; it never reads `ui.io().mouse_*` / `ui.is_mouse_*` (`tests/ui_raw_pointer_reads.rs`).

`src/platform/ui/` groups its windows by feature: `effect/` (the per-effect sections `flame/`, `lightning/`,
`water.rs`, `wind.rs` with the shared `rows.rs` / `sections.rs`), `inspector/` (the window, its target
resolution and every inspector section: `sections.rs`, `blend_shape/`, `bone/`, `constraint/`,
`spring_bone/`), `scene_settings/` (the scene panel's view and row groups), `scene_overlay/` (the viewport `toolbar.rs` and the
feature-gated `auto_rig.rs` buttons), `timeline/` (`window`, `transport`, `ruler`, the clip track files, `input`, the shared `layout` constants),
`avatar_setup/`, `curve_editor/` and `ui_rows/` (the `UiRow` declarations in `row.rs`, the single renderer in `draw.rs`, `variant_choice_row!` in
`variant_choice.rs` for a choice over every variant of an enum that declares `ALL` and `label()`, the test-only label
helpers in `labels.rs`). A new window or section goes into the directory of the feature it belongs to.

## src/vulkanr/

App-side Vulkan glue: ECS resources that wrap swapchain, sync objects and core attachments, per-frame pass
recording (`PassContext` for graph nodes, `App` only for the gbuffer / ray query / offscreen fallback that
run outside the graph), the core pass nodes (`renderer/deferred/nodes.rs`: composite, onion skin, bloom,
dof, auto exposure, tonemap registered into the `PassGraph`). Anything here that turns out to need only
device and handles moves down into `thyllore-vulkan-core`.

## src/app/

The application shell. It owns the Vulkan instance and device, the `AppData` aggregate and the viewport,
and drives one frame. It is the only place that sees `App` as a whole.

Files: `init/` and `cleanup.rs` (construction, teardown), `config.rs` (`AppConfig`: parsed engine flags and
resolved bootstrap hooks) and `bootstrap.rs` (applies them), `data.rs` (`AppData`), `viewport.rs` (core
attachments, storage and transient pools), `frame.rs` (`App::drive_frame`: the one frame driver, runs
`FRAME_SCHEDULE` end to end: event dispatch and queued commands, `begin_frame`, `update`, `render`, Last;
a step that needs the presented image goes at its end, never into `render.rs` or `src/platform/`),
`render.rs` (`begin_frame` / `render`), `update.rs` (per-frame update and
imgui buffers), `command.rs` (`apply_queued_commands`: the one place that executes the commands queued in
the `CommandQueue` resources, stage by stage), `pass_targets.rs` (transient lifetimes of the pass graph),
`capture_context.rs` (the `CaptureContext` builders and `capture_now`), `effect_hooks.rs` (builds
`EffectContext` and runs the effect hooks), `command_recording.rs`, `scene_rebuild.rs` (`App::rebuild_scene`: the one
place that waits idle, fetches the command pool and swapchain, splits `AppData` with `scene_parts` and
runs a scene rebuild closure such as `src/ecs/systems/model_load_systems/`; every `World` resource the
load touches is inserted once at startup by a `startup_resource!` / `startup_hook!` registration or by `src/app/init/`, never lazily during a load), `render_context.rs`, `post_process/`,
`features/` (see below). Model loading itself (`source.rs` the model entity: spawn, path
resolution, the loaded model lookup and the dispatch prep hook that requests the load of a model entity without
mesh children, `replace.rs` attachment of a read file to the model entity and additive part load, `scene_model.rs` the two entry points, which load one model entity and leave every other entity as it is, `release.rs` what a model gives back when it reloads or leaves, `gpu.rs` mesh upload and release, `clip_request.rs` / `placement.rs` the model entity's saved clip and transform, `clips.rs` /
`entities.rs` `World` and `AssetStorage` registration; a loaded model is posed by the first frame's animation phase, not by the loader) is
`src/ecs/systems/model_load_systems/`; texture file resolution is `thyllore-importer-core`
(`resolve_mesh_texture`); the acceleration structure build is `RayTracingData::build_acceleration_structures`
in `thyllore-vulkan-core`, called by `raytracing_systems.rs::rebuild_scene_acceleration` for startup and
every rebuild; GPU mesh creation and vertex upload are `GraphicsResources::push_mesh` /
`upload_stale_mesh_vertices` in `thyllore-vulkan-core`.

`src/app/*.rs` is the core loop only. Optional capabilities that extend `App` but are not needed to drive a
frame live in `src/app/features/<feature>.rs` (Unreal's modular features, bevy's optional plugins):
`screenshot.rs` (swapchain and image readback to a host buffer, PNG encoding), `export_actions.rs` (clip and
model export entry points run from `OutputCommand`). A feature may be removed
without touching the frame loop; if removing it would break `begin_frame` / `render`, it is not a feature.

Belongs here:
- `App` construction and teardown
- ownership containers whose lifetime is the app or the viewport (core attachments, the render target
  storage and transient pools)
- the frame driver: begin frame, update, record, submit, present, swapchain recreation
- optional capabilities under `features/` (screenshot); `src/debugview/` reads images through
  `CaptureContext::read_image_bytes` (`src/hooks/batch_capture.rs`, over vulkan-core's `read_image_bytes`)
- context structs that bundle `App` fields for callees
- wiring that must touch several subsystems at once (a resize fan-out, rebinding after a resize)
- calls into the hook infrastructure of `src/hooks/` (setup, viewport resize, GPU resource teardown) and
  the pass graph without naming an effect
- core post-processing passes (tonemap, auto exposure, dof, bloom) as one concept under
  `src/app/post_process/`: pipeline creation, resize rebinding and the per-frame descriptor binding that
  the core pass nodes call from `prepare` live together there. These are engine passes, not effects, so
  their nodes are registered by `App` directly

Does not belong here:
- ECS domain logic (querying, mutating components, deciding what an effect does) → `src/ecs/systems/`
- Vulkan helpers that need only device and handles (barriers, render passes, copies) → `thyllore-vulkan-core`
- pure math or analytic code → `thyllore-math-core`, `thyllore-effect-core`
- per-effect pass recording, resize or descriptor updates → `src/ecs/systems/<effect>/`
- anything that exists only for debugging (dumps, debug primitives) → `src/debugview/`
- UI drawing → `src/platform/ui/`

A function that takes `&mut App` only to read a few fields is misplaced: pass those fields in and put it
where the checklist says.

Effects own their GPU state: the buffers of an effect are an ECS resource
(`src/ecs/resource/<effect>/render_targets.rs`, derived `GpuResource` + `gpu_resource!`), creation and
resize are systems in `src/ecs/systems/<effect>/render_targets.rs` exposed as an effect hook subscribed in
`src/effect/subscription.rs`, and per-frame images are requested by the effect's pass nodes in
`src/ecs/systems/<effect>/passes.rs` (the graph acquires them). `src/app/` never enumerates effects (this mirrors bevy's `TextureCache` + per-effect `prepare_*` systems and Unreal's RDG +
per-feature `AddPass`).

## Other src/ directories

- `src/scene/` — the scene file schema (`file.rs`: version, metadata, clip files,
  `resources{type_key → value}`, `entities[(name, components{type_key → value})]`), load / save
  (`scene_io.rs`), the generic entity capture / apply (`entities.rs`) and clip io. It holds no mirror
  struct of any resource or component: every persisted type registers itself (`scene_resource!`,
  `scene_owner!`, `scene_attachment!`) from its own file, and the capture / apply of a hook that needs
  `World` logic is an ECS system (`src/ecs/systems/scheduled_clip_systems.rs`,
  `debug_primitive_systems.rs`, `timeline/scene_record.rs`), never a file under `src/scene/`. Tests in
  `src/scene/` use the test-only `ProbeOwner` / `ProbeLabel` of `entities.rs::test_support`; a test that
  needs a concrete effect belongs to that effect's `tests.rs`
- `src/asset/` — CPU-side model asset storage
- `src/debugview/` — `impl App` blocks that exist only for a debugging session: GPU image and buffer dumps
  (`flame_history_dump.rs`, `flame_wall_probe_dump.rs`, `water_debug_dump.rs`, `water_probe_dump.rs`,
  `wind_debug_dump.rs`, `exposure_dump.rs`, `shadow_debug.rs`, `billboard_debug.rs`, `fbx_debug.rs`) and debug scene
  manipulation (`debug_primitive.rs`: cube / sphere / floor spawn and entity delete), one file per subject.
  This is the only directory outside `src/app/` that may extend `App`; it reuses the readback helpers of
  `src/app/features/screenshot.rs`. A dump a batch run can request implements `BatchCapture` for its
  request resource here (`batch_capture!`, `capture_action!`, see "Feature isolation"). CPU mirrors of
  shader math go to `thyllore-render-debug` instead
- `src/ml/` — inference thread, feedback, licensing worker
- The crates are referenced by crate name (`thyllore_anim_core::`, `thyllore_math_core::`,
  `thyllore_importer_core::`, `thyllore_exporter_core::`, `thyllore_grpc_client::`, `thyllore_ml_core::`,
  `thyllore_vulkan_core::`, `thyllore_log_core::`); `src/` has no module that re-exports a crate
- `src/bin/` — standalone tools

## The three "render" places

- `crates/thyllore-render-core` — shared data types only: `MeshId`, buffer handles, `FrameUBO` / `ObjectUBO` /
  `MaterialUBO`, post-process settings. No Vulkan, no ECS, no traits.
- `crates/thyllore-vulkan-core` — all Vulkan implementation: `core/` (`RRDevice`, `RRSwapchain`, descriptor
  allocator), `command/`, `descriptor/` (reflected set layouts), `pipeline/` (builder from the pass manifest,
  cache), `raytracing/` (BLAS / TLAS), `render/` (`RRRender` render pass + framebuffers, depth), `resource/`
  (buffers, images, HDR / gbuffer / offscreen / effect buffers, `RenderTargetStorage`,
  `RenderTargetTransient`), `renderer/` (per-pass command helpers), `backend.rs` (`VulkanBackend`).
- `src/vulkanr/` — wrapping core types as ECS resources (`context/resources.rs`), core pass node registration
  (`renderer/deferred/nodes.rs`), per-frame pass recording over `PassContext`.
- `src/app/render.rs` — the frame driver: begin and end of a frame, swapchain-level concerns, the resize
  fan-out, auto exposure readback. Acquire / submit / present and draw recording go through core functions;
  no direct Vulkan calls. It names no effect and no model format; per-frame TLAS refresh is
  `src/ecs/systems/raytracing_systems.rs`, model loading is `src/ecs/systems/model_load_systems/`
  entered from `command.rs` through `App::rebuild_scene`.

Frame contexts, innermost to outermost: the crate-level immutable render context (device, resources,
pipelines, image index) → the app render context (mutable GPU resources, builds the backend) → the app frame
context (adds `World`, assets, time, frame slot) used by the ECS phases.

## Render target ownership

- Lender (engine, in the viewport): Storage for images that must survive a frame (history, accumulation;
  viewport-extent lifetime, keyed by purpose, reset on resize) and Transient for images that live inside one
  frame (described by extent / format / usage, handed out as frame-stamped handles, recycled per
  frame-in-flight bucket).
- Borrower (the pass or effect): asks the lender each frame, keeps what it borrowed in its own state
  (`PostProcessFrameTargets` and effect resources under `src/ecs/resource/`), and keeps
  one descriptor set per frame slot for anything transient.
- Core attachments (HDR, depth, gbuffer, offscreen) are owned by the viewport and never pooled.

## Where does a new file go?

1. Needs neither `World` nor `vk::*` → a crate.
2. Needs `vk::*` but not `World` → `thyllore-vulkan-core` (generic only; effect-specific GPU code →
   `src/ecs/systems/<effect>/`; generic resource objects → `resource/`, command helpers → `renderer/`,
   descriptor sets → `descriptor/`).
3. Needs `World` (query, mutate, decide) → `src/ecs/systems/`, one file per domain or one directory per
   effect. Data types go to `src/ecs/component/` or `src/ecs/resource/`.
4. Needs `App` because it wires several subsystems or owns app-lifetime Vulkan objects → `src/app/`.
5. Needs `App` only to read a handful of fields → not `src/app/`; pass those fields in (or extend
   `FrameContext`) and apply rules 1–3. `impl App` is allowed only in `src/app/` and `src/debugview/`.
6. Draws imgui → `src/platform/ui/`.
7. Exists only for debugging (dumps, debug primitives) → `src/debugview/` (needs `App`) or
   `thyllore-render-debug` (CPU mirror).
8. Extends `App` with an optional capability the frame loop does not need (screenshot, export) →
   `src/app/features/`.
