---
paths:
  - "src/vulkanr/**"
  - "src/app/**"
  - "crates/thyllore-vulkan-core/**"
  - "crates/thyllore-render-core/**"
---

# Rendering Architecture

File placement is defined in `hierarchy.md`; this file describes how a frame is produced. Shader build and
naming rules are in `shaders.md`, ECS phases in `ecs-architecture.md`.

## Layers

| Layer | Location | Knows |
|---|---|---|
| Abstract render types | `crates/thyllore-render-core` | Shared data types only: `MeshId`, buffer handles, `FrameUBO` / `ObjectUBO` / `MaterialUBO`, post-process settings. No Vulkan, no ECS, no traits |
| Vulkan primitives | `crates/thyllore-vulkan-core` | `core/` (`RRDevice`, `RRSwapchain`, descriptor allocator), `command/`, `descriptor/` (reflected set layouts, one file per pass), `pipeline/` (builder from the pass manifest, cache, ray tracing), `raytracing/` (BLAS / TLAS), `render/` (`RRRender` render pass + framebuffers, depth), `resource/` (buffers, images, HDR / gbuffer / offscreen / effect buffers, `RenderTargetStorage`, `RenderTargetTransient`), `renderer/` (per-pass command helpers), `backend.rs` (`VulkanBackend`), `types.rs` (crate-owned newtypes and structs for Vulkan handles; conversion to vulkanalia is crate-private via `raw()` / `from_raw`). No ECS |
| App-side Vulkan glue | `src/vulkanr/` | ECS resources wrapping swapchain / sync / gbuffer (`context/resources.rs`), `renderer/deferred/` (one `*_pass.rs` per core pass that reads `PassContext` and calls crate helpers, `nodes.rs` with the core `RenderPassNode`s, `scissor.rs`) |
| Frame driver | `src/app/` | `App` lifecycle, `AppData`, `ViewportState`, `begin_frame` / `update` / `render` / present |

