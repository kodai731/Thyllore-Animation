//! Stage B: ranks the routes by how close the utterance is to their exemplars.
//!
//! The route a small model can pick reliably is one with no arguments left to
//! fill, which is why a route is a tool plus the enum arguments that appear in the
//! utterance. Ranking is then a cosine comparison against per-route exemplars and
//! nothing else: no generation, no parsing, no prompt. `AnimationModelTraining scripts/helm_router/`
//! is where the accuracy of that claim is measured, and this file must rank the
//! same way or the measurement stops describing the engine — per-route score is
//! the single best exemplar, ties keep the route table's order, and the score the
//! threshold sees is the leader's.
//!
//! Deliberately free of both the encoder and the filesystem. The vectors arrive
//! already computed, which keeps this layer pure enough to test the ranking on
//! hand-written vectors and leaves the ONNX session to
//! `thyllore_ml_core::sentence_encoder`.

use std::ops::Range;

use serde::Deserialize;
use thiserror::Error;

use crate::helm::components::open_request::OpenRequest;
use crate::helm::components::route::{HelmMode, Route};

/// Chosen on `devset` as the lowest threshold that executes no wrong route there:
/// it rejects 7 of 9 escape utterances and keeps 62 of 63 correct routes. Raising
/// it to reject all 9 costs 60 points of retention, so full escape recall is not
/// the operating point.
///
/// The criterion does not transfer intact. On `heldout` this same threshold keeps
/// 80 of 98 correct routes but lets 9 of 116 wrong routes through, where `devset`
/// promised none — top-1 score alone is a weak confidence signal, and that
/// remains open rather than being papered over by tuning against `heldout`.
pub const DEFAULT_REJECTION_THRESHOLD: f32 = 0.825;

/// Calibrated thresholds from retained_improvement P2 (held-out retained 0.790 / escape recall 0.833 / route 0.862; delta from devset Clarify sweep).
pub const TUNED_TAU_REJECT: f32 = 0.93;
pub const TUNED_TAU_RAW: f32 = 0.90;
pub const TUNED_DELTA: f32 = 0.0025;
pub const TUNED_TAU_CONFIRM: f32 = 0.95;
const UNIT_LENGTH_TOLERANCE: f32 = 1e-3;
const BYTES_PER_SCALAR: usize = 4;

#[derive(Debug, Error, PartialEq)]
pub enum IndexError {
    #[error("router index manifest is not readable: {0}")]
    UnreadableManifest(String),
    #[error("router index declares {0} embedding dimensions")]
    EmptyEmbedding(usize),
    #[error("router index names route {0}, which this build does not have")]
    UnknownRoute(String),
    #[error("router index gives route {0} no exemplars")]
    RouteWithoutExemplars(String),
    #[error("router index vectors are {found} bytes, expected {expected}")]
    VectorSizeMismatch { expected: usize, found: usize },
    #[error("router index row {row} has length {length}, expected unit length")]
    RowNotUnitLength { row: usize, length: f32 },
    #[error("router index already has a block for route {0}")]
    DuplicateRoute(String),
}

#[derive(Deserialize)]
struct Manifest {
    dimensions: usize,
    #[serde(default)]
    exemplars_sha256: Option<String>,
    routes: Vec<ManifestRoute>,
}

#[derive(Deserialize)]
struct ManifestRoute {
    route: String,
    exemplars: usize,
}

#[derive(Debug)]
struct RouteBlock {
    route: Route,
    rows: Range<usize>,
}

/// The exemplar vectors the router compares against, one contiguous block per route.
///
/// Built from an export rather than by encoding the exemplars at startup: 464
/// forward passes cost seconds the editor does not have, and an export also pins
/// the index to the encoder it was measured with.
#[derive(Debug)]
pub struct ExemplarIndex {
    dimensions: usize,
    exemplars_sha256: Option<String>,
    blocks: Vec<RouteBlock>,
    vectors: Vec<f32>,
}

