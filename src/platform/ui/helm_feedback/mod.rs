#![cfg(feature = "ml")]

mod consent_notice;
mod state;
mod window;

pub(super) use consent_notice::build_consent_notice_section;
pub(super) use state::FeedbackWindowState;
