use crate::ecs::component::MorphWeights;
use crate::ecs::systems::batch_run_systems::BatchAction;
use crate::ecs::systems::phases::event_dispatch::morph::MorphEvent;
use crate::ecs::world::World;
use thyllore_avatar_core::cloth_setup::{SubmeshKey, SubmeshRole, SubmeshSelector};

use super::chain_gen::*;
use super::material_texture::*;
use super::model::*;
use super::morph::*;
use super::spring::*;

use crate::asset::AssetStorage;
use crate::ecs::events::UiCommandQueue;
use crate::ecs::resource::{ClipLibrary, EntitySelection, OutputCommand, OutputQueue};
use crate::ecs::systems::clip_library_register_and_activate;
use crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test;
use thyllore_anim_core::editable::EditableAnimationClip;

#[test]
fn test_morph_weight_parses_channel_names_with_dots_and_colons() {
    let action = morph_weight_parse("morph_weight=vrc.v_aa:0.25")
        .expect("prefix matches")
        .expect("spec is valid");

    assert_eq!(
        format!("{:?}", action),
        "SetMorphWeight { channel: \"vrc.v_aa\", weight: 0.25 }"
    );
}

#[test]
fn test_morph_weight_rejects_malformed_specs() {
    assert!(morph_weight_parse("key_morph_weights").is_none());
    for spec in [
        "morph_weight=smile",
        "morph_weight=:0.5",
        "morph_weight=smile:x",
    ] {
        assert!(
            morph_weight_parse(spec).expect("prefix matches").is_err(),
            "{spec} must be rejected"
        );
    }
}

#[test]
fn test_morph_weight_reaches_every_morph_entity_by_channel_name() {
    let mut world = World::new();
    world.insert_resource(UiCommandQueue::default());
    let first = world.entity().with_name("first").build();
    let second = world.entity().with_name("second").build();
    world.insert_component(
        first,
        MorphWeights {
            weights: vec![0.0],
            clip_override: None,
        },
    );
    world.insert_component(
        second,
        MorphWeights {
            weights: vec![0.0],
            clip_override: None,
        },
    );

    SetMorphWeight {
        channel: "smile".to_string(),
        weight: 0.5,
    }
    .apply(&mut world);

    let sent: Vec<String> = world
        .resource_mut::<UiCommandQueue>()
        .drain()
        .map(|command| format!("{:?}", command))
        .collect();
    let expected: Vec<String> = [first, second]
        .into_iter()
        .map(|entity| {
            format!(
                "{:?}",
                MorphEvent::SetMorphWeight {
                    entity,
                    channel: "smile".to_string(),
                    weight: 0.5,
                }
            )
        })
        .collect();
    assert_eq!(sent, expected);
}

#[test]
fn test_named_actions_reject_empty_values() {
    assert!(capture_expression_parse("capture_expression=")
        .expect("prefix matches")
        .is_err());
    assert!(
        use_existing_bones_as_springs_parse("use_existing_bones_as_springs= ")
            .expect("prefix matches")
            .is_err()
    );
    assert!(
        use_existing_bones_as_springs_parse("use_existing_bones_as_springs=Head,min_joints=0")
            .expect("prefix matches")
            .is_err()
    );
    assert!(
        use_existing_bones_as_springs_parse("use_existing_bones_as_springs=Head,min_joints=3")
            .expect("prefix matches")
            .is_ok()
    );
}

#[test]
fn test_fit_body_colliders_parses_correct_format() {
    let action = fit_body_colliders_parse("fit_body_colliders=0.5,0.9,0.85,8")
        .expect("prefix matches")
        .expect("spec is valid");

    assert_eq!(
        format!("{:?}", action),
        "FitBodyColliders { params: CapsuleFitParams { min_weight: 0.5, radius_percentile: 0.9, radius_scale: 0.85, min_vertex_count: 8 } }"
    );
}

