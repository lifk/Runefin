//! MPRIS on the web: no D-Bus session, so the desktop media widget has nothing to talk to.
//! The types stay because the app's session publishes snapshots on every target.

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub status: PlaybackStatus,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: Option<String>,
    pub track_id: String,
    pub length_us: i64,
    pub position_us: i64,
    pub volume: f64,
    pub rate: f64,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
    pub fullscreen: bool,
    pub shuffle: bool,
    pub loop_status: String,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            status: PlaybackStatus::Stopped,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            art_url: None,
            track_id: String::new(),
            length_us: 0,
            position_us: 0,
            volume: 1.0,
            rate: 1.0,
            can_next: false,
            can_previous: false,
            can_seek: false,
            fullscreen: false,
            shuffle: false,
            loop_status: "None".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackStatus {
    #[default]
    Stopped,
    Playing,
    Paused,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    Seek(i64),
    SetPosition(i64),
    SetVolume(f64),
    SetRate(f64),
    SetFullscreen(bool),
    SetShuffle(bool),
    SetLoopStatus(String),
    Raise,
    Quit,
}

#[derive(Clone, Default)]
pub struct Mpris;

impl Mpris {
    pub fn start() -> Option<Mpris> {
        None
    }

    pub fn publish(&self, _snapshot: Snapshot) {}

    pub fn take_commands(&self) -> Vec<Command> {
        Vec::new()
    }
}
