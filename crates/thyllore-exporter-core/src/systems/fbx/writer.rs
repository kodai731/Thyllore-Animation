use std::io::{Seek, Write};

use fbxcel::low::v7400::ArrayAttributeEncoding;
use fbxcel::writer::v7400::binary::{FbxFooter, Writer};

/// Every array is zlib-compressed, as the FBX SDK writes them.
pub(crate) const ARRAY_ENCODING: Option<ArrayAttributeEncoding> =
    Some(ArrayAttributeEncoding::Zlib);

use crate::fbx_animation::{
    write_anim_curve, write_anim_curve_node, write_anim_layer, write_anim_stack, write_bone_model,
    write_connections, write_documents, write_global_settings, write_header_extension,
    write_node_attribute, write_object_type, write_property_f64, write_property_f64x3,
    write_references, FbxWriteResult,
};

use crate::components::fbx::*;
use crate::systems::fbx::file_identity::{FileIdentity, DEFAULT_CREATION_TIME};

pub(crate) fn write_full_definitions<W: Write + Seek>(
    writer: &mut Writer<W>,
    data: &FullFbxExportData,
) -> FbxWriteResult<()> {
    let model_count = data.anim_data.bones.len() as i32 + data.mesh_models.len() as i32;
    let node_attribute_count = data
        .anim_data
        .bones
        .iter()
        .filter(|b| b.node_attribute_uid.is_some())
        .count() as i32;
    let blend_shape_channel_count: i32 = data
        .blend_shapes
        .iter()
        .map(|b| b.channels.len() as i32)
        .sum();
    let geometry_count = data.geometries.len() as i32 + blend_shape_channel_count;
    let material_count = data.materials.len() as i32;
    let texture_count = data.textures.len() as i32;
    let video_count = data.textures.len() as i32;
    let deformer_count = data.skins.len() as i32 + data.blend_shapes.len() as i32;
    let sub_deformer_count: i32 = data
        .skins
        .iter()
        .map(|s| s.clusters.len() as i32)
        .sum::<i32>()
        + blend_shape_channel_count;
    let curve_node_count = data.anim_data.curve_nodes.len() as i32;
    let curve_count = data.anim_data.curves.len() as i32;

    let total = 1
        + model_count
        + node_attribute_count
        + geometry_count
        + material_count
        + texture_count
        + video_count
        + deformer_count
        + sub_deformer_count
        + 1
        + 1
        + curve_node_count
        + curve_count;

    drop(writer.new_node("Definitions")?);

    {
        let mut attrs = writer.new_node("Version")?;
        attrs.append_i32(100)?;
        drop(attrs);
        writer.close_node()?;
    }

    {
        let mut attrs = writer.new_node("Count")?;
        attrs.append_i32(total)?;
        drop(attrs);
        writer.close_node()?;
    }

    write_object_type(writer, "GlobalSettings", 1)?;
    write_object_type(writer, "Model", model_count)?;

    if node_attribute_count > 0 {
        write_object_type(writer, "NodeAttribute", node_attribute_count)?;
    }

    if geometry_count > 0 {
        write_object_type(writer, "Geometry", geometry_count)?;
    }
    if material_count > 0 {
        write_object_type(writer, "Material", material_count)?;
    }
    if texture_count > 0 {
        write_object_type(writer, "Texture", texture_count)?;
    }
    if video_count > 0 {
        write_object_type(writer, "Video", video_count)?;
    }
    if deformer_count > 0 {
        write_object_type(writer, "Deformer", deformer_count + sub_deformer_count)?;
    }

    write_object_type(writer, "AnimationStack", 1)?;
    write_object_type(writer, "AnimationLayer", 1)?;

    if curve_node_count > 0 {
        write_object_type(writer, "AnimationCurveNode", curve_node_count)?;
    }
    if curve_count > 0 {
        write_object_type(writer, "AnimationCurve", curve_count)?;
    }

    writer.close_node()?;
    Ok(())
}