#[test]
fn test_fit_body_colliders_rejects_malformed_specs() {
    assert!(fit_body_colliders_parse("fit_body_colliders=0.5,0.9,0.85")
        .expect("prefix matches")
        .is_err());
    assert!(fit_body_colliders_parse("fit_body_colliders=0.5,0.9")
        .expect("prefix matches")
        .is_err());
    assert!(fit_body_colliders_parse("fit_body_colliders=a,0.9,0.85,8")
        .expect("prefix matches")
        .is_err());
}

#[test]
fn test_dump_spring_tails_parses_correct_format() {
    let action = dump_spring_tails_parse("dump_spring_tails=output.csv,60.0")
        .expect("prefix matches")
        .expect("spec is valid");

    assert_eq!(action.name(), "dump_spring_tails");
}

#[test]
fn test_dump_spring_tails_rejects_malformed_specs() {
    assert!(dump_spring_tails_parse("dump_spring_tails=output.csv")
        .expect("prefix matches")
        .is_err());
    assert!(dump_spring_tails_parse("dump_spring_tails=output.csv,abc")
        .expect("prefix matches")
        .is_err());
    assert!(dump_spring_tails_parse("dump_spring_tails=output.csv,0")
        .expect("prefix matches")
        .is_err());
    assert!(dump_spring_tails_parse("dump_spring_tails=output.csv,-1")
        .expect("prefix matches")
        .is_err());
}

#[test]
fn test_submesh_role_parses_submesh_and_whole_mesh() {
    let submesh = submesh_role_spec_parse("hair:Body/Hair_mat").expect("spec is valid");
    assert_eq!(submesh.role, SubmeshRole::Hair);
    assert_eq!(
        submesh.target,
        SubmeshSelector::Submesh(SubmeshKey {
            mesh: "Body".to_string(),
            material: "Hair_mat".to_string(),
        })
    );

    let whole_mesh = submesh_role_spec_parse("garment:Cloth_skirt").expect("spec is valid");
    assert_eq!(whole_mesh.role, SubmeshRole::Garment);
    assert_eq!(
        whole_mesh.target,
        SubmeshSelector::Mesh("Cloth_skirt".to_string())
    );
}

#[test]
fn test_submesh_role_rejects_malformed_specs() {
    assert!(submesh_role_parse("submesh_role=fur:Body/x")
        .expect("prefix matches")
        .is_err());
    assert!(submesh_role_parse("submesh_role=skin")
        .expect("prefix matches")
        .is_err());
}

#[test]
fn test_fit_spring_params_parses_correct_format() {
    let action: Box<dyn BatchAction> =
        fit_spring_params_parse("fit_spring_params=reference.csv,30.0,1.0,100,0.001")
            .expect("prefix matches")
            .expect("spec is valid");

    assert_eq!(action.name(), "fit_spring_params");
}

#[test]
fn test_fit_spring_params_rejects_insufficient_elements() {
    assert!(
        fit_spring_params_parse("fit_spring_params=reference.csv,30.0")
            .expect("prefix matches")
            .is_err()
    );
}

#[test]
fn test_hide_covered_skin_parses_correct_format() {
    let result = hide_covered_skin_parse("hide_covered_skin=0.5,45.0,8,0.5");
    assert!(result.is_some());
    let action: Box<dyn BatchAction> = result.unwrap().unwrap();
    assert_eq!(action.name(), "hide_covered_skin");
}

#[test]
fn test_hide_covered_skin_rejects_out_of_range() {
    assert!(hide_covered_skin_parse("hide_covered_skin=0.0,45.0,8,0.5")
        .expect("prefix matches")
        .is_err());
    assert!(hide_covered_skin_parse("hide_covered_skin=0.5,91.0,8,0.5")
        .expect("prefix matches")
        .is_err());
    assert!(hide_covered_skin_parse("hide_covered_skin=0.5,45.0,0,0.5")
        .expect("prefix matches")
        .is_err());
    assert!(hide_covered_skin_parse("hide_covered_skin=0.5,45.0,8,1.5")
        .expect("prefix matches")
        .is_err());
}

