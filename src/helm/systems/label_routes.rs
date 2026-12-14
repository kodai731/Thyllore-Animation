//! Embeds the labels the engine declares for a route (the pose table's motions, spring
//! generation) so each of those routes becomes a block of the exemplar index.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thyllore_avatar_core::motion::seed::PoseTable;

use crate::helm::components::route::Route;
use crate::helm::components::tool_call::SpringTarget;
use crate::helm::systems::normalize::normalize_utterance;
use crate::helm::systems::router::ExemplarIndex;

#[derive(Clone, Debug, PartialEq)]
pub struct LabelBlock {
    pub route: Route,
    pub labels: Vec<String>,
}

pub fn motion_label_blocks(table: &'static PoseTable) -> Vec<LabelBlock> {
    table
        .motions()
        .iter()
        .map(|motion| LabelBlock {
            route: Route::ComposeMotion(motion.name.as_str()),
            labels: motion.labels.clone(),
        })
        .collect()
}

const SPRING_LABELS_JSON: &str = include_str!("../data/spring_labels.json");
const UNSUPPORTED_LABELS_KEY: &str = "unsupported";

/// One block per spring target, then the spring requests helm has no tool for as an
/// `EscapeAnchor` block, so they outrank the generation labels they resemble.
pub fn spring_label_blocks() -> Result<Vec<LabelBlock>, String> {
    let mut labels_by_target: BTreeMap<String, Vec<String>> =
        serde_json::from_str(SPRING_LABELS_JSON)
            .map_err(|e| format!("spring_labels.json is not a map of label lists: {e}"))?;

    let mut blocks: Vec<LabelBlock> = SpringTarget::ALL
        .iter()
        .map(|target| LabelBlock {
            route: Route::GenerateSprings(*target),
            labels: labels_by_target.remove(target.as_str()).unwrap_or_default(),
        })
        .collect();
    blocks.push(LabelBlock {
        route: Route::EscapeAnchor,
        labels: labels_by_target
            .remove(UNSUPPORTED_LABELS_KEY)
            .unwrap_or_default(),
    });

    match labels_by_target.keys().next() {
        Some(unknown) => Err(format!(
            "spring_labels.json names an unknown label group '{unknown}'"
        )),
        None => Ok(blocks),
    }
}

/// Appends one block per route that has labels, each label normalized like an utterance and
/// encoded on its own by `encode`, the way the utterance it must match is encoded.
pub fn append_label_routes(
    index: &mut ExemplarIndex,
    blocks: &[LabelBlock],
    mut encode: impl FnMut(&str) -> anyhow::Result<Vec<f32>>,
) -> Result<(), String> {
    for block in blocks {
        if block.labels.is_empty() {
            continue;
        }
        let vectors = block
            .labels
            .iter()
            .map(|label| encode(&normalize_utterance(label)))
            .collect::<anyhow::Result<Vec<Vec<f32>>>>()
            .map_err(|e| {
                format!(
                    "failed to encode labels of route '{}': {e}",
                    block.route.id()
                )
            })?;
        index
            .append_route(block.route, &vectors)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub const LABEL_CACHE_FILENAME: &str = "motion_label_vectors.json";

/// One encoder's label vectors, keyed by normalized label and valid while `fingerprint` (the
/// encoder's files) is unchanged.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LabelVectorCache {
    fingerprint: String,
    vectors: BTreeMap<String, Vec<f32>>,
}

impl LabelVectorCache {
    /// A missing, unreadable or stale file reads as an empty cache, so every label is encoded.
    pub fn read(path: &Path, fingerprint: &str) -> Self {
        let cached = std::fs::read_to_string(path)
            .ok()
            .and_then(|json| serde_json::from_str::<Self>(&json).ok());
        match cached {
            Some(cache) if cache.fingerprint == fingerprint => cache,
            _ => Self {
                fingerprint: fingerprint.to_string(),
                vectors: BTreeMap::new(),
            },
        }
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, serde_json::to_string(self)?)
    }
}