impl ExemplarIndex {
    /// Validates the export at the boundary so ranking can trust every row.
    ///
    /// `vector_bytes` is little-endian f32, rows in manifest order. A partial or
    /// mismatched export is the realistic failure — a stale file against a
    /// retrained encoder — and it has to fail here rather than produce a ranking
    /// that looks plausible.
    pub fn from_export(manifest_json: &str, vector_bytes: &[u8]) -> Result<Self, IndexError> {
        let manifest: Manifest = serde_json::from_str(manifest_json)
            .map_err(|error| IndexError::UnreadableManifest(error.to_string()))?;

        if manifest.dimensions == 0 {
            return Err(IndexError::EmptyEmbedding(manifest.dimensions));
        }

        let blocks = build_blocks(&manifest.routes)?;
        let rows = blocks.last().map_or(0, |block| block.rows.end);
        let expected = rows * manifest.dimensions * BYTES_PER_SCALAR;
        if vector_bytes.len() != expected {
            return Err(IndexError::VectorSizeMismatch {
                expected,
                found: vector_bytes.len(),
            });
        }

        let index = Self {
            dimensions: manifest.dimensions,
            exemplars_sha256: manifest.exemplars_sha256,
            blocks,
            vectors: decode_vectors(vector_bytes),
        };
        index.verify_rows_are_unit_length()?;
        Ok(index)
    }

    /// Adds a route whose exemplars were embedded at runtime rather than exported.
    pub fn append_route(&mut self, route: Route, vectors: &[Vec<f32>]) -> Result<(), IndexError> {
        if self.blocks.iter().any(|block| block.route == route) {
            return Err(IndexError::DuplicateRoute(route.id()));
        }
        if vectors.is_empty() {
            return Err(IndexError::RouteWithoutExemplars(route.id()));
        }
        let expected = vectors.len() * self.dimensions * BYTES_PER_SCALAR;
        let found: usize = vectors.iter().map(|v| v.len() * BYTES_PER_SCALAR).sum();
        if found != expected {
            return Err(IndexError::VectorSizeMismatch { expected, found });
        }

        let start = self.exemplar_count();
        self.vectors.extend(vectors.iter().flatten());
        self.blocks.push(RouteBlock {
            route,
            rows: start..start + vectors.len(),
        });
        self.verify_rows_are_unit_length()
    }

    pub fn dimensions(&self) -> usize {
        self.dimensions
    }

    pub fn exemplar_count(&self) -> usize {
        self.vectors.len() / self.dimensions
    }

    pub fn exemplars_sha256(&self) -> Option<&str> {
        self.exemplars_sha256.as_deref()
    }

    fn row(&self, row: usize) -> &[f32] {
        &self.vectors[row * self.dimensions..(row + 1) * self.dimensions]
    }

    fn verify_rows_are_unit_length(&self) -> Result<(), IndexError> {
        for row in 0..self.exemplar_count() {
            let length = self
                .row(row)
                .iter()
                .map(|value| value * value)
                .sum::<f32>()
                .sqrt();
            if (length - 1.0).abs() > UNIT_LENGTH_TOLERANCE {
                return Err(IndexError::RowNotUnitLength { row, length });
            }
        }
        Ok(())
    }

    fn best_similarity(&self, block: &RouteBlock, query: &[f32]) -> f32 {
        block
            .rows
            .clone()
            .map(|row| dot(self.row(row), query))
            .fold(f32::NEG_INFINITY, f32::max)
    }
}

fn build_blocks(routes: &[ManifestRoute]) -> Result<Vec<RouteBlock>, IndexError> {
    let mut blocks = Vec::with_capacity(routes.len());
    let mut start = 0;

    for entry in routes {
        let route = Route::from_id(&entry.route)
            .ok_or_else(|| IndexError::UnknownRoute(entry.route.clone()))?;
        if entry.exemplars == 0 {
            return Err(IndexError::RouteWithoutExemplars(entry.route.clone()));
        }

        blocks.push(RouteBlock {
            route,
            rows: start..start + entry.exemplars,
        });
        start += entry.exemplars;
    }
    Ok(blocks)
}

