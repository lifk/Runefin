//! The external-player handoff on the web: there is none. The types stay so the session code
//! keeps one shape, and `start` refuses with a message the UI can show.

use crate::net::{Failure, Stage};

#[derive(Debug, Clone)]
pub struct PlayRequest {
    pub binary: String,
    pub url: String,
    pub start_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackEvent {
    Position(i64),
    Duration(i64),
    Paused(bool),
    Ended,
    Exited,
}

pub struct PlaybackHandle {
    pub reader: Option<()>,
}

impl PlaybackHandle {
    pub fn send(&mut self, _value: serde_json::Value) -> bool {
        false
    }

    pub fn quit(&mut self) {}
}

pub fn start(_request: &PlayRequest) -> Result<PlaybackHandle, Failure> {
    Err(Failure {
        stage: Stage::Player,
        message: "The web build plays in the page, not through an external player.".into(),
    })
}

pub fn parse_event(_line: &str) -> Option<PlaybackEvent> {
    None
}

pub fn watch(_stream: (), _emit: impl FnMut(PlaybackEvent)) {}
