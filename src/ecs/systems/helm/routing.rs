//! Routes a normalized utterance with the loaded runtime: pose table motions first, scored by
//! the raw encoder on the utterance without its slot words, then the trained router.

use crate::ecs::resource::HelmRuntime;
use crate::helm::components::route::{HelmMode, Route};
use crate::helm::systems::compose_decision::{decide_label_route, ComposeThresholds};
use crate::helm::systems::modifier::strip_slot_terms;
use crate::helm::systems::router::{
    rank_routes, route_utterance, RouterDecision, RouterThresholds, RoutingRequest,
};

pub struct RoutingThresholds {
    pub router: RouterThresholds,
    pub compose: ComposeThresholds,
}

const RECORDED_CANDIDATE_COUNT: usize = 3;

pub struct RoutedUtterance {
    pub decision: RouterDecision,
    pub raw_top_score: Option<f32>,
    /// The best routes of the ranking the decision was taken from.
    pub top_candidates: Vec<(Route, f32)>,
}

fn take_top_candidates(ranked: &[(Route, f32)]) -> Vec<(Route, f32)> {
    ranked
        .iter()
        .take(RECORDED_CANDIDATE_COUNT)
        .copied()
        .collect()
}

/// What the motions are scored on: the utterance without its slot words, or the whole utterance
/// when nothing else is left.
pub fn motion_query(normalized: &str) -> String {
    let stripped = strip_slot_terms(normalized);
    if stripped.is_empty() {
        normalized.to_string()
    } else {
        stripped
    }
}

/// The trained router's raw gate asks how close the utterance is to a trained route; the
/// label blocks appended to the raw index are decided by `decide_label_route` and stay out of it.
fn top_trained_route_score(raw_ranked: &[(Route, f32)]) -> Option<f32> {
    raw_ranked
        .iter()
        .find(|(route, _)| !route.has_declared_labels() && *route != Route::EscapeAnchor)
        .map(|(_, score)| *score)
}

pub fn route_with_runtime(
    runtime: &mut HelmRuntime,
    normalized: &str,
    mode: HelmMode,
    thresholds: &RoutingThresholds,
) -> Result<RoutedUtterance, String> {
    let raw_vector = runtime
        .raw_encoder
        .encode(normalized)
        .map_err(|e| format!("raw encoding failed: {}", e))?;
    let raw_ranked = rank_routes(&runtime.raw_index, &raw_vector, mode);
    let raw_top_score = top_trained_route_score(&raw_ranked);

    let query = motion_query(normalized);
    let motion_ranked = if query == normalized {
        raw_ranked
    } else {
        let query_vector = runtime
            .raw_encoder
            .encode(&query)
            .map_err(|e| format!("raw encoding failed: {}", e))?;
        rank_routes(&runtime.raw_index, &query_vector, mode)
    };
    if let Some(decision) = decide_label_route(&motion_ranked, thresholds.compose) {
        return Ok(RoutedUtterance {
            decision,
            raw_top_score,
            top_candidates: take_top_candidates(&motion_ranked),
        });
    }

    let vector = runtime
        .encoder
        .encode(normalized)
        .map_err(|e| format!("encoding failed: {}", e))?;
    let decision = route_utterance(
        RoutingRequest {
            utterance: normalized,
            query_vector: &vector,
            mode,
            raw_top_score,
        },
        &runtime.index,
        thresholds.router,
    );
    let top_candidates = take_top_candidates(&rank_routes(&runtime.index, &vector, mode));
    Ok(RoutedUtterance {
        decision,
        raw_top_score,
        top_candidates,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helm::components::tool_call::SpringTarget;

    #[test]
    fn the_raw_gate_score_skips_the_declared_label_blocks() {
        let raw_ranked = [
            (Route::ComposeMotion("wave"), 0.89),
            (Route::EscapeAnchor, 0.87),
            (Route::GenerateSprings(SpringTarget::ALL[0]), 0.86),
            (Route::PlayAnimation, 0.61),
        ];
        assert_eq!(top_trained_route_score(&raw_ranked), Some(0.61));
    }

    #[test]
    fn the_raw_gate_score_is_absent_without_a_trained_route() {
        let raw_ranked = [(Route::ComposeMotion("wave"), 0.95)];
        assert_eq!(top_trained_route_score(&raw_ranked), None);
    }
}