fn decode_vectors(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(BYTES_PER_SCALAR)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn dot(left: &[f32], right: &[f32]) -> f32 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

/// Every route the mode allows, best score first.
///
/// The sort is stable and the blocks are in route-table order, so two routes with
/// the same score come back in that order — the evaluation driver's Python sort
/// behaves identically, and the tie-break downstream reads position, not score.
pub fn rank_routes(index: &ExemplarIndex, query: &[f32], mode: HelmMode) -> Vec<(Route, f32)> {
    assert_eq!(
        query.len(),
        index.dimensions(),
        "the encoder and the router index must agree on embedding width"
    );

    let mut ranked: Vec<(Route, f32)> = index
        .blocks
        .iter()
        .filter(|block| block.route.is_available_in(mode))
        .map(|block| (block.route, index.best_similarity(block, query)))
        .collect();

    ranked.sort_by(|left, right| right.1.total_cmp(&left.1));
    ranked
}

pub struct RoutingRequest<'a> {
    pub query_vector: &'a [f32],
    pub mode: HelmMode,
    pub raw_top_score: Option<f32>,
}

/// What the router concluded. Rejection is a distinct outcome rather than a route
/// with a low score, so a caller cannot dispatch one by forgetting to compare.
#[derive(Clone, Debug, PartialEq)]
pub enum RouterDecision {
    Accept {
        route: Route,
        score: f32,
        needs_confirm: bool,
        raw_near_miss: bool,
    },
    /// Below the threshold. `best` is what the encoder preferred, which is what a
    Reject {
        best: Route,
        score: f32,
    },
    Clarify {
        candidates: Vec<(Route, f32)>,
    },
    /// The mode left no route to choose from.
    NoCandidate,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouterThresholds {
    pub tau_reject: f32,
    pub delta: f32,
    pub tau_confirm: f32,
    pub tau_raw: f32,
    pub tau_raw_nearmiss: f32,
}

/// Route an utterance by ranking against the exemplar index.
///
/// 昇格側・縮退survivorは自身のスコアで閾値判定する (ゲート迂回不可)
pub fn route_utterance(
    request: RoutingRequest<'_>,
    index: &ExemplarIndex,
    thresholds: RouterThresholds,
) -> RouterDecision {
    let ranked = rank_routes(index, request.query_vector, request.mode);

    // If top-1 is EscapeAnchor, reject immediately — bypass the threshold gate.
    if let Some((Route::EscapeAnchor, score)) = ranked.first() {
        return RouterDecision::Reject {
            best: Route::EscapeAnchor,
            score: *score,
        };
    }

    let raw_near_miss = if let Some(raw) = request.raw_top_score {
        if raw < thresholds.tau_raw_nearmiss {
            return match ranked.first() {
                Some((route, score)) => {
                    reject_or_fall_back_to_camera_direction(*route, *score, thresholds.tau_reject)
                }
                None => RouterDecision::NoCandidate,
            };
        }
        raw < thresholds.tau_raw
    } else {
        false
    };
    if let Some(&(Route::OpenRequest(open_request), score)) = ranked.first() {
        return ask_about_open_request(open_request, score, &ranked, thresholds.tau_reject);
    }
    let ranked: Vec<(Route, f32)> = ranked
        .into_iter()
        .filter(|(route, _)| !matches!(route, Route::OpenRequest(_)))
        .collect();

    let Some(&(leader, leader_score)) = ranked.first() else {
        return RouterDecision::NoCandidate;
    };
    let contenders = contenders_for_the_lead(&ranked, thresholds.delta);
    let (winner, score) = if contenders > 1 {
        let candidates: Vec<(Route, f32)> = ranked
            .iter()
            .take(contenders)
            .filter(|(route, _)| *route != Route::EscapeAnchor)
            .filter(|(_, candidate_score)| *candidate_score >= thresholds.tau_reject)
            .copied()
            .collect();
        match candidates[..] {
            [] => {
                return RouterDecision::Reject {
                    best: leader,
                    score: leader_score,
                }
            }
            [single] => single,
            _ => return RouterDecision::Clarify { candidates },
        }
    } else {
        (leader, leader_score)
    };

    if score >= thresholds.tau_reject {
        let needs_confirm = score < thresholds.tau_confirm;
        RouterDecision::Accept {
            route: winner,
            score,
            needs_confirm,
            raw_near_miss,
        }
    } else {
        RouterDecision::Reject {
            best: winner,
            score,
        }
    }
}

/// How many of the best routes dispute the lead: both ends of one pole axis, or the
/// best three when the runner-up is within `delta`. One means the leader stands alone.
fn contenders_for_the_lead(ranked: &[(Route, f32)], delta: f32) -> usize {
    const POLE_PAIR: usize = 2;
    const NEAR_TIE: usize = 3;

    let [(leader, leader_score), (runner_up, runner_up_score), ..] = ranked else {
        return 1;
    };
    if delta <= 0.0 {
        return 1;
    }
    if leader.pole_axis().is_some() && leader.pole_axis() == runner_up.pole_axis() {
        return POLE_PAIR;
    }
    if leader_score - runner_up_score < delta {
        return NEAR_TIE;
    }
    1
}

/// The readings the mode allows, best score first; fewer than two leave nothing to ask.
fn ask_about_open_request(
    open_request: OpenRequest,
    score: f32,
    ranked: &[(Route, f32)],
    tau_reject: f32,
) -> RouterDecision {
    let candidates: Vec<(Route, f32)> = ranked
        .iter()
        .filter(|(route, _)| open_request.readings().contains(route))
        .copied()
        .collect();

    if score < tau_reject || candidates.len() < 2 {
        return RouterDecision::Reject {
            best: Route::OpenRequest(open_request),
            score,
        };
    }
    RouterDecision::Clarify { candidates }
}

fn is_camera_route(route: Route) -> bool {
    matches!(route, Route::CameraShot(_) | Route::CameraDirection)
}

/// A camera request the encoder accepts but no exemplar resembles is confirmed as `CameraDirection`.
fn reject_or_fall_back_to_camera_direction(
    best: Route,
    score: f32,
    tau_reject: f32,
) -> RouterDecision {
    if is_camera_route(best) && score >= tau_reject {
        return RouterDecision::Accept {
            route: Route::CameraDirection,
            score,
            needs_confirm: true,
            raw_near_miss: true,
        };
    }
    RouterDecision::Reject { best, score }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helm::components::tool_call::SeekPosition;

    const DIMENSIONS: usize = 4;

    fn unit(values: [f32; DIMENSIONS]) -> [f32; DIMENSIONS] {
        let length = values.iter().map(|v| v * v).sum::<f32>().sqrt();
        values.map(|value| value / length)
    }

    fn export(rows: &[(&str, Vec<[f32; DIMENSIONS]>)]) -> (String, Vec<u8>) {
        let routes: Vec<String> = rows
            .iter()
            .map(|(route, vectors)| {
                format!(r#"{{"route":"{route}","exemplars":{}}}"#, vectors.len())
            })
            .collect();
        let manifest = format!(
            r#"{{"dimensions":{DIMENSIONS},"routes":[{}]}}"#,
            routes.join(",")
        );

        let bytes = rows
            .iter()
            .flat_map(|(_, vectors)| vectors.iter())
            .flat_map(|vector| vector.iter().flat_map(|value| value.to_le_bytes()))
            .collect();
        (manifest, bytes)
    }

    fn load(rows: &[(&str, Vec<[f32; DIMENSIONS]>)]) -> ExemplarIndex {
        let (manifest, bytes) = export(rows);
        ExemplarIndex::from_export(&manifest, &bytes).expect("the fixture export is valid")
    }

    fn two_route_index() -> ExemplarIndex {
        load(&[
            ("play_animation", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            (
                "pause_animation",
                vec![unit([0.0, 1.0, 0.0, 0.0]), unit([0.0, 0.9, 0.1, 0.0])],
            ),
        ])
    }

    #[test]
    fn an_appended_route_is_ranked_by_its_own_rows() {
        let mut index = two_route_index();
        index
            .append_route(
                Route::ComposeMotion("wave"),
                &[unit([0.0, 0.0, 1.0, 0.0]).to_vec()],
            )
            .unwrap();

        let ranked = rank_routes(&index, &unit([0.0, 0.0, 1.0, 0.0]), HelmMode::AllowEdit);
        assert_eq!(ranked[0].0, Route::ComposeMotion("wave"));
        assert_eq!(index.exemplar_count(), 4);
        assert_eq!(
            index.append_route(
                Route::ComposeMotion("wave"),
                &[unit([0.0, 0.0, 1.0, 0.0]).to_vec()]
            ),
            Err(IndexError::DuplicateRoute(
                "compose_motion:wave".to_string()
            ))
        );
        assert!(matches!(
            index.append_route(Route::ComposeMotion("bow"), &[vec![1.0, 0.0]]),
            Err(IndexError::VectorSizeMismatch { .. })
        ));
        assert!(matches!(
            index.append_route(Route::ComposeMotion("bow"), &[vec![2.0, 0.0, 0.0, 0.0]]),
            Err(IndexError::RowNotUnitLength { .. })
        ));
    }

    #[test]
    fn a_route_scores_as_its_single_closest_exemplar() {
        let index = two_route_index();
        let ranked = rank_routes(&index, &unit([0.0, 0.9, 0.1, 0.0]), HelmMode::AllowEdit);

        assert_eq!(ranked[0].0, Route::PauseAnimation);
        assert!(
            (ranked[0].1 - 1.0).abs() < 1e-5,
            "the exact exemplar should score 1.0, got {}",
            ranked[0].1
        );
    }

    /// Averaging would let a route with many mediocre exemplars outrank a route
    /// with one exact match, which is the opposite of what an index of paraphrases
    /// should do.
    #[test]
    fn extra_distant_exemplars_do_not_dilute_a_route() {
        let sharp = load(&[
            ("play_animation", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("pause_animation", vec![unit([0.9, 0.1, 0.0, 0.0])]),
        ]);
        let padded = load(&[
            (
                "play_animation",
                vec![
                    unit([1.0, 0.0, 0.0, 0.0]),
                    unit([0.0, 0.0, 1.0, 0.0]),
                    unit([0.0, 0.0, 0.0, 1.0]),
                ],
            ),
            ("pause_animation", vec![unit([0.9, 0.1, 0.0, 0.0])]),
        ]);

        let query = unit([1.0, 0.0, 0.0, 0.0]);
        for index in [sharp, padded] {
            assert_eq!(
                rank_routes(&index, &query, HelmMode::AllowEdit)[0].0,
                Route::PlayAnimation
            );
        }
    }

    #[test]
    fn equal_scores_keep_the_route_table_order() {
        let index = load(&[
            ("pause_animation", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("play_animation", vec![unit([1.0, 0.0, 0.0, 0.0])]),
        ]);
        let ranked = rank_routes(&index, &unit([1.0, 0.0, 0.0, 0.0]), HelmMode::AllowEdit);

        assert_eq!(ranked[0].0, Route::PauseAnimation);
        assert_eq!(ranked[1].0, Route::PlayAnimation);
    }

    #[test]
    fn read_only_mode_never_ranks_an_edit_route() {
        let index = load(&[
            ("play_animation", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("list_objects", vec![unit([0.0, 1.0, 0.0, 0.0])]),
        ]);
        let ranked = rank_routes(&index, &unit([1.0, 0.0, 0.0, 0.0]), HelmMode::ReadOnly);

        assert_eq!(ranked, vec![(Route::ListObjects, 0.0)]);
    }

    #[test]
    fn a_mode_that_allows_nothing_yields_no_candidate() {
        let index = load(&[("play_animation", vec![unit([1.0, 0.0, 0.0, 0.0])])]);
        let decision = route_utterance(
            RoutingRequest {
                query_vector: &unit([1.0, 0.0, 0.0, 0.0]),
                mode: HelmMode::ReadOnly,
                raw_top_score: None,
            },
            &index,
            RouterThresholds {
                tau_reject: DEFAULT_REJECTION_THRESHOLD,
                delta: 0.0,
                tau_confirm: 0.0,
                tau_raw: 0.0,
                tau_raw_nearmiss: 0.0,
            },
        );

        assert_eq!(decision, RouterDecision::NoCandidate);
    }

    #[test]
    fn an_accepted_camera_utterance_unlike_every_exemplar_falls_back_to_camera_direction() {
        let index = load(&[
            ("camera_shot:dolly_in", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("play_animation", vec![unit([0.0, 1.0, 0.0, 0.0])]),
        ]);
        let thresholds = RouterThresholds {
            tau_reject: TUNED_TAU_REJECT,
            delta: 0.0,
            tau_confirm: TUNED_TAU_CONFIRM,
            tau_raw: TUNED_TAU_RAW,
            tau_raw_nearmiss: 0.85,
        };
        fn request(query: &[f32; DIMENSIONS]) -> RoutingRequest<'_> {
            RoutingRequest {
                query_vector: query,
                mode: HelmMode::AllowEdit,
                raw_top_score: Some(0.5),
            }
        }

        let accepted_camera = unit([0.99, 0.0, 0.1, 0.0]);
        let decision = route_utterance(request(&accepted_camera), &index, thresholds);
        assert!(
            matches!(
                decision,
                RouterDecision::Accept {
                    route: Route::CameraDirection,
                    needs_confirm: true,
                    ..
                }
            ),
            "got {decision:?}"
        );

        let camera_below_the_threshold = unit([0.9, 0.0, 0.42, 0.0]);
        let decision = route_utterance(request(&camera_below_the_threshold), &index, thresholds);
        assert!(
            matches!(decision, RouterDecision::Reject { .. }),
            "got {decision:?}"
        );

        let accepted_play = unit([0.0, 0.99, 0.1, 0.0]);
        let decision = route_utterance(request(&accepted_play), &index, thresholds);
        assert!(
            matches!(decision, RouterDecision::Reject { .. }),
            "non-camera routes must not fall back, got {decision:?}"
        );
    }

    #[test]
    fn a_camera_utterance_below_the_threshold_is_rejected() {
        let index = load(&[
            ("camera_shot:dolly_in", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("play_animation", vec![unit([0.0, 1.0, 0.0, 0.0])]),
        ]);
        let decision = route_utterance(
            RoutingRequest {
                query_vector: &unit([0.9, 0.0, 0.42, 0.0]),
                mode: HelmMode::AllowEdit,
                raw_top_score: None,
            },
            &index,
            RouterThresholds {
                tau_reject: TUNED_TAU_REJECT,
                delta: 0.0,
                tau_confirm: TUNED_TAU_CONFIRM,
                tau_raw: 0.0,
                tau_raw_nearmiss: 0.0,
            },
        );

        assert!(
            matches!(decision, RouterDecision::Reject { .. }),
            "got {decision:?}"
        );
    }

    #[test]
    fn a_score_below_the_threshold_is_rejected_rather_than_dispatched() {
        let index = two_route_index();
        let decision = route_utterance(
            RoutingRequest {
                query_vector: &unit([0.0, 0.0, 1.0, 0.0]),
                mode: HelmMode::AllowEdit,
                raw_top_score: None,
            },
            &index,
            RouterThresholds {
                tau_reject: DEFAULT_REJECTION_THRESHOLD,
                delta: 0.0,
                tau_confirm: 0.0,
                tau_raw: 0.0,
                tau_raw_nearmiss: 0.0,
            },
        );

        assert!(
            matches!(decision, RouterDecision::Reject { .. }),
            "got {decision:?}"
        );
    }

    #[test]
    fn an_export_naming_an_unknown_route_is_refused() {
        let manifest = r#"{"dimensions":4,"routes":[{"route":"teleport","exemplars":1}]}"#;
        assert_eq!(
            ExemplarIndex::from_export(manifest, &[0; 16]).unwrap_err(),
            IndexError::UnknownRoute("teleport".to_string())
        );
    }

    #[test]
    fn an_export_with_a_route_that_has_no_exemplars_is_refused() {
        let manifest = r#"{"dimensions":4,"routes":[{"route":"undo","exemplars":0}]}"#;
        assert_eq!(
            ExemplarIndex::from_export(manifest, &[]).unwrap_err(),
            IndexError::RouteWithoutExemplars("undo".to_string())
        );
    }

    /// A truncated export is the realistic accident, and it would otherwise leave
    /// the last routes ranking against whatever the trailing rows happened to be.
    #[test]
    fn a_truncated_export_is_refused() {
        let (manifest, mut bytes) = export(&[
            ("undo", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("redo", vec![unit([0.0, 1.0, 0.0, 0.0])]),
        ]);
        bytes.truncate(bytes.len() - BYTES_PER_SCALAR);

        assert_eq!(
            ExemplarIndex::from_export(&manifest, &bytes).unwrap_err(),
            IndexError::VectorSizeMismatch {
                expected: 32,
                found: 28,
            }
        );
    }

    /// Cosine is a dot product only while both sides are unit length. An export
    /// that skipped normalization would silently rank by magnitude.
    #[test]
    fn an_export_that_skipped_normalization_is_refused() {
        let (manifest, bytes) = export(&[("undo", vec![[2.0, 0.0, 0.0, 0.0]])]);
        assert_eq!(
            ExemplarIndex::from_export(&manifest, &bytes).unwrap_err(),
            IndexError::RowNotUnitLength {
                row: 0,
                length: 2.0,
            }
        );
    }

    #[test]
    fn an_unparseable_manifest_is_refused() {
        assert!(matches!(
            ExemplarIndex::from_export("not json", &[]),
            Err(IndexError::UnreadableManifest(_))
        ));
    }

    fn contention_thresholds(tau_reject: f32) -> RouterThresholds {
        RouterThresholds {
            tau_reject,
            delta: 0.1,
            tau_confirm: 0.0,
            tau_raw: 0.0,
            tau_raw_nearmiss: 0.0,
        }
    }

    fn route_in_allow_edit(
        index: &ExemplarIndex,
        query: &[f32; DIMENSIONS],
        thresholds: RouterThresholds,
    ) -> RouterDecision {
        route_utterance(
            RoutingRequest {
                query_vector: query,
                mode: HelmMode::AllowEdit,
                raw_top_score: None,
            },
            index,
            thresholds,
        )
    }

    #[test]
    fn a_pole_pair_with_one_end_above_the_threshold_accepts_that_end() {
        let index = load(&[
            ("seek_time:start", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("seek_time:end", vec![unit([0.0, 1.0, 0.0, 0.0])]),
        ]);
        let near_start = unit([0.995, 0.1, 0.0, 0.0]);
        let start_score = rank_routes(&index, &near_start, HelmMode::AllowEdit)[0].1;

        assert_eq!(
            route_in_allow_edit(&index, &near_start, contention_thresholds(0.95)),
            RouterDecision::Accept {
                route: Route::SeekTime(SeekPosition::Start),
                score: start_score,
                needs_confirm: false,
                raw_near_miss: false,
            }
        );
    }

    #[test]
    fn a_pole_pair_with_both_ends_below_the_threshold_is_rejected() {
        let index = load(&[
            ("seek_time:start", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("seek_time:end", vec![unit([0.98, 0.1, 0.0, 0.0])]),
        ]);
        let far_from_both = unit([0.5, 0.5, 0.5, 0.5]);

        let decision = route_in_allow_edit(&index, &far_from_both, contention_thresholds(0.95));

        assert!(
            matches!(decision, RouterDecision::Reject { .. }),
            "got {decision:?}"
        );
    }

    #[test]
    fn a_pole_pair_with_both_ends_above_the_threshold_is_asked_about_whatever_the_gap() {
        let index = load(&[
            ("seek_time:start", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("seek_time:end", vec![unit([0.7, 0.714, 0.0, 0.0])]),
        ]);
        let on_start = unit([1.0, 0.0, 0.0, 0.0]);
        let ranked = rank_routes(&index, &on_start, HelmMode::AllowEdit);

        assert!(ranked[0].1 - ranked[1].1 > contention_thresholds(0.5).delta);
        assert_eq!(
            route_in_allow_edit(&index, &on_start, contention_thresholds(0.5)),
            RouterDecision::Clarify {
                candidates: vec![
                    (Route::SeekTime(SeekPosition::Start), ranked[0].1),
                    (Route::SeekTime(SeekPosition::End), ranked[1].1),
                ],
            }
        );
    }

    #[test]
    fn routes_on_different_axes_far_apart_accept_the_leader() {
        let index = load(&[
            ("seek_time:start", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("undo", vec![unit([0.7, 0.714, 0.0, 0.0])]),
        ]);
        let on_start = unit([1.0, 0.0, 0.0, 0.0]);

        assert_eq!(
            route_in_allow_edit(&index, &on_start, contention_thresholds(0.5)),
            RouterDecision::Accept {
                route: Route::SeekTime(SeekPosition::Start),
                score: 1.0,
                needs_confirm: false,
                raw_near_miss: false,
            }
        );
    }

    #[test]
    fn a_near_tie_with_only_the_leader_above_the_threshold_accepts_the_leader() {
        let index = load(&[
            ("play_animation", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("pause_animation", vec![unit([0.92, 0.392, 0.0, 0.0])]),
        ]);
        let on_play = unit([1.0, 0.0, 0.0, 0.0]);

        assert_eq!(
            route_in_allow_edit(&index, &on_play, contention_thresholds(0.95)),
            RouterDecision::Accept {
                route: Route::PlayAnimation,
                score: 1.0,
                needs_confirm: false,
                raw_near_miss: false,
            }
        );
    }

    #[test]
    fn a_near_tie_never_offers_the_escape_anchor_as_a_reading() {
        let index = load(&[
            ("play_animation", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("__escape__", vec![unit([0.995, 0.1, 0.0, 0.0])]),
            ("pause_animation", vec![unit([0.99, 0.141, 0.0, 0.0])]),
        ]);
        let on_play = unit([1.0, 0.0, 0.0, 0.0]);
        let ranked = rank_routes(&index, &on_play, HelmMode::AllowEdit);

        assert_eq!(ranked[1].0, Route::EscapeAnchor);
        assert_eq!(
            route_in_allow_edit(&index, &on_play, contention_thresholds(0.5)),
            RouterDecision::Clarify {
                candidates: vec![(Route::PlayAnimation, ranked[0].1), ranked[2]],
            }
        );
    }

    const OPEN_HALT_EXEMPLAR: [f32; DIMENSIONS] = [0.0, 0.0, 1.0, 0.0];

    fn route_halt_request(
        open_exemplar: [f32; DIMENSIONS],
        query: [f32; DIMENSIONS],
        mode: HelmMode,
    ) -> RouterDecision {
        let index = load(&[
            ("pause_animation", vec![unit([1.0, 0.0, 0.0, 0.0])]),
            ("stop_animation", vec![unit([0.0, 1.0, 0.0, 0.0])]),
            ("__ask__:playback_halt", vec![unit(open_exemplar)]),
        ]);

        route_utterance(
            RoutingRequest {
                query_vector: &unit(query),
                mode,
                raw_top_score: None,
            },
            &index,
            RouterThresholds {
                tau_reject: 0.95,
                delta: 0.05,
                tau_confirm: 0.0,
                tau_raw: 0.0,
                tau_raw_nearmiss: 0.0,
            },
        )
    }

    const HALT: Route = Route::OpenRequest(OpenRequest::PlaybackHalt);

    #[test]
    fn an_open_request_ranked_first_asks_about_its_readings_best_first() {
        match route_halt_request(
            OPEN_HALT_EXEMPLAR,
            [0.03, 0.1, 0.999, 0.0],
            HelmMode::AllowEdit,
        ) {
            RouterDecision::Clarify { candidates } => {
                let routes: Vec<Route> = candidates.iter().map(|(route, _)| *route).collect();
                assert_eq!(routes, vec![Route::StopAnimation, Route::PauseAnimation]);
            }
            other => panic!("expected Clarify, got {:?}", other),
        }
    }

    #[test]
    fn an_open_request_below_the_threshold_is_rejected() {
        assert!(matches!(
            route_halt_request(
                OPEN_HALT_EXEMPLAR,
                [0.3, 0.3, 0.9, 0.0],
                HelmMode::AllowEdit
            ),
            RouterDecision::Reject { best: HALT, .. }
        ));
    }

    #[test]
    fn an_open_request_whose_readings_the_mode_excludes_is_rejected() {
        assert!(matches!(
            route_halt_request(
                OPEN_HALT_EXEMPLAR,
                [0.03, 0.1, 0.999, 0.0],
                HelmMode::ReadOnly
            ),
            RouterDecision::Reject { best: HALT, .. }
        ));
    }

    #[test]
    fn a_reading_ranked_first_is_accepted_without_offering_the_open_request() {
        let open_exemplar_beside_pause = [0.999, 0.0, 0.04, 0.0];
        let pause_query = [1.0, 0.0, 0.0, 0.0];
        match route_halt_request(open_exemplar_beside_pause, pause_query, HelmMode::AllowEdit) {
            RouterDecision::Accept { route, .. } => assert_eq!(route, Route::PauseAnimation),
            other => panic!("expected Accept, got {:?}", other),
        }
    }
}
