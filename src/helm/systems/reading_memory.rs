//! Remembers which reading the user picked, so the same wording is asked about once.
//!
//! A question costs one pick every time it is asked, and a user who always means the
//! same thing by 「止めて」 would pay it on every use. The pick is therefore kept under
//! the normalized utterance and taken the next time the router would ask about it.
//!
//! The memory only answers a question the router is already asking: it never turns a
//! rejection into a route, and a remembered route that is no longer among the
//! candidates (the router was retrained, the mode changed) is ignored.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::helm::components::route::Route;
use crate::helm::systems::router::RouterDecision;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReadingMemory {
    picked_route_ids: BTreeMap<String, String>,
}

impl ReadingMemory {
    pub fn remember(&mut self, normalized: &str, route: Route) {
        self.picked_route_ids
            .insert(normalized.to_owned(), route.id());
    }

    pub fn forget(&mut self, normalized: &str) {
        self.picked_route_ids.remove(normalized);
    }

    pub fn is_empty(&self) -> bool {
        self.picked_route_ids.is_empty()
    }

    fn recall(&self, normalized: &str) -> Option<Route> {
        Route::from_id(self.picked_route_ids.get(normalized)?)
    }
}

/// Whether the decision came from the router alone or from a pick the user made earlier.
#[derive(Clone, Debug, PartialEq)]
pub enum SettledDecision {
    FromRouter(RouterDecision),
    FromMemory(RouterDecision),
}

impl SettledDecision {
    pub fn into_decision(self) -> RouterDecision {
        match self {
            SettledDecision::FromRouter(decision) | SettledDecision::FromMemory(decision) => {
                decision
            }
        }
    }
}

/// Answers the router's question with the reading picked for this wording before.
pub fn settle_with_memory(
    decision: RouterDecision,
    normalized: &str,
    memory: &ReadingMemory,
) -> SettledDecision {
    let RouterDecision::Clarify { candidates } = &decision else {
        return SettledDecision::FromRouter(decision);
    };

    let remembered = memory.recall(normalized).and_then(|picked| {
        candidates
            .iter()
            .find(|(candidate, _)| *candidate == picked)
            .copied()
    });
    match remembered {
        Some((route, score)) => SettledDecision::FromMemory(RouterDecision::Accept {
            route,
            score,
            needs_confirm: false,
            raw_near_miss: false,
        }),
        None => SettledDecision::FromRouter(decision),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn halt_question() -> RouterDecision {
        RouterDecision::Clarify {
            candidates: vec![(Route::PauseAnimation, 0.99), (Route::StopAnimation, 0.03)],
        }
    }

    #[test]
    fn a_wording_never_picked_for_is_still_asked_about() {
        let settled = settle_with_memory(halt_question(), "止めて", &ReadingMemory::default());
        assert_eq!(settled, SettledDecision::FromRouter(halt_question()));
    }

    #[test]
    fn the_picked_reading_answers_the_same_wording_next_time() {
        let mut memory = ReadingMemory::default();
        memory.remember("止めて", Route::StopAnimation);

        match settle_with_memory(halt_question(), "止めて", &memory) {
            SettledDecision::FromMemory(RouterDecision::Accept { route, .. }) => {
                assert_eq!(route, Route::StopAnimation)
            }
            other => panic!("expected the remembered reading, got {other:?}"),
        }
    }

    #[test]
    fn a_pick_for_one_wording_does_not_answer_another() {
        let mut memory = ReadingMemory::default();
        memory.remember("止めて", Route::StopAnimation);

        let settled = settle_with_memory(halt_question(), "stop", &memory);
        assert_eq!(settled, SettledDecision::FromRouter(halt_question()));
    }

    #[test]
    fn a_forgotten_wording_is_asked_about_again() {
        let mut memory = ReadingMemory::default();
        memory.remember("止めて", Route::StopAnimation);
        memory.forget("止めて");

        let settled = settle_with_memory(halt_question(), "止めて", &memory);
        assert_eq!(settled, SettledDecision::FromRouter(halt_question()));
        assert!(memory.is_empty());
    }

    #[test]
    fn a_remembered_route_outside_the_candidates_is_ignored() {
        let mut memory = ReadingMemory::default();
        memory.remember("止めて", Route::PlayAnimation);

        let settled = settle_with_memory(halt_question(), "止めて", &memory);
        assert_eq!(settled, SettledDecision::FromRouter(halt_question()));
    }

    #[test]
    fn memory_never_overturns_a_rejection_or_an_acceptance() {
        let mut memory = ReadingMemory::default();
        memory.remember("止めて", Route::StopAnimation);

        let rejection = RouterDecision::Reject {
            best: Route::PauseAnimation,
            score: 0.5,
        };
        assert_eq!(
            settle_with_memory(rejection.clone(), "止めて", &memory),
            SettledDecision::FromRouter(rejection)
        );
    }

    #[test]
    fn the_memory_survives_a_round_trip_through_its_file_format() {
        let mut memory = ReadingMemory::default();
        memory.remember("止めて", Route::StopAnimation);

        let text = ron::to_string(&memory).expect("the memory serializes");
        assert_eq!(
            ron::from_str::<ReadingMemory>(&text).expect("and parses"),
            memory
        );
    }
}
