mod clip_request;
mod clips;
mod detach;
mod entities;
mod gpu;
mod length_scale;
mod placement;
mod release;
mod reload;
mod replace;
mod scene_model;
mod source;

pub use detach::{
    attach_entity_trees, check_entity_trees_attachable, collect_entity_trees,
    destroy_detached_entities, detach_entity_trees, find_clips_leaving_with,
};
pub use release::deselect_entities;
pub(crate) use replace::append_meshes_to_entity;
pub use scene_model::describe_model_load;
#[cfg(feature = "auto-rig")]
pub use scene_model::load_generated_mesh;
pub use scene_model::load_scene_model;
#[cfg(test)]
pub(crate) use source::spawn_loaded_model_for_test;
pub use source::{
    confirm_model_load_request, find_active_model_component, find_active_model_component_mut,
    find_active_model_entity, find_active_model_file, find_active_model_nodes,
    find_active_model_with, find_model_entity_holding, has_model_glb, is_active_model_gltf,
    is_model_load_pending, loaded_model_entities, model_mesh_assets, model_mesh_indices,
    model_sidecar_base, read_active_gltf_model, read_model_glb, request_model_reload,
    spawn_model_source,
};