pub(crate) fn write_mesh_model<W: Write + Seek>(
    writer: &mut Writer<W>,
    mesh: &FbxMeshModelExport,
) -> FbxWriteResult<()> {
    let fbx_name = format!("{}\x00\x01Model", mesh.name);
    let mut attrs = writer.new_node("Model")?;
    attrs.append_i64(mesh.uid)?;
    attrs.append_string_direct(&fbx_name)?;
    attrs.append_string_direct("Mesh")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(232)?;
        drop(va);
        writer.close_node()?;
    }

    drop(writer.new_node("Properties70")?);
    write_property_f64x3(
        writer,
        "Lcl Translation",
        "Lcl Translation",
        "",
        "A",
        mesh.translation[0],
        mesh.translation[1],
        mesh.translation[2],
    )?;
    write_property_f64x3(
        writer,
        "Lcl Rotation",
        "Lcl Rotation",
        "",
        "A",
        mesh.rotation[0],
        mesh.rotation[1],
        mesh.rotation[2],
    )?;
    write_property_f64x3(
        writer,
        "Lcl Scaling",
        "Lcl Scaling",
        "",
        "A",
        mesh.scaling[0],
        mesh.scaling[1],
        mesh.scaling[2],
    )?;
    writer.close_node()?;

    writer.close_node()?;
    Ok(())
}