#[test]
fn test_generate_chain_bones_parses_submesh_root_and_settings() {
    let action = generate_chain_bones_parse(
        "generate_chain_bones=garment/cloth,Spine,joint_count=3,column_count=2",
    )
    .expect("prefix matches")
    .expect("spec is valid");
    assert_eq!(action.name(), "generate_chain_bones");

    let defaults_only = generate_chain_bones_parse("generate_chain_bones=garment/cloth,Spine")
        .expect("prefix matches");
    assert!(defaults_only.is_ok());

    let whole_mesh =
        generate_chain_bones_parse("generate_chain_bones=garment,Spine").expect("prefix matches");
    assert!(whole_mesh.is_ok());
}

#[test]
fn test_generate_chain_bones_takes_the_attachment_among_the_settings() {
    let ring_on_head = generate_chain_bones_parse(
        "generate_chain_bones=hair/strands,Head,joint_count=3,attachment=ring",
    )
    .expect("prefix matches")
    .expect("spec is valid");
    assert_eq!(ring_on_head.name(), "generate_chain_bones");

    for spec in [
        "generate_chain_bones=hair/strands,Head,attachment=hat",
        "generate_chain_bones=hair/strands,Head,attachment=cap,attachment=ring",
    ] {
        assert!(
            generate_chain_bones_parse(spec)
                .expect("prefix matches")
                .is_err(),
            "{spec}"
        );
    }
}

#[test]
fn test_generate_chain_bones_rejects_malformed_specs() {
    for spec in [
        "generate_chain_bones=garment/cloth,,joint_count=3",
        "generate_chain_bones=garment/cloth,spine,joint_count=0",
        "generate_chain_bones=garment/cloth,spine,joints=3",
        "generate_chain_bones=,spine",
    ] {
        assert!(
            generate_chain_bones_parse(spec)
                .expect("prefix matches")
                .is_err(),
            "{spec}"
        );
    }
}

#[test]
fn test_dump_skinned_vertices_parses_correct_format() {
    let action = dump_skinned_vertices_parse("dump_skinned_vertices=output.csv,60.0,Body/Skin")
        .expect("prefix matches")
        .expect("spec is valid");

    assert_eq!(action.name(), "dump_skinned_vertices");
}

#[test]
fn test_dump_skinned_vertices_rejects_malformed_specs() {
    assert!(
        dump_skinned_vertices_parse("dump_skinned_vertices=output.csv,60.0")
            .expect("prefix matches")
            .is_err()
    );
    assert!(
        dump_skinned_vertices_parse("dump_skinned_vertices=output.csv,abc,Body/Skin")
            .expect("prefix matches")
            .is_err()
    );
    assert!(
        dump_skinned_vertices_parse("dump_skinned_vertices=output.csv,0,Body/Skin")
            .expect("prefix matches")
            .is_err()
    );
    assert!(
        dump_skinned_vertices_parse("dump_skinned_vertices=output.csv,60.0,Bare")
            .expect("prefix matches")
            .is_err()
    );
}

#[test]
fn test_assign_material_texture_splits_material_and_file() {
    let action = assign_material_texture_spec_parse("skin: Textures/skin.png").expect("valid spec");

    assert_eq!(
        format!("{:?}", action),
        "AssignMaterialTexture { material: \"skin\", texture_file: \"Textures/skin.png\" }"
    );
}

#[test]
fn test_assign_material_texture_rejects_malformed_specs() {
    assert!(assign_material_texture_parse("save_material_textures").is_none());
    for spec in ["skin", ":skin.png", "skin:"] {
        assert!(assign_material_texture_spec_parse(spec).is_err(), "{spec}");
    }
}

#[test]
fn test_export_clip_fbx_parses_clip_name_and_path() {
    let action = export_clip_fbx_spec_parse("heave: out/heave.fbx").expect("valid spec");

    assert_eq!(action.clip_name, "heave");
    assert_eq!(action.path, std::path::PathBuf::from("out/heave.fbx"));
}

#[test]
fn test_export_clip_fbx_keeps_colons_in_the_clip_name() {
    let action = export_clip_fbx_spec_parse("Armature:Take 001:out.fbx").expect("valid spec");

    assert_eq!(action.clip_name, "Armature:Take 001");
    assert_eq!(action.path, std::path::PathBuf::from("out.fbx"));
}

