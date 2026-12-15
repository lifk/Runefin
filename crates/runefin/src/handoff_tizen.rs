//! External-player handoff on Tizen: none. The native target uses AVPlay in-process, so the
//! shared session types stay and an external handoff reports a clear failure.

use std::os::unix::net::UnixStream;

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
    pub reader: Option<UnixStream>,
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
        message: "The Tizen build plays with AVPlay in the app, not through an external player."
            .into(),
    })
}

pub fn parse_event(_line: &str) -> Option<PlaybackEvent> {
    None
}

pub fn watch(_stream: UnixStream, _emit: impl FnMut(PlaybackEvent)) {}