pub(crate) fn write_geometry<W: Write + Seek>(
    writer: &mut Writer<W>,
    geo: &FbxGeometryExport,
    has_material: bool,
) -> FbxWriteResult<()> {
    let fbx_name = format!("\x00\x01Geometry");
    let mut attrs = writer.new_node("Geometry")?;
    attrs.append_i64(geo.uid)?;
    attrs.append_string_direct(&fbx_name)?;
    attrs.append_string_direct("Mesh")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Vertices")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, geo.positions.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("PolygonVertexIndex")?;
        va.append_arr_i32_from_iter(ARRAY_ENCODING, geo.polygon_vertex_index.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    if !geo.normals.is_empty() {
        write_layer_element_normal(writer, &geo.normals)?;
    }

    if !geo.uv_values.is_empty() {
        write_layer_element_uv(writer, &geo.uv_values)?;
    }

    if has_material {
        write_layer_element_material(writer)?;
    }

    if !geo.normals.is_empty() || !geo.uv_values.is_empty() || has_material {
        write_layer(
            writer,
            !geo.normals.is_empty(),
            !geo.uv_values.is_empty(),
            has_material,
        )?;
    }

    writer.close_node()?;
    Ok(())
}

pub(crate) fn write_layer_element_normal<W: Write + Seek>(
    writer: &mut Writer<W>,
    normals: &[f64],
) -> FbxWriteResult<()> {
    drop(writer.new_node("LayerElementNormal")?);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(101)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Name")?;
        va.append_string_direct("")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("MappingInformationType")?;
        va.append_string_direct("ByVertice")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("ReferenceInformationType")?;
        va.append_string_direct("Direct")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Normals")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, normals.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_layer_element_uv<W: Write + Seek>(
    writer: &mut Writer<W>,
    uv_values: &[f64],
) -> FbxWriteResult<()> {
    drop(writer.new_node("LayerElementUV")?);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(101)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Name")?;
        va.append_string_direct("UVMap")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("MappingInformationType")?;
        va.append_string_direct("ByVertice")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("ReferenceInformationType")?;
        va.append_string_direct("Direct")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("UV")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, uv_values.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_layer_element_material<W: Write + Seek>(writer: &mut Writer<W>) -> FbxWriteResult<()> {
    drop(writer.new_node("LayerElementMaterial")?);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(101)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Name")?;
        va.append_string_direct("")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("MappingInformationType")?;
        va.append_string_direct("AllSame")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("ReferenceInformationType")?;
        va.append_string_direct("IndexToDirect")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Materials")?;
        va.append_arr_i32_from_iter(ARRAY_ENCODING, [0].iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_layer<W: Write + Seek>(
    writer: &mut Writer<W>,
    has_normal: bool,
    has_uv: bool,
    has_material: bool,
) -> FbxWriteResult<()> {
    drop(writer.new_node("Layer")?);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(100)?;
        drop(va);
        writer.close_node()?;
    }

    if has_normal {
        drop(writer.new_node("LayerElement")?);

        {
            let mut va = writer.new_node("Type")?;
            va.append_string_direct("LayerElementNormal")?;
            drop(va);
            writer.close_node()?;
        }

        {
            let mut va = writer.new_node("TypedIndex")?;
            va.append_i32(0)?;
            drop(va);
            writer.close_node()?;
        }

        writer.close_node()?;
    }

    if has_uv {
        drop(writer.new_node("LayerElement")?);

        {
            let mut va = writer.new_node("Type")?;
            va.append_string_direct("LayerElementUV")?;
            drop(va);
            writer.close_node()?;
        }

        {
            let mut va = writer.new_node("TypedIndex")?;
            va.append_i32(0)?;
            drop(va);
            writer.close_node()?;
        }

        writer.close_node()?;
    }

    if has_material {
        drop(writer.new_node("LayerElement")?);

        {
            let mut va = writer.new_node("Type")?;
            va.append_string_direct("LayerElementMaterial")?;
            drop(va);
            writer.close_node()?;
        }

        {
            let mut va = writer.new_node("TypedIndex")?;
            va.append_i32(0)?;
            drop(va);
            writer.close_node()?;
        }

        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_material<W: Write + Seek>(
    writer: &mut Writer<W>,
    mat: &FbxMaterialExport,
) -> FbxWriteResult<()> {
    let fbx_name = format!("{}\x00\x01Material", mat.name);
    let mut attrs = writer.new_node("Material")?;
    attrs.append_i64(mat.uid)?;
    attrs.append_string_direct(&fbx_name)?;
    attrs.append_string_direct("")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(102)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("ShadingModel")?;
        va.append_string_direct("phong")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("MultiLayer")?;
        va.append_i32(0)?;
        drop(va);
        writer.close_node()?;
    }

    drop(writer.new_node("Properties70")?);

    write_property_f64x3(
        writer,
        "DiffuseColor",
        "Color",
        "",
        "A",
        mat.diffuse_color[0],
        mat.diffuse_color[1],
        mat.diffuse_color[2],
    )?;

    write_property_f64(writer, "DiffuseFactor", "Number", "", "A", 1.0)?;
    write_property_f64(writer, "Opacity", "Number", "", "A", 1.0)?;

    write_property_f64x3(
        writer,
        "AmbientColor",
        "Color",
        "",
        "A",
        mat.diffuse_color[0],
        mat.diffuse_color[1],
        mat.diffuse_color[2],
    )?;

    write_property_f64x3(writer, "SpecularColor", "Color", "", "A", 0.9, 0.9, 0.9)?;

    write_property_f64(writer, "Shininess", "Number", "", "A", 20.0)?;
    write_property_f64(writer, "ShininessExponent", "Number", "", "A", 20.0)?;

    writer.close_node()?;

    writer.close_node()?;
    Ok(())
}

fn write_texture<W: Write + Seek>(
    writer: &mut Writer<W>,
    tex: &FbxTextureExport,
) -> FbxWriteResult<()> {
    let fbx_name = format!("\x00\x01Texture");
    let mut attrs = writer.new_node("Texture")?;
    attrs.append_i64(tex.texture_uid)?;
    attrs.append_string_direct(&fbx_name)?;
    attrs.append_string_direct("")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Type")?;
        va.append_string_direct("TextureDiffuse")?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("FileName")?;
        va.append_string_direct(&tex.filename)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("RelativeFilename")?;
        va.append_string_direct(&tex.relative_filename)?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_video<W: Write + Seek>(
    writer: &mut Writer<W>,
    tex: &FbxTextureExport,
) -> FbxWriteResult<()> {
    let fbx_name = format!("\x00\x01Video");
    let mut attrs = writer.new_node("Video")?;
    attrs.append_i64(tex.video_uid)?;
    attrs.append_string_direct(&fbx_name)?;
    attrs.append_string_direct("Clip")?;
    drop(attrs);

    {
        let mut va = writer.new_node("FileName")?;
        va.append_string_direct(&tex.filename)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("RelativeFilename")?;
        va.append_string_direct(&tex.relative_filename)?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_skin_deformer<W: Write + Seek>(
    writer: &mut Writer<W>,
    skin: &FbxSkinExport,
) -> FbxWriteResult<()> {
    let mut attrs = writer.new_node("Deformer")?;
    attrs.append_i64(skin.skin_uid)?;
    attrs.append_string_direct("\x00\x01Deformer")?;
    attrs.append_string_direct("Skin")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(101)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Link_DeformAcuracy")?;
        va.append_f64(50.0)?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_cluster<W: Write + Seek>(
    writer: &mut Writer<W>,
    cluster: &FbxClusterExport,
) -> FbxWriteResult<()> {
    let mut attrs = writer.new_node("Deformer")?;
    attrs.append_i64(cluster.uid)?;
    attrs.append_string_direct("\x00\x01SubDeformer")?;
    attrs.append_string_direct("Cluster")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(100)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Indexes")?;
        va.append_arr_i32_from_iter(ARRAY_ENCODING, cluster.indices.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Weights")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, cluster.weights.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Transform")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, cluster.transform.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("TransformLink")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, cluster.transform_link.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_blend_shape_deformer<W: Write + Seek>(
    writer: &mut Writer<W>,
    blend_shape: &FbxBlendShapeExport,
) -> FbxWriteResult<()> {
    let mut attrs = writer.new_node("Deformer")?;
    attrs.append_i64(blend_shape.deformer_uid)?;
    attrs.append_string_direct("\x00\x01Deformer")?;
    attrs.append_string_direct("BlendShape")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(100)?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_blend_shape_channel<W: Write + Seek>(
    writer: &mut Writer<W>,
    channel: &FbxBlendShapeChannelExport,
) -> FbxWriteResult<()> {
    let mut attrs = writer.new_node("Deformer")?;
    attrs.append_i64(channel.channel_uid)?;
    attrs.append_string_direct(&format!("{}\x00\x01SubDeformer", channel.name))?;
    attrs.append_string_direct("BlendShapeChannel")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(100)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("DeformPercent")?;
        va.append_f64(0.0)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("FullWeights")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, [100.0_f64])?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_shape_geometry<W: Write + Seek>(
    writer: &mut Writer<W>,
    channel: &FbxBlendShapeChannelExport,
) -> FbxWriteResult<()> {
    let mut attrs = writer.new_node("Geometry")?;
    attrs.append_i64(channel.shape_uid)?;
    attrs.append_string_direct(&format!("{}S\x00\x01Geometry", channel.name))?;
    attrs.append_string_direct("Shape")?;
    drop(attrs);

    {
        let mut va = writer.new_node("Version")?;
        va.append_i32(100)?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Indexes")?;
        va.append_arr_i32_from_iter(ARRAY_ENCODING, channel.indexes.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    {
        let mut va = writer.new_node("Vertices")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, channel.vertices.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    if !channel.normals.is_empty() {
        let mut va = writer.new_node("Normals")?;
        va.append_arr_f64_from_iter(ARRAY_ENCODING, channel.normals.iter().copied())?;
        drop(va);
        writer.close_node()?;
    }

    writer.close_node()?;
    Ok(())
}

fn write_full_objects<W: Write + Seek>(
    writer: &mut Writer<W>,
    data: &FullFbxExportData,
) -> FbxWriteResult<()> {
    drop(writer.new_node("Objects")?);

    for bone in &data.anim_data.bones {
        write_bone_model(writer, bone)?;
    }

    for bone in &data.anim_data.bones {
        write_node_attribute(writer, bone)?;
    }

    let has_material = !data.materials.is_empty();
    for geo in &data.geometries {
        write_geometry(writer, geo, has_material)?;
    }

    for mesh_model in &data.mesh_models {
        write_mesh_model(writer, mesh_model)?;
    }

    for material in &data.materials {
        write_material(writer, material)?;
    }

    for texture in &data.textures {
        write_texture(writer, texture)?;
        write_video(writer, texture)?;
    }

    for skin in &data.skins {
        write_skin_deformer(writer, skin)?;
        for cluster in &skin.clusters {
            write_cluster(writer, cluster)?;
        }
    }

    for blend_shape in &data.blend_shapes {
        write_blend_shape_deformer(writer, blend_shape)?;
        for channel in &blend_shape.channels {
            write_blend_shape_channel(writer, channel)?;
            write_shape_geometry(writer, channel)?;
        }
    }

    write_anim_stack(writer, &data.anim_data)?;
    write_anim_layer(writer, data.anim_data.layer_uid)?;

    for cn in &data.anim_data.curve_nodes {
        write_anim_curve_node(writer, cn)?;
    }

    for curve in &data.anim_data.curves {
        write_anim_curve(writer, curve)?;
    }

    writer.close_node()?;
    Ok(())
}

pub(crate) fn write_full_fbx_binary<W: Write + Seek>(
    mut writer: Writer<W>,
    data: &FullFbxExportData,
) -> FbxWriteResult<()> {
    let identity = FileIdentity::from_creation_time(DEFAULT_CREATION_TIME);
    write_header_extension(&mut writer)?;
    crate::fbx_animation::write_top_level_nodes(&mut writer, &identity)?;
    let unit_scale_factor = (data.unit_scale * 100.0) as f64;
    write_global_settings(
        &mut writer,
        data.anim_data.duration_ktime,
        &data.anim_data.axes,
        data.anim_data.fps,
        unit_scale_factor,
    )?;
    write_documents(&mut writer, data.anim_data.document_uid)?;
    write_references(&mut writer)?;
    write_full_definitions(&mut writer, data)?;
    write_full_objects(&mut writer, data)?;
    write_connections(&mut writer, &data.anim_data)?;
    writer.finalize_and_flush(&FbxFooter {
        unknown1: Some(&identity.footer_id),
        ..Default::default()
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::exported_clip::ExportedClip;
    use crate::systems::fbx::build::build_full_export_data;
    use fbxcel::low::FbxVersion;
    use thyllore_anim_core::editable::EditableAnimationClip;

    fn load_test_humanoid_for_roundtrip() -> (
        thyllore_file_format_core::fbx::FbxModel,
        thyllore_anim_core::Skeleton,
        EditableAnimationClip,
    ) {
        let path: &str = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/models/test_humanoid/test_humanoid.fbx"
        );

        let fbx_model =
            thyllore_importer_core::fbx::load_fbx_with_ufbx(path).expect("Failed to load FBX");
        let (load_result, _) = thyllore_importer_core::fbx::load_fbx_to_graphics_resources(path)
            .expect("Failed to load graphics");

        let skeleton = load_result
            .animation_system
            .get_skeleton(0)
            .expect("No skeleton")
            .clone();

        let clip = if let Some(source_clip) = load_result.clips.first() {
            let bone_names: std::collections::HashMap<u32, String> = skeleton
                .bones
                .iter()
                .enumerate()
                .map(|(i, b)| (i as u32, b.name.clone()))
                .collect();
            thyllore_anim_core::editable::clip_from_animation(1, source_clip, &bone_names)
        } else {
            let hips_bone_id = skeleton
                .bone_name_to_id
                .get("Hips")
                .expect("skeleton has no Hips bone");
            let mut clip = EditableAnimationClip::new(1);
            clip.add_track(*hips_bone_id, "Hips".to_string());
            clip
        };

        (fbx_model, skeleton, clip)
    }

    #[test]
    fn full_exported_fbx_has_file_id() {
        let (fbx_model, skeleton, clip) = load_test_humanoid_for_roundtrip();

        let export_path = std::path::Path::new("assets/exports/test_file_id.fbx");
        let exported_clip = ExportedClip {
            name: "take".to_string(),
            clip,
        };
        let data = build_full_export_data(&fbx_model, Some(&exported_clip), &skeleton, export_path)
            .expect("build_full_export_data failed");

        let mut buf = Vec::new();
        let writer = Writer::new(std::io::Cursor::new(&mut buf), FbxVersion::V7_4).unwrap();
        write_full_fbx_binary(writer, &data).unwrap();

        let mut parser = match fbxcel::pull_parser::any::AnyParser::from_seekable_reader(
            std::io::Cursor::new(&buf),
        )
        .unwrap()
        {
            fbxcel::pull_parser::any::AnyParser::V7400(parser) => parser,
            _ => panic!("exported FBX is not v7400"),
        };
        let mut node_path: Vec<String> = Vec::new();
        let mut top_level_names: Vec<String> = Vec::new();
        loop {
            match parser.next_event().unwrap() {
                fbxcel::pull_parser::v7400::Event::StartNode(start) => {
                    let name = start.name().to_owned();
                    if node_path.is_empty() {
                        top_level_names.push(name.clone());
                    }
                    node_path.push(name);
                }
                fbxcel::pull_parser::v7400::Event::EndNode => {
                    node_path.pop();
                }
                fbxcel::pull_parser::v7400::Event::EndFbx(_) => break,
            }
        }

        assert!(
            top_level_names.iter().any(|name| name == "FileId"),
            "top-level FileId missing in full export, got {:?}",
            top_level_names
        );
        assert!(
            top_level_names.iter().any(|name| name == "CreationTime"),
            "top-level CreationTime missing in full export, got {:?}",
            top_level_names
        );
    }
}