Effect-specific pass recording, resize and descriptor updates live in `src/ecs/systems/<effect>/` (#151) as
`RenderPassNode`s registered through the effect hook (#156). Do not add effect-specific code to
`src/app/render.rs` or `src/vulkanr/renderer/deferred/`; a new pass is a node that declares its transients,
reads and writes, and a declaration must hold whenever `record()` would emit the commands.

### Fullscreen Overlay Passes

- An effect declares its overlay pass once as a `const OverlayNodeSpec` in
  `src/ecs/systems/<effect>/pipeline.rs` (`thyllore_vulkan_core::renderer::OverlayNodeSpec`: shaders, one
  `OverlayBlend` per color attachment, optional `DepthTestConfig`, `OverlayPushConstants`). Blend
  definitions live only in vulkan-core.
- `spec.build_pipeline(rrdevice, rrrender, render_pass, &[layouts], extent)` builds the pipeline at effect
  setup (no vertex input, fullscreen triangle, dynamic viewport / scissor, so a resize never rebuilds it).
- `spec.record(device, cmd, &OverlayPass, render_area, pipeline, push_constants, &[sets],
  &[OverlayInstanceDraw])` records one render pass: every instance draw binds the same sets with its own
  dynamic offsets inside its scissor. `OverlayPass` (render pass, framebuffer, extent,
  `OverlayAttachmentLoad`) comes from the target: `HistoryTargets::overlay_pass(history_index, load)`, or
  the effect resource's `overlay_pass()` for an HDR pass built with `create_color_overlay_render_pass`.
- The shading settings block `ShadingPushConstants { mode, step_count, debug_view }` is shared; an effect
  with a different block declares its own `#[repr(C)]` struct.
- Instance scissors come from `src/vulkanr/renderer/deferred/scissor.rs::compute_bounds_scissor` (local
  bound corners projected with the model matrix; full extent when a corner is behind the camera, `None`
  when all are or the bounds are empty). Effects never project corners themselves.
- Temporal history reuse is `src/ecs/systems/temporal_history.rs`: an effect implements `TemporalHistory`
  (snapshot, accumulator) and calls `accumulate_temporal_history::<E>(world)` from its `Accumulate` frame
  prep hook; the previous snapshot is the generic `HistorySnapshotState<S>` resource.
- Render passes are created once during effect setup (`create_color_overlay_render_pass`), only the
  resolution-dependent framebuffers are recreated on viewport resize.
- Resolving at a reduced resolution is generic: `OverlayResolveScale { Half, Quarter }` reduces the extent
  and the instance scissors, `ReducedResolveTarget` (vulkan-core `renderer/overlay_scale.rs`) owns the
  cleared transient render pass and gives its `TransientDesc` and `OverlayPass` for the scale chosen this
  frame, and the depth-aware upsample onto the full target is the shared `pass.overlay_upsample`
  (`shaders/overlay/upsampleFragment.slang`, `UPSAMPLE_OVERLAY` spec, `OverlayUpsampleDescriptorSet` with
  one set per frame slot). The effect maps its own scale setting to `OverlayResolveScale`, requests the
  reduced image via `RenderPassNode::transients`, binds it in `prepare` (framebuffer from
  `ctx.transient.framebuffer`, descriptor rewritten only when the generation changes) and records
  resolve then upsample (`src/ecs/systems/wind/passes.rs`).
- Everything around the overlay pass stays in the effect: the order of its nodes, compute passes (wind
  shadow bake, water caustic), ray tracing (water trace) and the history ping-pong index.

## Frame flow

`App::drive_frame` (`src/app/frame.rs`, called from `src/platform/events/frame.rs`) dispatches the UI
events and applies the queued commands, then calls three `App` methods in order and closes with Last:

1. `begin_frame` (`src/app/render.rs`): apply pending viewport resize (core's `RRDevice::wait_idle`, viewport and
   effect buffers rebuilt, descriptors rebound), wait the frame fence, `RenderTargetTransient::begin_frame`
   (recycle the frame-in-flight bucket, evict stale images), read back auto exposure and object id, acquire
   the swapchain image via core's `acquire_swapchain_image`.
2. `update` (`src/app/update.rs`): builds `FrameContext` and runs the ECS phase pipeline (`run_frame`),
   then uploads imgui buffers.
3. `render` (`src/app/render.rs`): TLAS refresh, `prepare_post_process_targets` and
   `prepare_water_frame_targets` (acquire transient images, update the descriptor sets of this frame slot),
   `record_command_buffer`, submit and present via core's `submit_and_present`, `FrameSync::advance`.
4. `run_last_phase` (`src/ecs/systems/phases/last_phase.rs`): only when the
   batch schedule asked for a capture this frame; waits idle, runs every requested `BatchCapture` and saves
   the screenshot.

Descriptor sets that read a transient image exist once per frame slot (`MAX_FRAMES_IN_FLIGHT = 2`, in
`src/ecs/frame_context.rs`). Never update a single descriptor set that a pending command buffer may still
bind; either keep one set per frame slot or wait idle first (resize path).

CPU-written meshes follow the same rule. A `DynamicMesh` (`thyllore-render-core` `mesh.rs`) keeps one vertex
and index buffer per frame slot: a system writes `handles[frame_slot]` and every draw reads
`handles[frame_slot]` through `MeshBuffers` and `FrameRenderContext.frame_slot`, so the slot the GPU may
still be reading is never the one being written, whether the mesh is rewritten every frame (bone gizmos)
or only when its content changes (the light gizmo, which then uploads once per slot). A mesh written once
at creation is a `StaticMesh` with a single buffer (grid, grid gizmo, billboard); a mesh never records
which slot it last wrote.

The hit shading table is one buffer every frame slot reads. After the build it is written only by the
frame's commands: a procedural refit stages its box and its hit record in the buffers of the frame slot
(`ProceduralRefitInput`) and copies the record into the table next to the BLAS refit
(`record_procedural_refits`), never through the mapping.

## Pass order (`src/app/command_recording.rs`)

```
gbuffer → object id copy → ray query shadow → composite to HDR → onion skin
→ effect stage in subscription order (`src/effect/subscription.rs`: water, flame, wind)
   water: trace → caustic → scene color copy → resolve
   flame: shading + temporal
   wind:  shadow bake → resolve (full scale, or half scale + upsample)
→ bloom (downsample / upsample mips) → dof → auto exposure (histogram + average)
→ tonemap to offscreen → onion skin composite → imgui
```

Effects write into the HDR buffer and read it (water copies HDR to a transient scene-color image first). Post-process passes read the previous stage through per-slot descriptors. Passes and their shader
stages / descriptor set roles are declared once in `shaders/passes.toml` and generated into
`thyllore-vulkan-core` by its `build.rs`; a new pass starts there.

## Render targets

- `RenderTargetStorage` (viewport-extent lifetime, keyed by `RenderTargetKey`): flame and water history,
  caustic accumulation. Reset on resize, destroyed with the viewport.
- `RenderTargetTransient` (pass lifetime inside a frame): dof output, bloom mips, water scene color copy
  and trace image. `acquire(TransientDesc)` returns a frame-stamped `TransientHandle`; the image layout is
  `UNDEFINED` right after acquire, so the first use must transition it. Framebuffers for transient
  attachments come from `RenderTargetTransient::framebuffer` (cached by render pass + views).
- Core attachments (HDR color, depth, gbuffer, offscreen) are owned by `ViewportState` / `RenderTargets`
  and are not pooled.
- Design and migration record: `Design/20260906_render_target_transient_design/` under
  `${RustRenderingDocPath}`.

## Contexts passed to render code

- `thyllore_vulkan_core::FrameRenderContext`: device, graphics resources, buffer registry, pipeline storage,
  image index. Immutable; what crate-level `record_*_pass` helpers take.
- `src/app/render_context.rs::RenderContext`: mutable GPU resources, builds `VulkanBackend`.
- `src/ecs/frame_context.rs::FrameContext`: `RenderContext` plus `World`, `AssetStorage`, time, frame slot,
  swapchain extent. What the ECS phase pipeline takes.
- `src/ecs/effect_context.rs::EffectContext`: instance, device, graphics resources, viewport extent and
  storage pool, HDR view, raytracing data, pass image states, `World`. What the effect `setup`,
  `after_overrides` (with `&RRRender`) and `on_viewport_resize` hooks take; `src/app/effect_hooks.rs` builds it.
- `src/ecs/pass_context.rs::PassContext`: device, graphics resources, buffer registry, pipelines, raytracing
  data, the viewport's core buffers, the transient pool and this frame's slot map, onion skin state, `World`,
  assets. What every `RenderPassNode` method takes (`prepare` mutably); `src/app/render_context.rs::build_pass_context`
  builds it per graph phase.

## Camera controls (`src/ecs/systems/camera_systems.rs`)

- Right drag: look (yaw / pitch); with WASD / QE while held: fly
- Alt + right drag: orbit around the target
- Middle (wheel) drag: pan
- Wheel: zoom toward the cursor

## Constants

- `MAX_FRAMES_IN_FLIGHT = 2` (`src/ecs/frame_context.rs`)
- `VALIDATION_ENABLED = cfg!(debug_assertions)`, layer `VK_LAYER_KHRONOS_validation`
  (`crates/thyllore-vulkan-core/src/core/instance.rs`)

## Model loading

Importers live in `crates/thyllore-importer-core` (glTF / FBX / PNG) and return model-core + anim-core
types. `src/ecs/systems/model_load_systems/` turns the result into `AssetStorage`
entries, GPU meshes (`GraphicsResources`) and acceleration structures. Sample models live under
`assets/models/<name>/`.

## Common issues

- Validation errors: run with `RUST_LOG=debug`; messages are logged through `log_error!` and appear in
  `log/log_0.txt`. Batch runs (`--batch-scene ... --batch-screenshot ...`) are the quickest reproduction.
- Objects dropped without `destroy()`: every Vulkan wrapper logs a warning from `Drop`. Batch runs exit
  without teardown, so these warnings at the very end of a batch log are expected; in the GUI they are bugs.
- Shader compilation errors: see `shaders.md` (`glslc` from VulkanSDK, run by `thyllore-vulkan-core/build.rs`).
- Descriptor written while in use: symptom is `vkUpdateDescriptorSets` validation errors or flicker one frame
  behind; the fix is a per-frame-slot set, see "Frame flow".