#[test]
fn test_export_clip_fbx_exports_the_edited_models_clip_when_models_share_a_clip_name() {
    let mut world = World::new();
    let mut assets = AssetStorage::new();
    world.insert_resource(ClipLibrary::new());
    world.insert_resource(EntitySelection::default());
    world.insert_resource(OutputQueue::default());
    let mut spawn_model_with_take = |world: &mut World| {
        let model = spawn_loaded_model_for_test(world, "model.fbx");
        let take = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            "take",
            EditableAnimationClip::new(0),
        );
        world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(take, model);
        (model, take)
    };
    spawn_model_with_take(&mut world);
    let (edited_model, edited_models_take) = spawn_model_with_take(&mut world);
    let exported_clips = |world: &mut World| {
        export_clip_fbx_spec_parse("take:out.fbx")
            .expect("valid spec")
            .apply(world);
        world
            .resource_mut::<OutputQueue>()
            .take()
            .into_iter()
            .map(|command| match command {
                OutputCommand::ExportClipFbx { source_id, .. } => source_id,
                other => panic!("unexpected output command {:?}", other),
            })
            .collect::<Vec<_>>()
    };

    assert!(exported_clips(&mut world).is_empty());

    world.resource_mut::<EntitySelection>().selected_entity = Some(edited_model);
    assert_eq!(exported_clips(&mut world), vec![edited_models_take]);
}

#[test]
fn test_export_clip_fbx_exports_a_user_clip_and_never_a_clip_of_another_model() {
    let mut world = World::new();
    let mut assets = AssetStorage::new();
    world.insert_resource(ClipLibrary::new());
    world.insert_resource(EntitySelection::default());
    world.insert_resource(OutputQueue::default());
    let mut register_clip = |world: &mut World, name: &str| {
        clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            name,
            EditableAnimationClip::new(0),
        )
    };
    let edited_model = spawn_loaded_model_for_test(&mut world, "edited.fbx");
    let other_model = spawn_loaded_model_for_test(&mut world, "other.fbx");
    let user_clip = register_clip(&mut world, "user take");
    let other_models_clip = register_clip(&mut world, "other take");
    world
        .resource_mut::<ClipLibrary>()
        .adopt_clip_of_model(other_models_clip, other_model);
    world.resource_mut::<EntitySelection>().selected_entity = Some(edited_model);
    let exported_clips = |world: &mut World, spec: &str| {
        export_clip_fbx_spec_parse(spec)
            .expect("valid spec")
            .apply(world);
        world
            .resource_mut::<OutputQueue>()
            .take()
            .into_iter()
            .map(|command| match command {
                OutputCommand::ExportClipFbx { source_id, .. } => source_id,
                other => panic!("unexpected output command {:?}", other),
            })
            .collect::<Vec<_>>()
    };

    assert_eq!(
        exported_clips(&mut world, "user take:out.fbx"),
        vec![user_clip]
    );
    assert!(exported_clips(&mut world, "other take:out.fbx").is_empty());
}

#[cfg(windows)]
#[test]
fn test_export_clip_fbx_keeps_a_drive_letter_after_a_spaced_separator() {
    let action = export_clip_fbx_spec_parse(r"take: C:\out\take.fbx").expect("valid spec");

    assert_eq!(action.clip_name, "take");
    assert_eq!(action.path, std::path::PathBuf::from(r"C:\out\take.fbx"));
}

#[test]
fn test_export_clip_fbx_rejects_malformed_specs() {
    for spec in ["", "heave", "heave:", ":out/heave.fbx"] {
        assert!(export_clip_fbx_spec_parse(spec).is_err(), "spec '{spec}'");
    }
}

#[test]
fn test_export_clip_fbx_queues_nothing_for_an_unknown_clip() {
    let mut world = World::new();
    world.insert_resource(ClipLibrary::default());
    world.insert_resource(OutputQueue::default());

    export_clip_fbx_spec_parse("missing:out.fbx")
        .expect("valid spec")
        .apply(&mut world);

    assert!(world.resource_mut::<OutputQueue>().take().is_empty());
}