/// `append_label_routes` that encodes only the labels `cached` lacks; the returned cache
/// holds exactly the labels the blocks have now.
pub fn append_label_routes_cached(
    index: &mut ExemplarIndex,
    blocks: &[LabelBlock],
    cached: &LabelVectorCache,
    mut encode: impl FnMut(&str) -> anyhow::Result<Vec<f32>>,
) -> Result<LabelVectorCache, String> {
    let mut refreshed = LabelVectorCache {
        fingerprint: cached.fingerprint.clone(),
        vectors: BTreeMap::new(),
    };
    append_label_routes(index, blocks, |label| {
        let vector = match cached.vectors.get(label) {
            Some(vector) => vector.clone(),
            None => encode(label)?,
        };
        refreshed.vectors.insert(label.to_string(), vector.clone());
        Ok(vector)
    })?;
    Ok(refreshed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helm::components::route::HelmMode;
    use crate::helm::systems::router::rank_routes;

    const DIMENSIONS: usize = 4;

    fn unit(values: [f32; DIMENSIONS]) -> Vec<f32> {
        let length = values.iter().map(|v| v * v).sum::<f32>().sqrt();
        values.iter().map(|value| value / length).collect()
    }

    fn one_route_index() -> ExemplarIndex {
        let manifest = format!(
            r#"{{"dimensions":{DIMENSIONS},"routes":[{{"route":"play_animation","exemplars":1}}]}}"#
        );
        let bytes: Vec<u8> = unit([1.0, 0.0, 0.0, 0.0])
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        ExemplarIndex::from_export(&manifest, &bytes).unwrap()
    }

    #[test]
    fn every_motion_gets_a_block_with_one_row_per_label() {
        let mut index = one_route_index();
        let table = PoseTable::builtin();
        append_label_routes(&mut index, &motion_label_blocks(table), |label| {
            Ok(unit([0.0, label.len() as f32, 1.0, 0.0]))
        })
        .unwrap();

        let label_count: usize = table.motions().iter().map(|m| m.labels.len()).sum();
        assert_eq!(index.exemplar_count(), 1 + label_count);
        let ranked = rank_routes(&index, &unit([0.0, 1.0, 0.0, 0.0]), HelmMode::AllowEdit);
        assert!(matches!(ranked[0].0, Route::ComposeMotion(_)));
        assert_eq!(
            ranked.len(),
            1 + table.motions().len(),
            "one entry per route, motions included"
        );
    }

    #[test]
    fn an_encoder_failure_names_the_motion() {
        let mut index = one_route_index();
        let blocks = motion_label_blocks(PoseTable::builtin());
        let error =
            append_label_routes(&mut index, &blocks, |_| anyhow::bail!("offline")).unwrap_err();
        assert!(error.contains("offline"), "{error}");
        assert!(
            error.contains(&PoseTable::builtin().motions()[0].name),
            "{error}"
        );
    }

    #[test]
    fn every_spring_target_declares_labels() {
        let blocks = spring_label_blocks().unwrap();

        let routes: Vec<Route> = blocks.iter().map(|block| block.route).collect();
        let mut expected = crate::helm::components::route::generate_springs_routes();
        expected.push(Route::EscapeAnchor);
        assert_eq!(routes, expected);
        assert!(blocks.iter().all(|block| !block.labels.is_empty()));
    }

    fn fake_encode(label: &str) -> anyhow::Result<Vec<f32>> {
        Ok(unit([0.0, label.len() as f32, 1.0, 0.0]))
    }

    #[test]
    fn a_warm_cache_encodes_nothing_and_ranks_like_a_cold_one() {
        let blocks = motion_label_blocks(PoseTable::builtin());
        let empty = LabelVectorCache::default();

        let mut cold_index = one_route_index();
        let mut encoded = 0;
        let warm = append_label_routes_cached(&mut cold_index, &blocks, &empty, |label| {
            encoded += 1;
            fake_encode(label)
        })
        .unwrap();
        assert!(encoded > 0);

        let mut warm_index = one_route_index();
        let rewarmed = append_label_routes_cached(
            &mut warm_index,
            &blocks,
            &warm,
            |_| -> anyhow::Result<Vec<f32>> { anyhow::bail!("must not encode") },
        )
        .unwrap();
        assert_eq!(rewarmed, warm);

        let query = unit([0.0, 1.0, 0.0, 0.0]);
        assert_eq!(
            rank_routes(&warm_index, &query, HelmMode::AllowEdit),
            rank_routes(&cold_index, &query, HelmMode::AllowEdit)
        );
    }

    #[test]
    fn a_cache_from_another_encoder_reads_as_empty() {
        let path = std::env::temp_dir().join("thyllore_test_label_vector_cache.json");
        let mut index = one_route_index();
        let cache = append_label_routes_cached(
            &mut index,
            &motion_label_blocks(PoseTable::builtin()),
            &LabelVectorCache {
                fingerprint: "encoder-a".to_string(),
                vectors: BTreeMap::new(),
            },
            fake_encode,
        )
        .unwrap();
        cache.write(&path).unwrap();

        assert_eq!(LabelVectorCache::read(&path, "encoder-a"), cache);
        assert_eq!(
            LabelVectorCache::read(&path, "encoder-b"),
            LabelVectorCache {
                fingerprint: "encoder-b".to_string(),
                vectors: BTreeMap::new(),
            }
        );
        std::fs::remove_file(&path).unwrap();
    }
}
