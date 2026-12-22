//! App state. Screens are pure functions of this struct, so everything a screen shows is
//! assertable in a headless test without a server.

use rune::time::Instant;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use jellyfin_api::{AuthResult, Client, ImageKind, Item, MediaSegment, QuickConnectState};
use rune::{Image, ImageCache, Latest, Pixels, TextEdit, Tracked};
use seerr_api::{Details, RequestCounts, SearchResults};

use crate::config::{
    Config, LiveReminder, SubtitleBackground, SubtitleColor, SubtitleFont, SubtitleMode,
    SubtitleOutline, SubtitlePosition, SubtitleStyle,
};
use crate::detail::{DetailPage, DetailState, EpisodesPage};
use crate::handoff::PlaybackHandle;
use crate::home::{HomeData, HomeRails};
use crate::library::{
    LibraryCounts, LibraryFacets, LibraryFilter, LibraryPage, LibraryRequest, LibraryState,
    SortMode, ViewMode,
};
use crate::net::{Failure, Msg, ReportKind, Session, Stage, Worker};
use crate::search::SearchLoad;
use crate::shortcuts::{Action as ShortcutAction, KeyBindings};

/// The width posters are fetched at: a 180 pt card at 2× on desktop, and 200 pt (300 px at
/// 1.5×) on Tizen 1080p where cards are 258 px physical — ~3.2× smaller RGBA uploads.
#[cfg(all(feature = "tizen", not(feature = "desktop")))]
const POSTER_WIDTH: u32 = 200;
#[cfg(not(all(feature = "tizen", not(feature = "desktop"))))]
const POSTER_WIDTH: u32 = 360;
/// A detail page's poster is wider than a card's; the backdrop fills the window.
#[cfg(all(feature = "tizen", not(feature = "desktop")))]
const DETAIL_POSTER_WIDTH: u32 = 260;
#[cfg(not(all(feature = "tizen", not(feature = "desktop"))))]
const DETAIL_POSTER_WIDTH: u32 = 520;
#[cfg(all(feature = "tizen", not(feature = "desktop")))]
const BACKDROP_WIDTH: u32 = 854;
#[cfg(not(all(feature = "tizen", not(feature = "desktop"))))]
const BACKDROP_WIDTH: u32 = 1600;
/// The home ambient is one image, so it stays small enough to decode quickly and evict.
#[cfg(all(feature = "tizen", not(feature = "desktop")))]
const HOME_BACKDROP_WIDTH: u32 = 640;
#[cfg(not(all(feature = "tizen", not(feature = "desktop"))))]
const HOME_BACKDROP_WIDTH: u32 = 1280;
/// Decoded posters held at once; evicting one drops its handles and frees its pixels.
#[cfg(all(feature = "tizen", not(feature = "desktop")))]
const IMAGE_CACHE_LIMIT: usize = 96;
#[cfg(not(all(feature = "tizen", not(feature = "desktop"))))]
const IMAGE_CACHE_LIMIT: usize = 256;
/// A decoded image cache in bytes, not handles: one 6400×3600 trickplay sprite is ~88 MB
/// before mips, while a poster is a few hundred kilobytes. The count cap alone cannot bound
/// the former. The mip chain is approximated at a third on top of the base pixels. A 4K Home
/// has 60-150 images; at the capped 720 px poster (~3.9 MB decoded) 768 MB holds the whole
/// screen, where the old 256 MB held only 28 of the old 1080 px poster (~8.9 MB).
#[cfg(all(feature = "tizen", not(feature = "desktop")))]
const IMAGE_CACHE_BYTES: usize = 128 * 1024 * 1024;
#[cfg(not(all(feature = "tizen", not(feature = "desktop"))))]
const IMAGE_CACHE_BYTES: usize = 768 * 1024 * 1024;

fn decoded_image_bytes(image: &Image) -> usize {
    image.size().map_or(0, |[width, height]| {
        (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4)
            .saturating_mul(4)
            / 3
    })
}

mod card_menu_state;
mod detail_state;
mod downloads_state;
#[cfg(all(feature = "desktop", not(target_arch = "wasm32")))]
mod idle;
#[cfg(any(
    target_arch = "wasm32",
    all(feature = "tizen", not(feature = "desktop"))
))]
#[path = "state/idle_web.rs"]
mod idle;
mod image_state;
mod in_app_state;
mod keyboard;
mod playback_choice;
mod prefetch_state;
pub use in_app_state::is_playable;
#[cfg(test)]
pub use live_state::live_zap_index;
mod live_state;
mod mpris_state;
mod overlay_state;
mod person_state;
mod playback_state;
mod poll;
mod quick_state;
mod remote_state;
mod search_state;
mod seerr_state;

pub use card_menu_state::CardMenu;
pub use downloads_state::DownloadsState;
pub use in_app_state::InAppSession;
use in_app_state::{PendingInApp, PlaybackStreams, SubtitleCues};
pub use keyboard::{Keyboard, KeyboardPage, TextTarget};
pub use live_state::LiveState;
pub use person_state::PersonPage;
use person_state::{PersonBundle, PersonLoad};
use playback_state::PendingPlay;
pub use playback_state::PlaybackSession;
pub use prefetch_state::PrefetchedPlayback;
pub use quick_state::QuickLogin;
use quick_state::QuickStart;
use remote_state::RemoteState;
use search_state::SearchState;
pub use seerr_state::{
    DiscoverFilters, DiscoverKind, DiscoverMode, DiscoverSort, NETWORKS, RequestsFilter, STUDIOS,
    SeerrDetailState, SeerrDiscover, SeerrProbe, SeerrState, SeerrTab, missing_seasons,
};

/// The screen the shell is showing. The full `(route, scroll, focus)` stack lands with M4's
/// shared-element detail; M3 only needs Home and one open library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Home,
    /// The Libraries hub: every video library, playlist and tool.
    Libraries,
    Library {
        id: String,
    },
    Detail {
        id: String,
    },
    Person {
        id: String,
    },
    Search {
        scope: Option<String>,
    },
    Remote,
    Downloads,
    LiveTv,
    Settings,
    Seerr,
    SeerrDetail {
        media_type: String,
        tmdb_id: u64,
    },
    /// A person opened from a Seerr cast rail. The server's person is resolved by name.
    SeerrPerson {
        tmdb_id: u64,
    },
}

/// Parse `mm:ss`, `h:mm:ss` or plain seconds. No locale-dependent input.
fn parse_timecode(text: &str) -> Option<i64> {
    let parts: Vec<&str> = text.split(':').collect();
    match parts.as_slice() {
        [seconds] => seconds.parse::<i64>().ok().map(|seconds| seconds * 1_000),
        [minutes, seconds] => {
            let minutes = minutes.parse::<i64>().ok()?;
            let seconds = seconds.parse::<i64>().ok()?;
            (0..60)
                .contains(&seconds)
                .then_some((minutes * 60 + seconds) * 1_000)
        }
        [hours, minutes, seconds] => {
            let hours = hours.parse::<i64>().ok()?;
            let minutes = minutes.parse::<i64>().ok()?;
            let seconds = seconds.parse::<i64>().ok()?;
            ((0..60).contains(&minutes) && (0..60).contains(&seconds))
                .then_some(((hours * 60 + minutes) * 60 + seconds) * 1_000)
        }
        _ => None,
    }
}

/// The result of the player worker: a negotiated method and the session id to report.
pub struct InAppStart {
    pub player: crate::player::Player,
    /// `DirectPlay`, `DirectStream` or `Transcode`.
    pub method: &'static str,
    pub play_session_id: Option<String>,
    /// A short explanation when PlaybackInfo failed and the static stream was used.
    pub notice: Option<String>,
    /// Where the stream really started when the worker had to seek. `None` means the
    /// negotiated source already begins at the requested position (or started at zero).
    pub started_ms: Option<i64>,
}

/// A "See all" grid over one of Home's dynamic rails. It is a local view, not a server library,
/// so it never changes the route: closing it returns to the same Home scroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeShelf {
    ContinueWatching,
    NextUp,
    RecentlyAdded,
}

impl HomeShelf {
    pub fn title(self) -> &'static str {
        match self {
            HomeShelf::ContinueWatching => "Continue Watching",
            HomeShelf::NextUp => "Next Up",
            HomeShelf::RecentlyAdded => "Recently Added",
        }
    }
}

/// One reversible change behind a toast. The action is data, not a closure, so it survives a
/// frame without borrowing `State`.
#[derive(Debug, Clone)]
pub enum UndoAction {
    Favorite {
        item_id: String,
        value: bool,
    },
    Played {
        item_id: String,
        value: bool,
        /// The Continue Watching entry the action removed, if it removed one.
        resume: Option<Item>,
    },
    Resume {
        item: Item,
        position_ticks: i64,
        percentage: Option<f64>,
    },
    Seek {
        position_ms: i64,
    },
    /// A playlist entry removed from the page. The item and its old index are enough to put
    /// the card back; the server gets the same item re-added.
    PlaylistRemove {
        playlist_id: String,
        item: Item,
        index: usize,
    },
    /// A move already applied optimistically; Undo sends the opposite move.
    PlaylistMove {
        playlist_id: String,
        entry_id: String,
        from: usize,
        to: usize,
    },
    /// An item added to a playlist. Undo finds the entry by item id and removes it.
    PlaylistAdd {
        playlist_id: String,
        item_id: String,
    },
    NotInterested {
        item_id: String,
    },
}

/// A short message at the bottom of the window, with an optional undo action. `Tracked` cells
/// let a screen put the toast in a region without rebuilding on an unrelated frame.
#[derive(Default)]
pub struct Toast {
    pub message: Tracked<Option<String>>,
    pub undo: Tracked<Option<UndoAction>>,
    until: Tracked<Option<Instant>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Waiting for input.
    Idle,
    /// A probe + sign-in is in flight.
    SigningIn,
    /// Signed in; `server_name` is what the connect screen thanked us with.
    Ready {
        server_name: String,
    },
    Failed(Failure),
}

/// The online subtitle lookup shown inside the player's subtitle panel. Results come from the
/// server's configured providers (Open Subtitles on the live box); a download attaches the file
/// to the item, so the track list is re-read and the new track selected.
pub struct SubtitleSearch {
    pub open: bool,
    /// Three-letter code the provider expects (`eng`, `spa`, …).
    pub language: String,
    pub loading: bool,
    pub results: Vec<jellyfin_api::RemoteSubtitle>,
    pub error: Option<String>,
    /// The provider id currently downloading, so its row can say so.
    pub downloading: Option<String>,
}

impl Default for SubtitleSearch {
    fn default() -> Self {
        Self {
            open: false,
            language: "eng".into(),
            loading: false,
            results: Vec::new(),
            error: None,
            downloading: None,
        }
    }
}

/// The next language in the preference cycle, wrapping to "Any".
fn next_language(current: &str) -> String {
    let index = State::PREFERRED_LANGUAGES
        .iter()
        .position(|(code, _)| *code == current)
        .unwrap_or(0);
    let next = (index + 1) % State::PREFERRED_LANGUAGES.len();
    State::PREFERRED_LANGUAGES[next].0.to_string()
}

/// The player's own subtitle overlay: which text track, its cues, and the reader's delay and
/// size. Session-local on purpose; nothing here is written to disk or the server.
pub struct Subtitles {
    pub tracks: Vec<jellyfin_api::SubtitleTrack>,
    /// The media source the tracks came from, for the subtitle URL.
    pub source: Option<String>,
    /// Index into `tracks`, not the server's stream index.
    pub selected: Option<usize>,
    pub cues: Vec<crate::subtitles::Cue>,
    pub delay_ms: i64,
    pub size: f32,
    pub loading: bool,
    pub error: Option<String>,
    /// A selected PGS/VobSub track and its current RGBA rectangles.
    pub image: Option<crate::image_subtitles::ImageSubtitle>,
    pub image_loading: bool,
    pub image_error: Option<String>,
    /// The track list / delay / size panel above the transport controls.
    pub open: bool,
    /// A sync against the audio is decoding right now.
    pub syncing: bool,
    /// The last sync's verdict, shown under the button: "Synced +1.8 s", "No clear match".
    pub sync_note: Option<String>,
}

impl Default for Subtitles {
    fn default() -> Self {
        Self {
            tracks: Vec::new(),
            source: None,
            selected: None,
            cues: Vec::new(),
            delay_ms: 0,
            size: 1.0,
            loading: false,
            error: None,
            image: None,
            image_loading: false,
            image_error: None,
            open: false,
            syncing: false,
            sync_note: None,
        }
    }
}

/// The episodes before and after the one playing, when the series has them.
pub type EpisodeNeighbours = (Option<Item>, Option<Item>);

/// One player panel at a time. The screen renders an `if/else if` chain, so two flags left set
/// would hide one panel and reveal the other when the visible one closed. Every open and close
/// goes through `State::open_player_panel` so that cannot happen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayerPanel {
    #[default]
    None,
    Audio,
    Subtitles,
    Quality,
    Chapters,
    Queue,
    Sleep,
    Goto,
    Gear,
}

/// Which layers were open at the last focus check, so a newly opened menu is focused once.
#[derive(Default)]
struct FocusLayers {
    /// Whether the connect screen has handed over to the signed-in app.
    ready: bool,
    /// Whether the Quick Connect card replaced the sign-in form.
    quick: bool,
    /// Whether the controls sheet opened.
    shortcuts: bool,
    shelf: bool,
    filters: bool,
    genres: bool,
    playlist_picker: bool,
    collection_picker: bool,
    playlist_create: bool,
    cast_picker: bool,
    preplay: bool,
    still_watching: bool,
    resume_conflict: bool,
    quality: bool,
    sleep: bool,
    goto: bool,
    card: bool,
    home_rails: bool,
    gear: bool,
    gear_visible: bool,
    subtitles: bool,
    subtitle_search: bool,
    audio: bool,
    chapters: bool,
    queue: bool,
}

/// A poster hover preview. Trickplay frames are silent by construction: there is no audio
/// track to forget to mute, and no second pipeline to fail.
#[derive(Debug, Clone)]
pub struct HoverPreview {
    pub item_id: String,
    pub since: rune::time::Instant,
    /// The item with its trickplay manifest, once the hover request answered.
    pub item: Option<Item>,
    pub requested: bool,
    /// The current sprite tile and the position it shows.
    pub tile: Option<String>,
    pub frame_ms: i64,
    pub tile_at: Option<rune::time::Instant>,
}

/// How deep a route sits, used only to give the page transition a direction. A push rises
/// from below; Back settles from above; two top-level tabs crossfade.
fn route_depth(route: &Route) -> i8 {
    match route {
        Route::Home => 0,
        Route::Libraries
        | Route::Search { .. }
        | Route::Remote
        | Route::Downloads
        | Route::LiveTv
        | Route::Settings
        | Route::Seerr => 1,
        Route::Library { .. } | Route::SeerrDetail { .. } => 2,
        Route::Detail { .. } => 3,
        Route::Person { .. } | Route::SeerrPerson { .. } => 4,
    }
}

/// A web page without JSPI (Tizen 9) freezes for every request. It keeps the first paint and
/// skips the optional rails and detail rows rather than paying a second or more of stalls for
/// them; the item, its cast, seasons and playback still load.
pub(crate) const LEAN_FETCH: bool = cfg!(all(target_arch = "wasm32", not(feature = "jspi")));

pub struct State {
    pub config: Config,
    pub server: TextEdit,
    pub user: TextEdit,
    pub password: TextEdit,
    pub step: Step,
    pub worker: Worker,
    /// Continue Watching alone: it lands first and lets the screen paint while the rails are
    /// still in flight.
    home_watching: Latest<Result<Vec<Item>, String>>,
    /// The libraries and their Recently Added rails, which land after Continue Watching.
    home_rails: Latest<Result<HomeRails, String>>,
    pub home_data: HomeData,
    home_next_up: Latest<Vec<Item>>,
    home_upcoming: Latest<Vec<Item>>,
    home_on_now: Latest<Vec<Item>>,
    home_recently_played: Latest<Vec<Item>>,
    home_collections: Latest<Vec<Item>>,
    pub home_loaded: bool,
    pub home_error: Option<String>,
    pub home_rails_open: bool,
    /// Whether the person page shows the whole filmography instead of its first 36 cards.
    pub person_show_all: bool,
    /// The hub's local filter; it never reaches the server.
    pub hub_filter: rune::TextEdit,
    home_started: bool,
    /// The app booted onto a `runefin://` link: the home's rails wait until the reader goes
    /// Home, rather than freezing the page ahead of the item the link asked for.
    home_deferred: bool,
    pub image_cache: Option<ImageCache>,
    pub images: HashMap<String, Image>,
    /// 27×17 RGBA washes painted behind a poster while the full image fades in.
    pub placeholders: HashMap<String, Pixels>,
    pub requested_images: HashSet<String>,
    /// Keys the current screen asked for. The decoded-image cache evicts around them, so a
    /// screen does not blank while it is open just because another menu filled the cache.
    pub current_images: HashSet<String>,
    last_route: Route,
    /// The last route change's depth: positive is a push, negative is Back, zero is a tab.
    pub nav_delta: i8,
    pub image_notice: Option<String>,
    image_order: VecDeque<String>,
    /// Keys whose full image is still held at zero opacity for the placeholder beat.
    image_fades: HashMap<String, Instant>,
    /// Decoded image payloads queued on Tizen so texture uploads never stall Mali-G51 mid-scroll;
    /// flushed in a single batch once input is briefly idle.
    pub(super) pending_images: VecDeque<Msg>,
    /// Timestamp of the most recent user key/remote input, used on Tizen to defer GPU texture
    /// uploads until active D-pad scrolling pauses.
    pub(super) last_input_at: Option<Instant>,
    /// On Tizen, below-the-fold Detail sections (Seasons/Episodes, Cast, Extras, Similar) mount
    /// one frame after the hero so opening an item renders above-the-fold immediately.
    pub detail_below_fold_ready: bool,
    pub(super) detail_opened_at: Option<Instant>,
    pub route: Route,
    /// Where a library page returns to: the hub when opened there, Home otherwise.
    library_return: Route,
    /// The last libraries opened on this device, newest first; the hub's Recent row.
    pub recent_libraries: Vec<String>,
    /// A Home rail's full grid, shown over Home without pushing a route.
    pub shelf: Option<HomeShelf>,
    pub library: Option<LibraryState>,
    /// The library is in multi-select mode; clicking a card toggles it instead of opening.
    pub library_selecting: bool,
    pub library_selected: std::collections::HashSet<String>,
    /// The playlist page is showing its remove controls. Never on for a normal library.
    pub playlist_editing: bool,
    playlist_remove_load: Latest<Result<(), String>>,
    pub library_page: Latest<LibraryPage>,
    /// Header counts for the current view: unwatched, missing and unaired.
    library_counts: Latest<LibraryCounts>,
    library_facets: Latest<LibraryFacets>,
    hover_preview_load: Latest<(String, Option<Item>)>,
    library_genres: Latest<Result<Vec<Item>, String>>,
    pub detail: Option<DetailState>,
    pub person: Option<PersonPage>,
    person_return: Route,
    person_detail: Option<DetailState>,
    person_latest: Latest<Result<PersonLoad, String>>,
    seerr_person_load: Latest<Result<PersonBundle, String>>,
    pub detail_page: Latest<DetailPage>,
    /// A `runefin://play/<id>` link's item fetch, before it becomes a player.
    deep_link_load: Latest<Result<Item, String>>,
    /// A link that arrived before sign-in/home, applied once both are ready.
    pending_deep_link: Option<crate::deep_link::DeepLink>,
    /// "More like this" loads beside the page: recommendations must never delay the hero.
    detail_similar_load: Latest<Result<Vec<Item>, String>>,
    /// The item the pending recommendations belong to, so a late answer for a page the reader
    /// already left never lands on the new one.
    detail_similar_for: Option<String>,
    pub detail_episodes: Latest<EpisodesPage>,
    pub detail_return: Route,
    pub detail_return_focus: Option<String>,
    pub overlay_return_focus: Option<String>,
    /// Earlier detail pages when one detail opens another (a collection member), newest last.
    detail_stack: Vec<(DetailState, Route)>,
    pub detail_notice: Option<String>,
    /// IMDb is not in Jellyfin's schema; it comes from OMDb when a key is configured.
    pub detail_imdb: Option<f64>,
    detail_imdb_for: Option<String>,
    /// The pressed card's shared-element id, so its poster flies to the detail page's poster even
    /// when another rail shows the same series (`card` names its id per rail).
    pub detail_match_id: Option<String>,
    /// The rails on screen came from `home_cache` and the server has not answered yet: the next
    /// home answer replaces them.
    pub home_from_cache: bool,
    /// The end card has been read aloud once for this episode (`Tx::announce`), so a reader hears
    /// "Up next" when it opens without hearing it again every frame.
    pub next_up_announced: bool,
    /// Special features for the open detail page.
    pub detail_extras: Vec<Item>,
    /// Collections this item belongs to.
    pub detail_collections: Vec<Item>,
    detail_collections_for: Option<String>,
    detail_collections_load: Latest<Result<Vec<Item>, String>>,
    /// Theme media carried by (or inherited from) the open detail page.
    pub detail_theme_songs: Vec<Item>,
    pub detail_theme_videos: Vec<Item>,
    detail_theme_load: Latest<Result<jellyfin_api::ThemeMedia, String>>,
    detail_theme_for: Option<String>,
    /// A theme song is decoration, not playback: it is separate from the in-app session.
    pub theme_audio: Option<crate::player::Player>,
    pub theme_audio_title: Option<String>,
    theme_audio_load: Latest<Result<crate::player::Player, String>>,
    theme_audio_starting: bool,
    /// A muted theme video behind the hero. Off by default; the toggle starts it.
    pub theme_video: Option<crate::player::Player>,
    pub theme_video_on: bool,
    theme_video_load: Latest<Result<crate::player::Player, String>>,
    theme_video_starting: bool,
    /// (local ms, server ms) when this device and the server disagree after a crash.
    pub resume_conflict: Option<(i64, i64)>,
    detail_extras_for: Option<String>,
    detail_extras_load: Latest<Result<Vec<Item>, String>>,
    detail_imdb_load: Latest<Result<(String, Option<f64>), String>>,
    imdb_ratings: Option<crate::imdb::ImdbRatings>,
    imdb_ratings_loading: bool,
    imdb_ratings_error: Option<String>,
    imdb_ratings_load: Latest<Result<crate::imdb::ImdbRatings, String>>,
    /// OMDb API key, typed in Settings and stored in the 0600 config.
    pub omdb_key: TextEdit,
    /// The Downloads folder as typed in Settings; "Use this folder" applies it.
    pub downloads_path: TextEdit,
    /// The optional Seerr companion's Settings buffers and last probe.
    pub seerr: SeerrState,
    /// Downloads: the manifest the page draws, and the queue the worker fills.
    pub downloads: DownloadsState,
    seerr_probe: Latest<Result<SeerrProbe, String>>,
    seerr_requests: Latest<Result<seerr_state::SeerrRequestsLoad, String>>,
    seerr_counts: Latest<Result<RequestCounts, String>>,
    seerr_summaries: Latest<Result<seerr_state::SummaryBatch, String>>,
    seerr_discover: Latest<Result<SeerrDiscover, String>>,
    seerr_search: Latest<Result<SearchResults, String>>,
    seerr_detail_load: Latest<Result<Details, String>>,
    seerr_detail_for: Option<(String, u64)>,
    seerr_series_load: Latest<Result<seerr_api::TvDetails, String>>,
    seerr_library_load: Latest<Result<seerr_state::LibraryRows, String>>,
    seerr_genres: Latest<Result<seerr_state::GenrePair, String>>,
    seerr_browse: Latest<Result<seerr_api::SearchResults, String>>,
    seerr_search_global: Latest<Result<seerr_api::SearchResults, String>>,
    seerr_browse_for: Option<(DiscoverFilters, u32)>,
    seerr_series_for: Option<u64>,
    /// The right-click menu on a poster, drawn in-app.
    pub card_menu: Option<CardMenu>,
    /// LAN servers the discovery handshake found, for the connect screen.
    pub discovered: Vec<crate::discovery::DiscoveredServer>,
    pub discovering: bool,
    discovery_load: Latest<Vec<crate::discovery::DiscoveredServer>>,
    /// Holds the idle/sleep inhibitor while a video plays.
    pub idle: idle::IdleGuard,
    /// The "Add to playlist" picker, opened from a detail page or a card's item menu.
    pub playlist_picker_open: bool,
    pub playlist_picker_item: Option<Item>,
    /// The ids the picker will add; a bulk selection uses this instead of one detail item.
    pub playlist_picker_ids: Option<Vec<String>>,
    playlist_add_load: Latest<Result<(), String>>,
    /// The add waiting for its answer, so a successful one can offer Undo.
    pub(crate) playlist_add_pending: Option<(String, String, String)>,
    /// The "Add to collection" picker, opened from a detail page or a card's item menu.
    pub collection_picker_open: bool,
    pub collection_picker_item: Option<Item>,
    /// The ids the picker will add; a bulk selection uses this instead of one detail item.
    pub collection_picker_ids: Option<Vec<String>>,
    /// Box sets on the server, loaded when the picker opens.
    pub collection_choices: Vec<Item>,
    pub collection_choices_loading: bool,
    collection_choices_load: Latest<Result<Vec<Item>, String>>,
    collection_add_load: Latest<Result<(), String>>,
    collection_add_pending: Option<(String, String)>,
    /// The "New playlist" prompt: naming a playlist that starts with the current item.
    pub playlist_create_open: bool,
    pub playlist_new_name: TextEdit,
    playlist_create_load: Latest<Result<Item, String>>,
    /// "Play on…": the item waiting for a target session, and the sessions on offer.
    pub cast_picker_open: bool,
    pub cast_item: Option<Item>,
    pub cast_sessions: Vec<jellyfin_api::SessionInfo>,
    pub cast_loading: bool,
    cast_sessions_load: Latest<Result<Vec<jellyfin_api::SessionInfo>, String>>,
    cast_send_load: Latest<Result<(), String>>,
    /// An in-player "Continue on…": stop this player only after the server accepted the send.
    pub transfer_after_cast: bool,
    /// A short message over the page, e.g. "Added to the playlist". Cleared by its own timer.
    pub toast: Toast,
    pub detail_overview_open: bool,
    pub detail_tech_open: bool,
    pub playback_start: Latest<Result<PlaybackHandle, Failure>>,
    pub playback: Option<PlaybackSession>,
    pub launching: bool,
    pub playback_error: Option<String>,
    pending_play: Option<PendingPlay>,
    next_playback: u64,
    pub search: SearchState,
    pub search_latest: Latest<SearchLoad>,
    pub search_hints: Latest<Result<Vec<jellyfin_api::SearchHint>, String>>,
    search_return: Route,
    pub remote: RemoteState,
    pub remote_latest: Latest<Result<Vec<jellyfin_api::SessionInfo>, String>>,
    pub live: LiveState,
    /// Opt-in desktop notifications; the in-app toast is always shown.
    pub notifications: bool,
    /// Player shortcuts the reader has remapped.
    pub key_bindings: KeyBindings,
    /// The action waiting for its next key, or `None` when not rebinding.
    pub rebinding: Option<ShortcutAction>,
    /// Live programs the reader asked to be reminded about, persisted locally.
    pub live_reminders: Vec<LiveReminder>,
    /// A reminder that already fired this run, so one minute produces one toast.
    reminders_fired: HashSet<String>,
    last_reminder_check: Instant,
    pub quick: Option<QuickLogin>,
    quick_start: Latest<Result<QuickStart, Failure>>,
    quick_poll: Latest<Result<QuickConnectState, Failure>>,
    quick_auth: Latest<Result<AuthResult, Failure>>,
    live_latest: Latest<Result<crate::state::live_state::LiveLoad, String>>,
    live_open: Latest<Result<jellyfin_api::LiveStream, Failure>>,
    live_close: Latest<Result<(), String>>,
    /// A channel chosen while the old tuner is still closing. The server refuses a second
    /// open before the first close lands, so the next channel waits for that answer.
    pending_zap: Option<Item>,
    pending_live: Option<Item>,
    pub in_app: Option<InAppSession>,
    pub in_app_fill: bool,
    /// 0.5–2.0; GStreamer holds the rate, this is what the OSD labels.
    pub in_app_speed: f64,
    /// What "Play all" or "Shuffle" started: the run in playing order. Empty for a single
    /// item started from a card or a detail page.
    pub queue: Vec<Item>,
    /// Index into `queue` of the item playing now.
    pub queue_at: usize,
    /// The run's item list over the video, opened from the OSD's `2 of 4` chip.
    pub in_app_queue_open: bool,
    /// Playback preferences: the reader's defaults, not the current film's state.
    pub autoplay_next: bool,
    pub subtitle_mode: SubtitleMode,
    pub skip_mode: crate::config::SkipMode,
    pub still_watching: bool,
    pub still_watching_episodes: i64,
    pub still_watching_minutes: i64,
    pub resume_rewind_seconds: i64,
    pub downmix_stereo: bool,
    /// Compressed audio to the receiver instead of PCM. Takes effect on the next play.
    pub audio_passthrough: bool,
    pub audio_delay_ms: i64,
    pub audio_mode: crate::config::AudioMode,
    pub reduce_motion: bool,
    /// Extended-range HDR output, and what the last window actually got.
    pub hdr: crate::config::HdrMode,
    pub hdr_status: rune::HdrStatus,
    /// A pending HDR switch, applied by the frame's `poll` through `Tx::set_hdr`.
    pub hdr_pending: Option<crate::config::HdrMode>,
    /// The Settings search field; it filters the rows already on the page.
    pub settings_query: rune::TextEdit,
    pub library_search: rune::TextEdit,
    library_search_due: Option<Instant>,
    /// A run's episode count, reset when a new run starts.
    pub in_app_run_episodes: u32,
    pub in_app_last_input: Instant,
    pub in_app_play_since: Instant,
    /// When the player's clock was last queried. `query_position` and `query_duration` take the
    /// pipeline lock, which the streaming thread holds during a flush or renegotiation; asking
    /// every frame turns that into UI stalls. Ten times a second is plenty for the bar.
    pub in_app_query_at: Instant,
    /// Why the integrated player refused the last item. Kept so a failed mpv fallback can say
    /// both reasons instead of only "mpv isn't installed".
    pub last_in_app_error: Option<String>,
    pub still_watching_open: bool,
    pub still_watching_next: Option<Item>,
    /// When the card opened, so its 60 s countdown can stop the run quietly.
    pub still_watching_since: Option<Instant>,
    pub still_watching_countdown: i64,
    /// Last percentage applied by the sleep timer's 20 s fade.
    pub sleep_fade_percent: i64,
    pub sleep_deadline: Option<Instant>,
    pub sleep_end_of_episode: bool,
    pub in_app_sleep_open: bool,
    pub in_app_quality_open: bool,
    pub in_app_goto_open: bool,
    /// The settings sheet. `returns` keeps it on screen after a row opened a panel, so closing
    /// that panel comes back here instead of dropping the reader on the picture.
    pub in_app_gear_open: bool,
    pub in_app_gear_returns: bool,
    pub in_app_goto: rune::TextEdit,
    /// A–B loop points, in milliseconds. Both set means the loop is active.
    pub loop_a: Option<i64>,
    pub loop_b: Option<i64>,
    /// Last known local position per item, loaded once at startup and written off-thread.
    checkpoints: std::collections::HashMap<String, i64>,
    checkpoint_at: Instant,
    pub subtitle_background: SubtitleBackground,
    /// Typography for the player's own text overlay. ASS inline styling still wins where the
    /// script sets it; these are the reader's defaults for plain SRT/VTT cues.
    pub subtitle_font: SubtitleFont,
    pub subtitle_color: SubtitleColor,
    pub subtitle_outline: SubtitleOutline,
    pub subtitle_position: SubtitlePosition,
    pub subtitle_style: SubtitleStyle,
    pub subtitle_opacity: f32,
    pub subtitle_background_opacity: f32,
    /// Three-letter language codes; empty means no preference.
    pub subtitle_language: String,
    pub audio_language: String,
    pub seek_step_ms: i64,
    /// 0–2; mirrored from GStreamer for the volume slider's knob.
    pub in_app_volume: f64,
    /// The root view's measured size, saved on close so the next launch opens at the same size.
    pub window_size: (f32, f32),
    /// Whether the window is borderless-fullscreen. The shell applies `pending_fullscreen`
    /// once, in `poll`, so handlers never need a `Tx`.
    pub fullscreen: bool,
    pub pending_fullscreen: Option<bool>,
    /// Physical pixels per logical point at the last window sample. Every fetched image is
    /// asked for at `base × this`: 360 px of poster is sharp at 1× and visibly soft on a 4K
    /// TV, where the same card draws over 900 physical pixels.
    pub image_scale: f32,
    /// The library rows the grid last mounted, so a scale change can fetch them again.
    pub(crate) library_image_rows: std::ops::Range<usize>,
    /// The session-bus media service, absent in headless renders and without a bus.
    mpris: Option<crate::mpris::Mpris>,
    /// The root view's screen origin, for the next launch. Compositor-owned position is not
    /// guaranteed on Wayland; a rejected request simply leaves the default placement.
    pub window_position: (f32, f32),
    /// A library-wide run being fetched from the server: `(items, shuffle)`.
    queue_load: Latest<(Vec<Item>, bool)>,
    /// The user's playlists, for the sidebar. Loaded beside the home rails; a failure is an
    /// empty section, not a broken home.
    pub playlists: Vec<Item>,
    playlists_load: Latest<Result<Vec<Item>, String>>,
    pub in_app_minimized: bool,
    pub sidebar_collapsed: bool,
    pub shortcuts_open: bool,
    pub osd_visible: bool,
    osd_hide_at: Option<Instant>,
    /// The OSD just appeared: the next poll asks Rune to focus the timeline once.
    osd_focus_pending: bool,
    /// Focus attempts left for the end-of-episode card's Play now button. The card mounts a
    /// frame after the poll that notices it, so the request is made twice.
    in_app_next_focus: u8,
    /// Whether the end-of-episode card was offered on the previous poll.
    in_app_next_offered: bool,
    pub in_app_start: Latest<Result<InAppStart, Failure>>,
    /// The detail page's playback negotiation and its hidden preload, for a page without JSPI.
    play_prefetch: Latest<Result<PrefetchedPlayback, Failure>>,
    pub prefetched_playback: Option<PrefetchedPlayback>,
    /// A YouTube trailer download in flight; the detail button shows its progress.
    pub trailer_loading: bool,
    trailer_load: Latest<Result<(String, std::path::PathBuf), String>>,
    pub in_app_segments: Vec<MediaSegment>,
    pub in_app_segments_load: Latest<Result<Vec<MediaSegment>, String>>,
    pub in_app_subtitles: Subtitles,
    /// Bring every film to one level before the reader's volume.
    pub loudness: bool,
    /// Measured levels, by item id; read at session start, written as they are taken.
    pub loudness_cache: std::collections::HashMap<String, crate::loudness::Stored>,
    /// A measurement in flight, and the item it belongs to.
    loudness_load: Latest<Option<crate::loudness::Measurement>>,
    loudness_for: Option<String>,
    /// Aligning the cues to the audio: the decoded window's verdict, or the reason there is none.
    subtitle_sync: Latest<Result<Option<crate::subtitle_sync::Alignment>, String>>,
    /// Seconds of audio the probe has decoded, read by the panel while it waits.
    pub subtitle_sync_progress: Arc<std::sync::atomic::AtomicU64>,
    /// Stops the probe when the panel closes, the episode stops or another track is chosen.
    subtitle_sync_cancel: Arc<AtomicBool>,
    /// The progress the last frame showed, so a frame is drawn only when it moves.
    subtitle_sync_seen: u64,
    pub in_app_subtitle_search: SubtitleSearch,
    in_app_subtitle_search_load: Latest<Result<Vec<jellyfin_api::RemoteSubtitle>, String>>,
    in_app_subtitle_download_load: Latest<Result<(), String>>,
    /// Stream indexes that existed before an online subtitle download, so the new track can be
    /// picked out of the refreshed list and selected for the viewer.
    pending_subtitle_before: Option<Vec<i32>>,
    in_app_subtitle_load: Latest<Result<SubtitleCues, String>>,
    in_app_image_load: Latest<Result<(usize, crate::image_subtitles::ImageSubtitle), String>>,
    in_app_streams_load: Latest<Result<PlaybackStreams, String>>,
    pub in_app_audio_tracks: Vec<jellyfin_api::AudioTrack>,
    pub in_app_audio_open: bool,
    /// A language preference or the viewer has already picked an audio track this session.
    in_app_audio_chosen: bool,
    /// A browser can only switch audio by opening the server's stream for that track again, so
    /// the chosen index is carried into the next start for this item. Native switches in place.
    pub(crate) in_app_audio_index: Option<i32>,
    pub(crate) in_app_audio_for: Option<String>,
    /// The playing file's technical summary for the stats overlay.
    pub in_app_video: Option<(String, i32, i32, Option<String>)>,
    pub in_app_container: Option<String>,
    pub in_app_stats: bool,
    /// The episode before the one playing, so a rewatch can step back without leaving.
    pub in_app_prev: Option<Item>,
    in_app_neighbours_load: Latest<Result<EpisodeNeighbours, String>>,
    /// The chapter list over the video. Chapter marks stay in the seek bar either way.
    pub in_app_chapters_open: bool,
    /// The episode after the one playing, so the last 30 s can offer it and EOS can roll on.
    pub in_app_next: Option<Item>,
    pub in_app_next_dismissed: bool,

    /// Pointer position and time under the timeline, for trickplay preview.
    pub in_app_hover: Option<(f32, i64)>,
    pub in_app_seek_width: f32,
    /// True once a real pointer move has rested on the timeline; the first hover-change of a
    /// fresh frame is not a leave, so it must not clear a preview the scene seeded.
    in_app_hover_armed: bool,
    in_app_trickplay_key: Option<String>,
    trickplay_tiles: std::collections::VecDeque<String>,
    /// A tile fetch waiting for the pointer to settle. Nothing is queued while a drag is in
    /// motion; the preview shows its loading card until the resting tile arrives.
    trickplay_due: Option<(Item, i64, Instant)>,
    pub in_app_launching: bool,
    pending_in_app: Option<PendingInApp>,
    waker: Option<rune::Waker>,
    /// Last viewport position per library id, restored when the library is reopened.
    library_scrolls: HashMap<String, f32>,
    /// Applied by `main::poll` with `Tx::scroll_to_y`.
    pending_scroll: Option<f32>,
    /// The media source chosen on the detail Version row for the next play.
    pub in_app_source: Option<String>,
    /// The item the pending source belongs to; a stale choice never leaks to another film.
    pub in_app_source_for: Option<String>,
    /// The last version chosen per item, so reopening a film keeps the edition.
    pub version_choices: std::collections::HashMap<String, String>,
    /// The last quality chosen; Auto keeps direct play first.
    pub playback_quality: crate::config::PlaybackQuality,
    /// Quality chosen per item; a re-open keeps the edition's cap.
    pub quality_choices: std::collections::HashMap<String, crate::config::PlaybackQuality>,
    /// Home ids hidden locally. No server write: this is this window's opinion.
    pub hidden_home: std::collections::HashSet<String>,
    pub spoiler_guard: bool,
    pub saved_views: Vec<crate::config::SavedView>,
    pub home_hero: bool,
    /// Opt-in trickplay previews while the pointer rests on a poster.
    pub hover_preview_enabled: bool,
    pub hover_preview: Option<HoverPreview>,
    pub light_theme: bool,
    /// The running interface mode. The saved choice is `config.ui_mode`; a change needs a
    /// restart because the layout scale is fixed at window creation.
    pub big_screen: bool,
    /// Settings changed the saved mode this session, so the card shows that pending choice and
    /// the restart note instead of the mode the window is running.
    pub ui_mode_restart: bool,
    /// The big-screen launch or a route change asks for focus on the screen's first item.
    pub focus_first: bool,
    /// The key the app last asked Rune to focus; a card compares it in its layout callback.
    pub focused_key: Option<String>,
    /// The focused poster's drawn rect, for the halo that must paint outside a rail's clip.
    pub focused_card_rect: Option<[f32; 4]>,
    /// The user's intended horizontal column for vertical D-pad moves so crossing a narrower
    /// row (like the hero or a short rail) does not permanently drift focus toward the edge.
    pub nav_col: Option<usize>,
    /// The route the last focus request was for, so a route change arms `focus_first` once.
    focus_route: Option<Route>,
    /// Layer-open edges, so a menu that appears takes focus once instead of every poll.
    focus_layers: FocusLayers,
    /// The card that opened the item menu, so closing it returns focus there.
    card_menu_focus: Option<String>,
    pub high_contrast: bool,
    /// The in-app on-screen keyboard; `mode` is the saved preference.
    pub keyboard: Keyboard,
    /// Started as the Media mode of the three-mode SteamOS session. Shows the mode controls
    /// and writes the first-frame ready marker for the host supervisor.
    pub media: bool,
    pub media_ready: bool,
    /// A mode switch that must end this process with a specific code (42 Game, 43 Desktop,
    /// 0 restart). `main`'s poll shuts down and exits after the frame.
    pub pending_exit: Option<i32>,
    /// Reader text size applied to every type token.
    pub text_scale: f32,
    pub mpris_shuffle: bool,
    /// The last poster path published to MPRIS, keyed by item id. Resolving it calls
    /// `Path::exists`; doing that on every presented frame was a syscall per video frame.
    mpris_art_cache: std::cell::RefCell<Option<(String, String)>>,
    tray: Option<rune::Tray>,
    tray_events: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<rune::TrayEvent>>>,
    tray_tooltip: String,
    /// A tray/menu action the frame could not carry out itself; `main`'s poll applies it with a
    /// `Tx` or the app handle.
    pub quit_requested: bool,
    pub open_requested: bool,
    /// The last title handed to the window manager, so it is only set when it changes.
    window_title: String,
    /// Local watch history, newest last.
    pub history: Vec<crate::history::HistoryEntry>,
    pub history_ms: i64,
    /// A place to reopen after the first Home load; set from the config.
    pending_place: Option<crate::config::LastPlace>,
    /// The pre-playback summary sheet on the detail page.
    pub preplay_open: bool,
    /// Set by the image cache's waker; a decoded poster is a reason to draw.
    image_dirty: Arc<AtomicBool>,
    /// False until `setup`, so headless tests never start a network request.
    fetch_home: bool,
    /// False for states built from `from_config` in tests: a test must not rewrite the user's
    /// real session file.
    persist: bool,
}

/// Whether startup reopens a saved screen other than Home, so cached Home rails should not
/// queue artwork requests before that screen takes over.
fn saved_place_opens_other_screen(place: Option<&crate::config::LastPlace>) -> bool {
    matches!(
        place.map(|p| p.kind.as_str()),
        Some("library" | "detail" | "livetv")
    )
}

impl State {
    pub fn new() -> State {
        let mut state = State::from_config(Config::load());
        state.persist = true;
        // Before the window exists: the rails this reader last saw, so the first frame paints
        // them and the server's answers replace them a few hundred milliseconds later. A cache
        // hit here is one file read on the thread that is already waiting for the GPU.
        state.loudness_cache = crate::loudness::load();
        if state.is_signed_in() {
            let config = &state.config;
            if let Some(home) = crate::home_cache::load(
                &config.server_url,
                &config.user_id,
                crate::home_cache::now_secs(),
            ) {
                state.home_data = home;
                state.home_loaded = true;
                state.home_from_cache = true;
                crate::bench::mark("bench.home.cache");
                // The posters come from the image cache on disk, but only a request brings them:
                // without this the cached rails would stay grey until the fresh answer landed.
                // A saved library/detail/live page opens instead of Home, so leave the cached
                // rails' artwork unrequested until the reader actually returns Home.
                if !saved_place_opens_other_screen(state.pending_place.as_ref()) {
                    state.request_images();
                }
            }
        }
        state
    }

    /// The testable half of `new`: no disk. A stored session opens straight onto the home screen;
    /// a revoked token is found on the first real request (M2) and bounces back here.
    pub fn from_config(config: Config) -> State {
        let step = if config.has_session() {
            Step::Ready {
                server_name: if config.server_name.is_empty() {
                    config.server_url.clone()
                } else {
                    config.server_name.clone()
                },
            }
        } else {
            Step::Idle
        };
        let mut server = TextEdit::new(config.server_url.clone());
        server.focused = config.server_url.is_empty();
        let mut user = TextEdit::new(config.user_name.clone());
        user.focused = !config.server_url.is_empty() && config.user_name.is_empty();
        let big_screen = config.big_screen();
        let mut state = State {
            server,
            user,
            password: TextEdit::new("").secure(),
            step,
            worker: Worker::new(),
            home_watching: Latest::default(),
            home_rails: Latest::default(),
            home_data: HomeData::default(),
            home_next_up: Latest::default(),
            home_upcoming: Latest::default(),
            home_on_now: Latest::default(),
            home_recently_played: Latest::default(),
            home_collections: Latest::default(),
            home_loaded: false,
            home_error: None,
            home_rails_open: false,
            person_show_all: false,
            hub_filter: rune::TextEdit::new(""),
            home_started: false,
            home_deferred: false,
            image_cache: None,
            images: HashMap::new(),
            placeholders: HashMap::new(),
            requested_images: HashSet::new(),
            current_images: HashSet::new(),
            last_route: Route::Home,
            nav_delta: 0,
            library_return: Route::Home,
            recent_libraries: Vec::new(),
            image_notice: None,
            image_order: VecDeque::new(),
            image_fades: HashMap::new(),
            pending_images: VecDeque::new(),
            last_input_at: None,
            detail_below_fold_ready: true,
            detail_opened_at: None,
            route: Route::Home,
            shelf: None,
            library: None,
            library_selecting: false,
            library_selected: std::collections::HashSet::new(),
            playlist_editing: false,
            playlist_remove_load: Latest::default(),
            library_page: Latest::default(),
            library_counts: Latest::default(),
            library_facets: Latest::default(),
            hover_preview_load: Latest::default(),
            library_genres: Latest::default(),
            detail: None,
            person: None,
            person_return: Route::Home,
            person_detail: None,
            person_latest: Latest::default(),
            seerr_person_load: Latest::default(),
            detail_page: Latest::default(),
            deep_link_load: Latest::default(),
            pending_deep_link: None,
            detail_similar_load: Latest::default(),
            detail_similar_for: None,
            detail_episodes: Latest::default(),
            detail_return: Route::Home,
            detail_return_focus: None,
            overlay_return_focus: None,
            detail_stack: Vec::new(),
            detail_notice: None,
            detail_imdb: None,
            detail_imdb_for: None,
            detail_match_id: None,
            home_from_cache: false,
            next_up_announced: false,
            detail_extras: Vec::new(),
            detail_collections: Vec::new(),
            detail_collections_for: None,
            detail_collections_load: Latest::default(),
            detail_theme_songs: Vec::new(),
            detail_theme_videos: Vec::new(),
            detail_theme_load: Latest::default(),
            detail_theme_for: None,
            theme_audio: None,
            theme_audio_title: None,
            theme_audio_load: Latest::default(),
            theme_audio_starting: false,
            theme_video: None,
            theme_video_on: false,
            theme_video_load: Latest::default(),
            theme_video_starting: false,
            resume_conflict: None,
            detail_extras_for: None,
            detail_extras_load: Latest::default(),
            detail_imdb_load: Latest::default(),
            imdb_ratings: None,
            imdb_ratings_loading: false,
            imdb_ratings_error: None,
            imdb_ratings_load: Latest::default(),
            omdb_key: TextEdit::new(config.omdb_api_key.clone().unwrap_or_default()).secure(),
            downloads_path: TextEdit::new(config.downloads_path.clone().unwrap_or_default()),
            seerr: SeerrState::new(&config),
            downloads: DownloadsState::default(),
            seerr_probe: Latest::default(),
            seerr_requests: Latest::default(),
            seerr_counts: Latest::default(),
            seerr_summaries: Latest::default(),
            seerr_discover: Latest::default(),
            seerr_search: Latest::default(),
            seerr_detail_load: Latest::default(),
            seerr_detail_for: None,
            seerr_series_load: Latest::default(),
            seerr_library_load: Latest::default(),
            seerr_genres: Latest::default(),
            seerr_browse: Latest::default(),
            seerr_search_global: Latest::default(),
            seerr_browse_for: None,
            seerr_series_for: None,
            card_menu: None,
            discovered: Vec::new(),
            discovering: false,
            discovery_load: Latest::default(),
            idle: idle::IdleGuard::default(),
            playlist_picker_open: false,
            playlist_picker_item: None,
            playlist_picker_ids: None,
            playlist_add_load: Latest::default(),
            playlist_add_pending: None,
            collection_picker_open: false,
            collection_picker_item: None,
            collection_picker_ids: None,
            collection_choices: Vec::new(),
            collection_choices_loading: false,
            collection_choices_load: Latest::default(),
            collection_add_load: Latest::default(),
            collection_add_pending: None,
            playlist_create_open: false,
            playlist_new_name: TextEdit::new(""),
            cast_picker_open: false,
            cast_item: None,
            cast_sessions: Vec::new(),
            cast_loading: false,
            cast_sessions_load: Latest::default(),
            cast_send_load: Latest::default(),
            transfer_after_cast: false,
            toast: Toast::default(),
            playlist_create_load: Latest::default(),
            detail_overview_open: false,
            detail_tech_open: false,
            playback_start: Latest::default(),
            playback: None,
            launching: false,
            playback_error: None,
            pending_play: None,
            next_playback: 0,
            search: SearchState::new(),
            search_latest: Latest::default(),
            search_hints: Latest::default(),
            search_return: Route::Home,
            remote: RemoteState::default(),
            remote_latest: Latest::default(),
            live: LiveState {
                favorites: config
                    .live_favorites
                    .clone()
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                ..LiveState::default()
            },
            notifications: config.notifications.unwrap_or(false),
            key_bindings: config.shortcuts.clone().unwrap_or_default(),
            rebinding: None,
            live_reminders: config.live_reminders.clone().unwrap_or_default(),
            reminders_fired: HashSet::new(),
            last_reminder_check: Instant::now(),
            quick: None,
            quick_start: Latest::default(),
            quick_poll: Latest::default(),
            quick_auth: Latest::default(),
            live_latest: Latest::default(),
            live_open: Latest::default(),
            live_close: Latest::default(),
            pending_zap: None,
            pending_live: None,
            in_app: None,
            in_app_fill: false,
            in_app_speed: 1.0,
            in_app_volume: 1.0,
            queue: Vec::new(),
            queue_at: 0,
            in_app_queue_open: false,
            autoplay_next: true,
            subtitle_mode: SubtitleMode::Forced,
            skip_mode: crate::config::SkipMode::Ask,
            still_watching: true,
            still_watching_episodes: 3,
            still_watching_minutes: 90,
            resume_rewind_seconds: 10,
            downmix_stereo: false,
            audio_passthrough: false,
            audio_delay_ms: 0,
            audio_mode: crate::config::AudioMode::Off,
            reduce_motion: false,
            hdr: crate::config::HdrMode::Auto,
            hdr_status: rune::HdrStatus::Unknown,
            hdr_pending: None,
            settings_query: rune::TextEdit::new(""),
            library_search: rune::TextEdit::new(""),
            library_search_due: None,
            in_app_run_episodes: 0,
            in_app_last_input: Instant::now(),
            in_app_play_since: Instant::now(),
            in_app_query_at: Instant::now(),
            last_in_app_error: None,
            still_watching_open: false,
            still_watching_next: None,
            still_watching_since: None,
            still_watching_countdown: 60,
            sleep_fade_percent: 100,
            sleep_deadline: None,
            sleep_end_of_episode: false,
            in_app_sleep_open: false,
            in_app_quality_open: false,
            in_app_goto_open: false,
            in_app_gear_open: false,
            in_app_gear_returns: false,
            in_app_goto: rune::TextEdit::new(""),
            loop_a: None,
            loop_b: None,
            checkpoints: std::collections::HashMap::new(),
            checkpoint_at: Instant::now(),
            subtitle_background: SubtitleBackground::Dim,
            subtitle_font: config.subtitle_font.unwrap_or_default(),
            subtitle_color: config.subtitle_color.unwrap_or_default(),
            subtitle_outline: config.subtitle_outline.unwrap_or_default(),
            subtitle_position: config.subtitle_position.unwrap_or_default(),
            subtitle_style: config.subtitle_style.unwrap_or_default(),
            subtitle_opacity: config.subtitle_opacity.unwrap_or(1.0).clamp(0.2, 1.0),
            subtitle_background_opacity: config
                .subtitle_background_opacity
                .unwrap_or(1.0)
                .clamp(0.0, 1.0),
            subtitle_language: String::new(),
            audio_language: String::new(),
            seek_step_ms: 10_000,
            window_size: (0.0, 0.0),
            fullscreen: false,
            pending_fullscreen: None,
            image_scale: 1.0,
            library_image_rows: 0..0,
            mpris: None,
            window_position: (0.0, 0.0),
            queue_load: Latest::default(),
            playlists: Vec::new(),
            playlists_load: Latest::default(),
            in_app_minimized: false,
            sidebar_collapsed: false,
            shortcuts_open: false,
            osd_visible: true,
            osd_hide_at: None,
            osd_focus_pending: false,
            in_app_next_focus: 0,
            in_app_next_offered: false,
            in_app_start: Latest::default(),
            play_prefetch: Latest::default(),
            prefetched_playback: None,
            trailer_loading: false,
            trailer_load: Latest::default(),
            in_app_segments: Vec::new(),
            in_app_segments_load: Latest::default(),
            in_app_subtitles: Subtitles::default(),
            loudness: false,
            loudness_cache: std::collections::HashMap::new(),
            loudness_load: Latest::default(),
            loudness_for: None,
            subtitle_sync: Latest::default(),
            subtitle_sync_progress: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            subtitle_sync_cancel: Arc::new(AtomicBool::new(false)),
            subtitle_sync_seen: 0,
            in_app_subtitle_search: SubtitleSearch::default(),
            in_app_subtitle_search_load: Latest::default(),
            in_app_subtitle_download_load: Latest::default(),
            pending_subtitle_before: None,
            in_app_subtitle_load: Latest::default(),
            in_app_image_load: Latest::default(),
            in_app_streams_load: Latest::default(),
            in_app_audio_tracks: Vec::new(),
            in_app_audio_open: false,
            in_app_audio_chosen: false,
            in_app_audio_index: None,
            in_app_audio_for: None,
            in_app_video: None,
            in_app_container: None,
            in_app_stats: false,
            in_app_prev: None,
            in_app_neighbours_load: Latest::default(),
            in_app_chapters_open: false,
            in_app_next: None,
            in_app_next_dismissed: false,

            in_app_hover: None,
            in_app_seek_width: 0.0,
            in_app_hover_armed: false,
            in_app_trickplay_key: None,
            trickplay_tiles: std::collections::VecDeque::new(),
            trickplay_due: None,
            in_app_launching: false,
            pending_in_app: None,
            waker: None,
            library_scrolls: HashMap::new(),
            pending_scroll: None,
            in_app_source: None,
            in_app_source_for: None,
            version_choices: std::collections::HashMap::new(),
            playback_quality: crate::config::PlaybackQuality::Auto,
            quality_choices: std::collections::HashMap::new(),
            hidden_home: std::collections::HashSet::new(),
            spoiler_guard: true,
            saved_views: Vec::new(),
            home_hero: false,
            hover_preview_enabled: false,
            hover_preview: None,
            light_theme: false,
            big_screen,
            ui_mode_restart: false,
            focus_first: big_screen,
            focused_key: None,
            focused_card_rect: None,
            nav_col: None,
            focus_route: None,
            focus_layers: FocusLayers::default(),
            card_menu_focus: None,
            high_contrast: false,
            keyboard: Keyboard::new(config.keyboard.unwrap_or_default()),
            media: false,
            media_ready: false,
            pending_exit: None,
            text_scale: 1.0,
            mpris_shuffle: false,

            mpris_art_cache: std::cell::RefCell::new(None),
            tray: None,
            tray_events: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::VecDeque::new(),
            )),
            tray_tooltip: String::new(),
            quit_requested: false,
            open_requested: false,
            window_title: "Runefin".into(),
            history: Vec::new(),
            history_ms: 0,
            pending_place: config.last_place.clone(),
            preplay_open: false,
            image_dirty: Arc::new(AtomicBool::new(false)),
            fetch_home: false,
            persist: false,
            config,
        };
        state.in_app_subtitles.size = if state.config.subtitle_size > 0.0 {
            state.config.subtitle_size.clamp(0.7, 1.8)
        } else {
            1.0
        };
        state.in_app_subtitles.delay_ms = state.config.subtitle_delay_ms.clamp(-30_000, 30_000);
        state.autoplay_next = state.config.autoplay_next.unwrap_or(true);
        state.subtitle_mode = state.config.subtitle_mode.unwrap_or_default();
        state.skip_mode = state.config.skip_segments.unwrap_or_default();
        state.still_watching = state.config.still_watching.unwrap_or(true);
        state.still_watching_episodes = state
            .config
            .still_watching_episodes
            .unwrap_or(3)
            .clamp(2, 10);
        state.still_watching_minutes = state
            .config
            .still_watching_minutes
            .unwrap_or(90)
            .clamp(15, 240);
        state.resume_rewind_seconds = match state.config.resume_rewind_seconds.unwrap_or(10) {
            0 | 5 | 10 | 15 => state.config.resume_rewind_seconds.unwrap_or(10),
            _ => 10,
        };
        state.downmix_stereo = state.config.downmix_stereo.unwrap_or(false);
        state.audio_passthrough = state.config.audio_passthrough.unwrap_or(false);
        state.loudness = state.config.loudness.unwrap_or(false);
        state.audio_delay_ms = state.config.audio_delay_ms.unwrap_or(0).clamp(-100, 100);
        state.audio_mode = state.config.audio_mode.unwrap_or_default();
        state.reduce_motion = state.config.reduce_motion.unwrap_or(false);
        state.hdr = state.config.hdr();
        state.version_choices = state.config.version_choices.clone().unwrap_or_default();
        state.playback_quality = state.config.playback_quality.unwrap_or_default();
        state.quality_choices = state.config.quality_choices.clone().unwrap_or_default();
        state.spoiler_guard = state.config.spoiler_guard.unwrap_or(true);
        state.saved_views = state.config.saved_views.clone().unwrap_or_default();
        state.home_hero = state.config.home_hero.unwrap_or(true);
        state.hover_preview_enabled = state.config.hover_preview.unwrap_or(false);
        state.light_theme = state.config.light_theme.unwrap_or(false);
        crate::theme::set_light(state.light_theme);
        state.text_scale = match state.config.text_scale.unwrap_or(1.0) {
            scale if (0.85..=1.35).contains(&scale) => scale,
            _ => 1.0,
        };
        crate::theme::set_text_scale(state.text_scale);
        state.high_contrast = state.config.high_contrast.unwrap_or(false);
        crate::theme::set_high_contrast(state.high_contrast);
        state.hidden_home = state
            .config
            .hidden_home
            .clone()
            .unwrap_or_default()
            .into_iter()
            .collect();
        state.subtitle_background = state.config.subtitle_background.unwrap_or_default();
        state.subtitle_language = state.config.subtitle_language.clone().unwrap_or_default();
        state.audio_language = state.config.audio_language.clone().unwrap_or_default();
        state.seek_step_ms = state.config.seek_seconds.unwrap_or(10).clamp(5, 60) * 1000;
        state.in_app_volume = state.config.volume.unwrap_or(1.0).clamp(0.0, 2.0);
        state
    }

    /// The languages the playback preferences cycle through. Empty is "Any": the server's
    /// first track, which is what the player did before this was a preference.
    pub const PREFERRED_LANGUAGES: [(&'static str, &'static str); 7] = [
        ("", "Any language"),
        ("eng", "English"),
        ("spa", "Español"),
        ("fre", "Français"),
        ("ger", "Deutsch"),
        ("jpn", "日本語"),
        ("por", "Português"),
    ];

    pub fn cycle_autoplay_next(&mut self) {
        self.autoplay_next = !self.autoplay_next;
    }

    /// 5 → 10 → 30 → 60 → 5 seconds. Ten is the long-standing default.
    pub fn cycle_seek_step(&mut self) {
        let seconds = self.seek_step_ms / 1000;
        self.seek_step_ms = match seconds {
            5 => 10_000,
            10 => 30_000,
            30 => 60_000,
            _ => 5_000,
        };
    }

    pub fn cycle_subtitle_mode(&mut self) {
        self.subtitle_mode = self.subtitle_mode.next();
    }

    pub fn cycle_skip_mode(&mut self) {
        self.skip_mode = self.skip_mode.next();
    }

    /// Start or stop the theme song. A second press stops it. The player lives beside the
    /// detail page and is dropped on navigation.
    pub fn toggle_theme_audio(&mut self) {
        if self.theme_audio.is_some() {
            self.stop_theme_audio();
            return;
        }
        let Some(item) = self.detail_theme_songs.first() else {
            return;
        };
        let Some(client) = self.client() else {
            return;
        };
        let Some(url) = client.direct_stream_url(&item.id) else {
            return;
        };
        if self.theme_audio_starting {
            return;
        }
        self.theme_audio_starting = true;
        self.theme_audio_load
            .request(url, |url| crate::player::Player::start_audio(&url));
    }

    /// Leaving the page or starting a film stops both theme players; decoration must never
    /// outlive the screen that started it.
    pub fn stop_theme_media(&mut self) {
        self.stop_theme_audio();
        self.stop_theme_video();
    }

    pub fn stop_theme_audio(&mut self) {
        self.theme_audio_starting = false;
        self.theme_audio_load.cancel();
        if let Some(player) = self.theme_audio.take() {
            player.stop();
        }
        self.theme_audio_title = None;
    }

    /// A muted theme video behind the hero. Reduced motion and the off default keep it opt-in.
    pub fn toggle_theme_video(&mut self) {
        if self.reduce_motion {
            self.show_toast("Theme video is off while reduced motion is on.");
            return;
        }
        if self.theme_video_on {
            self.stop_theme_video();
            return;
        }
        if self.theme_video_starting {
            return;
        }
        let Some(item) = self.detail_theme_videos.first() else {
            return;
        };
        let Some(client) = self.client() else {
            return;
        };
        let Some(url) = client.direct_stream_url(&item.id) else {
            return;
        };
        // Starting a pipeline can take seconds; it belongs on the latest worker, not a handler.
        self.theme_video_starting = true;
        let waker = self.waker.clone();
        self.theme_video_load.request((url, waker), |(url, waker)| {
            crate::player::Player::start(&url, rune::NativeSurface::new(), waker)
        });
    }

    pub fn stop_theme_video(&mut self) {
        self.theme_video_on = false;
        self.theme_video_starting = false;
        self.theme_video_load.cancel();
        if let Some(player) = self.theme_video.take() {
            player.stop();
        }
    }

    /// Choose a source in the pre-playback sheet without starting playback yet.
    pub fn toggle_spoiler_guard(&mut self) {
        self.spoiler_guard = !self.spoiler_guard;
    }

    pub fn is_home_hidden(&self, item_id: &str) -> bool {
        self.hidden_home.contains(item_id)
    }

    /// The hero billboard's subject: the focused Home card, or the first visible resume item.
    pub fn hero_item(&self) -> Option<&jellyfin_api::Item> {
        crate::home::focused_hero_item(
            &self.home_data,
            self.focused_key.as_deref(),
            &self.hidden_home,
        )
    }

    pub fn hide_from_home(&mut self, item_id: String) {
        if !self.hidden_home.insert(item_id.clone()) {
            return;
        }
        self.show_undo_toast(
            "Hidden from Home.",
            crate::state::UndoAction::NotInterested { item_id },
        );
    }

    /// A one-line honest answer to "Why is this on Home?".
    pub fn explain_home_item(&mut self, item_id: &str) {
        let reason = if self.home_data.resume.iter().any(|item| item.id == item_id) {
            "Because you started it and have not finished it."
        } else if self.home_data.next_up.iter().any(|item| item.id == item_id) {
            "The next unwatched episode of a series you are watching."
        } else if self
            .home_data
            .recently_played
            .iter()
            .any(|item| item.id == item_id)
        {
            "Because you played it recently."
        } else if self
            .home_data
            .latest
            .iter()
            .flat_map(|rail| rail.items.iter())
            .any(|item| item.id == item_id)
        {
            "Recently added to one of your libraries."
        } else if self
            .home_data
            .collections
            .iter()
            .any(|item| item.id == item_id)
        {
            "A box set the server has in your collection library."
        } else {
            "The server returned it for this rail."
        };
        self.show_toast(reason);
    }

    pub fn cycle_playback_quality(&mut self) {
        self.playback_quality = self.playback_quality.next();
        if let Some(item) = self.detail.as_ref().and_then(|detail| detail.play_target()) {
            self.quality_choices
                .insert(item.id.clone(), self.playback_quality);
        }
        self.show_toast(format!("Quality: {}", self.playback_quality.label()));
    }

    pub fn set_playback_quality(&mut self, quality: crate::config::PlaybackQuality) {
        if self.playback_quality == quality {
            return;
        }
        self.playback_quality = quality;
        self.show_toast(format!("Quality: {}", quality.label()));
    }

    pub fn set_preplay_source(&mut self, source_id: String) {
        if let Some(target) = self.detail.as_ref().and_then(|detail| detail.play_target()) {
            self.version_choices
                .insert(target.id.clone(), source_id.clone());
        }
        self.in_app_source = Some(source_id);
        self.in_app_source_for = self
            .detail
            .as_ref()
            .and_then(|detail| detail.play_target())
            .map(|item| item.id.clone());
    }

    pub fn open_preplay(&mut self) {
        self.preplay_open = true;
    }

    pub fn close_preplay(&mut self) {
        self.preplay_open = false;
        self.in_app_source = None;
        self.in_app_source_for = None;
    }

    /// Put every preference back to the shipped default. Server, user and device id stay.
    pub fn reset_preferences(&mut self) {
        self.autoplay_next = true;
        self.seek_step_ms = 10_000;
        self.skip_mode = crate::config::SkipMode::Ask;
        self.still_watching = true;
        self.still_watching_episodes = 3;
        self.still_watching_minutes = 90;
        self.resume_rewind_seconds = 10;
        self.downmix_stereo = false;
        self.audio_delay_ms = 0;
        self.audio_mode = crate::config::AudioMode::Off;
        self.reduce_motion = false;
        self.subtitle_mode = crate::config::SubtitleMode::Forced;
        self.subtitle_background = crate::config::SubtitleBackground::Dim;
        self.subtitle_font = crate::config::SubtitleFont::Sans;
        self.subtitle_color = crate::config::SubtitleColor::White;
        self.subtitle_outline = crate::config::SubtitleOutline::default();
        self.subtitle_position = crate::config::SubtitlePosition::Bottom;
        self.subtitle_style = crate::config::SubtitleStyle::default();
        self.subtitle_opacity = 1.0;
        self.subtitle_background_opacity = 0.55;
        self.in_app_subtitles.size = 1.0;
        self.in_app_subtitles.delay_ms = 0;
        self.subtitle_language = String::new();
        self.audio_language = String::new();
        self.in_app_volume = 1.0;
        self.save_preferences();
        self.show_toast("Preferences reset.");
    }

    /// Write a readable copy of the current preferences next to the config. The write is on a
    /// worker thread; the toast gives the path the reader needs.
    pub fn export_preferences(&mut self) {
        self.save_preferences();
        let Ok(text) = toml::to_string_pretty(&self.config) else {
            self.show_toast("Could not serialise the preferences.");
            return;
        };
        #[cfg(target_arch = "wasm32")]
        {
            // A page has no config file: hand the TOML to the browser as a download.
            crate::download_text("runefin-preferences.toml", "text/plain", &text);
            self.show_toast("Downloaded runefin-preferences.toml.");
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(directory) = crate::config::Config::path()
                .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
            else {
                self.show_toast("No config directory to export to.");
                return;
            };
            let path = directory.join("runefin-preferences.toml");
            let target = path.clone();
            std::thread::spawn(move || {
                let _ = std::fs::write(target, text);
            });
            self.show_toast(format!("Exported to {}", path.display()));
        }
    }

    pub fn toggle_reduce_motion(&mut self) {
        self.reduce_motion = !self.reduce_motion;
        if self.reduce_motion {
            self.stop_theme_video();
        }
    }

    /// Switch HDR output between Auto and Off. The window reconfigures its surface on the next
    /// frame; the status line under the row says whether it is active or unavailable here.
    pub fn toggle_hdr(&mut self) {
        self.hdr = match self.hdr {
            crate::config::HdrMode::Auto => crate::config::HdrMode::Off,
            crate::config::HdrMode::Off => crate::config::HdrMode::Auto,
        };
        self.hdr_pending = Some(self.hdr);
        self.show_toast(match self.hdr {
            crate::config::HdrMode::Auto => "HDR output: Auto.",
            crate::config::HdrMode::Off => "HDR output: Off.",
        });
    }

    pub fn toggle_audio_passthrough(&mut self) {
        self.audio_passthrough = !self.audio_passthrough;
        self.show_toast(if self.audio_passthrough {
            "Audio passthrough: On (next play)."
        } else {
            "Audio passthrough: Off."
        });
    }

    pub fn toggle_downmix(&mut self) {
        self.downmix_stereo = !self.downmix_stereo;
        if let Some(session) = &self.in_app {
            session.player.set_downmix(self.downmix_stereo);
        }
    }

    pub fn adjust_audio_delay(&mut self, delta: i64) {
        self.audio_delay_ms = (self.audio_delay_ms + delta).clamp(-100, 100);
        if let Some(session) = &self.in_app {
            session.player.set_audio_delay(self.audio_delay_ms);
        }
    }

    pub fn cycle_audio_mode(&mut self) {
        self.audio_mode = self.audio_mode.next();
        if let Some(session) = &self.in_app {
            session.player.set_audio_dynamics(match self.audio_mode {
                crate::config::AudioMode::Off => "off",
                crate::config::AudioMode::Dialogue => "dialogue",
                crate::config::AudioMode::Night => "night",
            });
        }
    }

    pub fn cycle_resume_rewind(&mut self) {
        self.resume_rewind_seconds = match self.resume_rewind_seconds {
            0 => 5,
            5 => 10,
            10 => 15,
            _ => 0,
        };
    }

    /// A tray icon is optional: no host simply means no icon, never a failed launch.
    #[cfg(target_arch = "wasm32")]
    fn start_tray(&mut self, _waker: &rune::Waker) {}

    #[cfg(not(target_arch = "wasm32"))]
    fn start_tray(&mut self, waker: &rune::Waker) {
        let events = std::sync::Arc::clone(&self.tray_events);
        let wake = waker.clone();
        let icon = rune::TrayIcon::rgba(16, 16, [40u8, 130, 255, 255].repeat(16 * 16));
        let spec = rune::TraySpec::new("runefin", "Runefin", icon)
            .tooltip("Runefin")
            .menu(vec![
                rune::TrayItem::action("playpause", "Play / Pause"),
                rune::TrayItem::action("next", "Next"),
                rune::TrayItem::action("previous", "Previous"),
                rune::TrayItem::Separator,
                rune::TrayItem::action("stop", "Stop"),
                rune::TrayItem::Separator,
                rune::TrayItem::action("show", "Show Runefin"),
                rune::TrayItem::action("quit", "Quit"),
            ]);
        self.tray = rune::Tray::new(spec, move |event| {
            if let Ok(mut queue) = events.lock() {
                queue.push_back(event);
            }
            wake();
        })
        .ok();
    }

    /// The newest known position for an item from this device, if any.
    pub fn local_checkpoint(&self, item_id: &str) -> Option<i64> {
        self.checkpoints.get(item_id).copied()
    }

    /// Update and persist the local checkpoint. The write is off-thread.
    /// Drop a checkpoint that the server's answer has superseded.
    pub fn forget_checkpoint(&mut self, item_id: &str) {
        if self.checkpoints.remove(item_id).is_some() && self.persist {
            crate::checkpoint::save(self.checkpoints.clone());
        }
    }

    pub fn remember_checkpoint(&mut self, item_id: &str, position_ms: i64) {
        if position_ms <= 0 {
            return;
        }
        self.checkpoints.insert(item_id.to_string(), position_ms);
        self.checkpoint_at = Instant::now();
        if self.persist {
            crate::checkpoint::save(self.checkpoints.clone());
        }
    }

    pub fn toggle_still_watching(&mut self) {
        self.still_watching = !self.still_watching;
    }

    pub fn set_sleep_timer(&mut self, minutes: Option<u32>) {
        self.sleep_fade_percent = 100;
        if let Some(session) = &self.in_app {
            session.player.set_volume(self.in_app_volume);
        }
        self.sleep_end_of_episode = minutes.is_none();
        self.sleep_deadline =
            minutes.map(|minutes| Instant::now() + Duration::from_secs(u64::from(minutes) * 60));
        self.in_app_sleep_open = false;
        self.show_toast(match minutes {
            Some(minutes) => format!("Sleep timer: {minutes} min."),
            None => "Sleep at the end of this episode.".to_string(),
        });
    }

    pub fn cancel_sleep_timer(&mut self) {
        self.sleep_fade_percent = 100;
        if let Some(session) = &self.in_app {
            session.player.set_volume(self.in_app_volume);
        }
        self.sleep_deadline = None;
        self.sleep_end_of_episode = false;
        self.in_app_sleep_open = false;
        self.show_toast("Sleep timer off.");
    }

    /// Mark A, then B, then clear. A second press at or before A moves A instead.
    pub fn cycle_loop(&mut self) {
        let position = self
            .in_app
            .as_ref()
            .map_or(0, |session| session.position_ms);
        match (self.loop_a, self.loop_b) {
            (None, _) => {
                self.loop_a = Some(position);
                self.loop_b = None;
                self.show_toast("Loop point A set.");
            }
            (Some(a), None) if position > a => {
                self.loop_b = Some(position);
                self.show_toast("Loop A–B is on.");
            }
            (Some(_), None) => {
                self.loop_a = Some(position);
                self.show_toast("Loop point A moved.");
            }
            (Some(_), Some(_)) => {
                self.loop_a = None;
                self.loop_b = None;
                self.show_toast("Loop cleared.");
            }
        }
    }

    pub fn toggle_in_app_goto(&mut self) {
        let panel = if self.in_app_goto_open {
            PlayerPanel::None
        } else {
            PlayerPanel::Goto
        };
        self.open_player_panel(panel);
        self.show_in_app_osd();
    }

    pub fn submit_in_app_goto(&mut self) {
        let text = self.in_app_goto.text.trim().to_string();
        let Some(target) = parse_timecode(&text) else {
            self.show_toast("Use mm:ss or h:mm:ss.");
            return;
        };
        self.seek_in_app_to(target);
        self.in_app_goto_open = false;
    }

    pub fn toggle_quality_menu(&mut self) {
        let panel = if self.in_app_quality_open {
            PlayerPanel::None
        } else {
            PlayerPanel::Quality
        };
        self.open_player_panel(panel);
        self.show_in_app_osd();
    }

    pub fn toggle_sleep_menu(&mut self) {
        let panel = if self.in_app_sleep_open {
            PlayerPanel::None
        } else {
            PlayerPanel::Sleep
        };
        self.open_player_panel(panel);
        self.show_in_app_osd();
    }

    /// Adjust the starting volume from Settings, in 10 % steps, without a player to talk to.
    pub fn adjust_preferred_volume(&mut self, delta: f64) {
        self.in_app_volume = (self.in_app_volume + delta).clamp(0.0, 2.0);
    }

    /// Ask the LAN who is out there. The handshake blocks for under a second, so it runs on a
    /// worker like every other request.
    /// Show a short confirmation over the page. It disappears on its own; no click needed.
    pub fn show_toast(&mut self, message: impl Into<String>) {
        *self.toast.message = Some(message.into());
        *self.toast.undo = None;
        *self.toast.until = Some(Instant::now() + Duration::from_millis(2_500));
    }

    /// A toast with an Undo action stays up long enough to use it.
    pub fn show_undo_toast(&mut self, message: impl Into<String>, undo: UndoAction) {
        *self.toast.message = Some(message.into());
        *self.toast.undo = Some(undo);
        *self.toast.until = Some(Instant::now() + Duration::from_secs(8));
    }

    pub fn discover_servers(&mut self) {
        if self.discovering {
            return;
        }
        // A page cannot send the UDP broadcast the handshake needs; say so rather than spin.
        #[cfg(target_arch = "wasm32")]
        {
            self.show_toast(
                "LAN discovery needs the desktop app; type the server address.".to_string(),
            );
            return;
        }
        self.discovering = true;
        self.discovered.clear();
        self.discovery_load.request((), |()| {
            crate::discovery::discover(std::time::Duration::from_millis(900))
        });
    }

    /// Fill the Server field from a discovered server. The list stays, so a second answer is
    /// one click away.
    pub fn use_discovered(&mut self, address: String) {
        self.server = TextEdit::new(address);
        self.server.focused = false;
        self.step = Step::Idle;
    }

    pub fn cycle_subtitle_background(&mut self) {
        self.subtitle_background = self.subtitle_background.next();
    }

    /// Open a provider page in the user's browser. Only http(s) is accepted; a server string is
    /// untrusted enough that a `file:` or shell scheme must never reach the opener.
    pub fn open_url(url: &str) -> Result<(), String> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("Refusing to open a non-web trailer URL.".into());
        }
        let mut command = if cfg!(target_os = "macos") {
            std::process::Command::new("open")
        } else if cfg!(target_os = "windows") {
            let mut command = std::process::Command::new("cmd");
            command.args(["/C", "start", ""]);
            command
        } else {
            std::process::Command::new("xdg-open")
        };
        command
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|error| format!("Could not open the browser: {error}"))
    }

    pub fn cycle_subtitle_font(&mut self) {
        self.subtitle_font = self.subtitle_font.next();
    }

    pub fn cycle_subtitle_color(&mut self) {
        self.subtitle_color = self.subtitle_color.next();
    }

    pub fn cycle_subtitle_outline(&mut self) {
        self.subtitle_outline = self.subtitle_outline.next();
    }

    pub fn cycle_subtitle_position(&mut self) {
        self.subtitle_position = self.subtitle_position.next();
    }

    pub fn cycle_subtitle_style(&mut self) {
        self.subtitle_style = self.subtitle_style.next();
    }

    pub fn adjust_subtitle_opacity(&mut self, delta: f32) {
        self.subtitle_opacity = (self.subtitle_opacity + delta).clamp(0.2, 1.0);
    }

    pub fn adjust_subtitle_background_opacity(&mut self, delta: f32) {
        self.subtitle_background_opacity =
            (self.subtitle_background_opacity + delta).clamp(0.0, 1.0);
    }

    pub fn cycle_subtitle_language(&mut self) {
        self.subtitle_language = next_language(&self.subtitle_language);
    }

    pub fn cycle_audio_language(&mut self) {
        self.audio_language = next_language(&self.audio_language);
    }

    /// The label the settings row shows for a language code.
    pub fn language_label(code: &str) -> &'static str {
        Self::PREFERRED_LANGUAGES
            .iter()
            .find(|(candidate, _)| *candidate == code)
            .map(|(_, label)| *label)
            .unwrap_or("Any language")
    }

    /// Copy the session-local subtitle preferences into the config when the window closes.
    /// Called from `on_close`, not from a control handler: saving on every stepper click would
    /// put a file write on the UI thread.
    /// Everything that must happen before the process ends, from any exit path: a window close,
    /// a tray Quit, or a SIGTERM from Steam's "Exit game". Idempotent, so `on_quit` and
    /// `on_close` may both run.
    pub fn shutdown(&mut self) {
        self.save_preferences();
        self.stop_in_app();
        self.stop_playback();
    }

    /// Ask the host supervisor to change modes. The process must end with the code that
    /// `packaging/modes/runefin-mode` maps to the marker; `main`'s poll performs the shutdown
    /// and exit after this frame.
    pub fn request_exit(&mut self, code: i32) {
        self.pending_exit = Some(code);
    }

    /// The window title for the current route, when it changed. A task switcher and a media
    /// widget read this, so "Runefin" everywhere was a missed label on every screen.
    pub fn sync_window_title(&mut self) -> Option<String> {
        let title = if let Some(session) = &self.in_app {
            format!("{} — Runefin", session.item.name)
        } else {
            match &self.route {
                Route::Home | Route::Libraries => "Runefin".to_string(),
                Route::Library { .. } => format!(
                    "{} — Runefin",
                    self.library
                        .as_ref()
                        .map(|library| library.name.as_str())
                        .unwrap_or("Library")
                ),
                Route::Detail { .. } => format!(
                    "{} — Runefin",
                    self.detail
                        .as_ref()
                        .map(|detail| detail.item.name.as_str())
                        .unwrap_or("Detail")
                ),
                Route::Person { .. } => format!(
                    "{} — Runefin",
                    self.person
                        .as_ref()
                        .map(|person| person.name.as_str())
                        .unwrap_or("Person")
                ),
                Route::Search { .. } => "Search — Runefin".to_string(),
                Route::Remote => "Remote — Runefin".to_string(),
                Route::Downloads => "Downloads — Runefin".to_string(),
                Route::LiveTv => "Live TV — Runefin".to_string(),
                Route::Settings => "Settings — Runefin".to_string(),
                Route::Seerr => "Discover — Runefin".to_string(),
                Route::SeerrDetail { .. } => "Discover — Runefin".to_string(),
                Route::SeerrPerson { .. } => "Person — Runefin".to_string(),
            }
        };
        (title != self.window_title).then(|| {
            self.window_title.clone_from(&title);
            title
        })
    }

    pub fn save_preferences(&mut self) {
        let omdb = self.omdb_key.text.trim().to_string();
        self.config.omdb_api_key = if omdb.is_empty() { None } else { Some(omdb) };
        self.apply_seerr_buffers();
        if let Some(probe) = &self.seerr.probe {
            self.config.seerr_user_name = Some(probe.user.clone());
        }
        self.config.subtitle_size = self.in_app_subtitles.size;
        self.config.subtitle_delay_ms = self.in_app_subtitles.delay_ms;
        self.config.autoplay_next = Some(self.autoplay_next);
        self.config.subtitle_mode = Some(self.subtitle_mode);
        self.config.skip_segments = Some(self.skip_mode);
        self.config.still_watching = Some(self.still_watching);
        self.config.still_watching_episodes = Some(self.still_watching_episodes);
        self.config.still_watching_minutes = Some(self.still_watching_minutes);
        self.config.resume_rewind_seconds = Some(self.resume_rewind_seconds);
        self.config.downmix_stereo = Some(self.downmix_stereo);
        self.config.audio_passthrough = Some(self.audio_passthrough);
        self.config.loudness = Some(self.loudness);
        self.config.audio_delay_ms = Some(self.audio_delay_ms);
        self.config.audio_mode = Some(self.audio_mode);
        self.config.reduce_motion = Some(self.reduce_motion);
        self.config.hdr = Some(self.hdr);
        self.config.version_choices = Some(self.version_choices.clone());
        self.config.playback_quality = Some(self.playback_quality);
        self.config.quality_choices = Some(self.quality_choices.clone());
        self.config.hidden_home = Some(self.hidden_home.iter().cloned().collect());
        self.config.spoiler_guard = Some(self.spoiler_guard);
        self.config.saved_views = Some(self.saved_views.clone());
        self.config.downloads_budget_gb = Some(self.downloads_budget());
        self.config.home_hero = Some(self.home_hero);
        self.config.hover_preview = Some(self.hover_preview_enabled);
        self.config.light_theme = Some(self.light_theme);
        self.config.high_contrast = Some(self.high_contrast);
        self.config.keyboard = Some(self.keyboard.mode);
        self.config.text_scale = Some(self.text_scale);
        self.config.live_favorites = Some(self.live.favorites.iter().cloned().collect());
        self.config.live_reminders = Some(self.live_reminders.clone());
        self.config.notifications = Some(self.notifications);
        self.config.shortcuts = Some(self.key_bindings.clone());
        self.config.subtitle_background = Some(self.subtitle_background);
        self.config.subtitle_font = Some(self.subtitle_font);
        self.config.subtitle_color = Some(self.subtitle_color);
        self.config.subtitle_outline = Some(self.subtitle_outline);
        self.config.subtitle_position = Some(self.subtitle_position);
        self.config.subtitle_style = Some(self.subtitle_style);
        self.config.subtitle_opacity = Some(self.subtitle_opacity);
        self.config.subtitle_background_opacity = Some(self.subtitle_background_opacity);
        self.config.subtitle_language = Some(self.subtitle_language.clone());
        self.config.audio_language = Some(self.audio_language.clone());
        self.config.seek_seconds = Some(self.seek_step_ms / 1000);
        self.config.volume = Some(self.in_app_volume);
        if self.window_size.0 >= 1.0 && self.window_size.1 >= 1.0 {
            self.config.window_width = self.window_size.0;
            self.config.window_height = self.window_size.1;
            // Negative origins are a left-hand monitor; restoring them blindly can put the
            // window off-screen after that monitor is unplugged. Positive origins only.
            if self.window_position.0 >= 0.0 && self.window_position.1 >= 0.0 {
                self.config.window_x = Some(self.window_position.0.round() as i32);
                self.config.window_y = Some(self.window_position.1.round() as i32);
            }
        }
        if self.persist {
            let _ = self.config.save();
        }
    }

    pub fn setup(&mut self, waker: rune::Waker) {
        // Disk work belongs before the first frame, not in a handler. Headless tests never call
        // setup, so fixtures stay hermetic.
        self.checkpoints = crate::checkpoint::load();
        self.history = crate::history::load(50);
        self.load_downloads();
        crate::bench::mark("bench.setup.disk");
        if !self.media {
            self.start_tray(&waker);
        }
        crate::bench::mark("bench.setup.tray");
        self.history_ms = self.history.iter().map(|entry| entry.played_ms).sum();
        self.waker = Some(waker.clone());
        self.worker.set_waker(waker.clone());
        self.home_watching.set_waker(waker.clone());
        self.home_rails.set_waker(waker.clone());
        self.queue_load.set_waker(waker.clone());
        self.playlist_remove_load.set_waker(waker.clone());
        self.playlists_load.set_waker(waker.clone());
        self.playlist_add_load.set_waker(waker.clone());
        self.collection_choices_load.set_waker(waker.clone());
        self.collection_add_load.set_waker(waker.clone());
        self.playlist_create_load.set_waker(waker.clone());
        self.home_watching.set_waker(waker.clone());
        self.home_rails.set_waker(waker.clone());
        self.home_next_up.set_waker(waker.clone());
        self.home_upcoming.set_waker(waker.clone());
        self.home_on_now.set_waker(waker.clone());
        self.home_recently_played.set_waker(waker.clone());
        self.home_collections.set_waker(waker.clone());
        self.library_page.set_waker(waker.clone());
        self.library_counts.set_waker(waker.clone());
        self.library_facets.set_waker(waker.clone());
        self.hover_preview_load.set_waker(waker.clone());
        self.library_genres.set_waker(waker.clone());
        self.person_latest.set_waker(waker.clone());
        self.seerr_person_load.set_waker(waker.clone());
        self.cast_sessions_load.set_waker(waker.clone());
        self.cast_send_load.set_waker(waker.clone());
        self.discovery_load.set_waker(waker.clone());
        self.detail_page.set_waker(waker.clone());
        self.deep_link_load.set_waker(waker.clone());
        self.detail_similar_load.set_waker(waker.clone());
        self.detail_imdb_load.set_waker(waker.clone());
        self.detail_extras_load.set_waker(waker.clone());
        self.detail_collections_load.set_waker(waker.clone());
        self.detail_theme_load.set_waker(waker.clone());
        self.theme_video_load.set_waker(waker.clone());
        self.theme_audio_load.set_waker(waker.clone());
        self.imdb_ratings_load.set_waker(waker.clone());
        self.detail_episodes.set_waker(waker.clone());
        self.playback_start.set_waker(waker.clone());
        self.search_latest.set_waker(waker.clone());
        self.search_hints.set_waker(waker.clone());
        self.remote_latest.set_waker(waker.clone());
        self.downloads.save.set_waker(waker.clone());
        self.downloads.commit.set_waker(waker.clone());
        self.downloads.free_load.set_waker(waker.clone());
        self.downloads.reload.set_waker(waker.clone());
        self.seerr_probe.set_waker(waker.clone());
        self.seerr_requests.set_waker(waker.clone());
        self.seerr_counts.set_waker(waker.clone());
        self.seerr_summaries.set_waker(waker.clone());
        self.seerr_discover.set_waker(waker.clone());
        self.seerr_search.set_waker(waker.clone());
        self.seerr_detail_load.set_waker(waker.clone());
        self.seerr_series_load.set_waker(waker.clone());
        self.seerr_library_load.set_waker(waker.clone());
        self.seerr_genres.set_waker(waker.clone());
        self.seerr_browse.set_waker(waker.clone());
        self.seerr_search_global.set_waker(waker.clone());
        self.quick_start.set_waker(waker.clone());
        self.quick_poll.set_waker(waker.clone());
        self.quick_auth.set_waker(waker.clone());
        self.live_latest.set_waker(waker.clone());
        self.live_open.set_waker(waker.clone());
        self.live_close.set_waker(waker.clone());
        self.in_app_start.set_waker(waker.clone());
        self.play_prefetch.set_waker(waker.clone());
        self.trailer_load.set_waker(waker.clone());
        self.in_app_segments_load.set_waker(waker.clone());
        self.in_app_subtitle_search_load.set_waker(waker.clone());
        self.in_app_subtitle_download_load.set_waker(waker.clone());
        self.in_app_subtitle_load.set_waker(waker.clone());
        self.in_app_image_load.set_waker(waker.clone());
        self.in_app_streams_load.set_waker(waker.clone());
        self.in_app_neighbours_load.set_waker(waker.clone());
        self.fetch_home = true;
        // A web link is read before the app is built, so it is already waiting.
        #[cfg(target_arch = "wasm32")]
        let launching_link = self.pending_deep_link.is_some();
        #[cfg(not(target_arch = "wasm32"))]
        let launching_link = false;
        if !std::env::args().any(|arg| arg == "--snap" || arg == "--tree") {
            self.mpris = crate::mpris::Mpris::start();
        }
        crate::bench::mark("bench.setup.mpris");
        let dirty = Arc::clone(&self.image_dirty);
        let image_waker: rune::Waker = {
            let waker = waker.clone();
            Arc::new(move || {
                dirty.store(true, Ordering::Relaxed);
                waker();
            })
        };
        self.image_cache = Some(ImageCache::new(image_waker));
        crate::bench::mark("bench.setup.cache");
        if self.is_signed_in() {
            self.home_started = true;
            if launching_link {
                // The link wins over the saved place, even once Home finally loads.
                self.home_deferred = true;
                self.pending_place = None;
            } else {
                self.load_home();
                if self.seerr_configured() {
                    self.refresh_seerr_badge();
                    self.test_seerr();
                }
                // Start the restored page beside Home instead of waiting for Home to paint.
                self.restore_pending_place();
            }
            // `setup` runs before the window's wake lane is connected. A fast answer would
            // otherwise land with nowhere to go; ring once after the first frame is up. A page
            // has no thread to sleep on and polls anyway.
            #[cfg(not(target_arch = "wasm32"))]
            {
                let waker = waker.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    waker();
                });
            }
        }
    }

    /// Drop a restored place before a developer live capture picks its own route.
    pub fn forget_last_place(&mut self) {
        self.pending_place = None;
        self.config.last_place = None;
    }

    /// Reopen the last library/detail. Called from setup once the session is known and from
    /// poll as a fallback for states built without setup.
    fn restore_pending_place(&mut self) -> bool {
        let Some(place) = self.pending_place.take() else {
            return false;
        };
        match place.kind.as_str() {
            "library" => {
                if let (Some(id), Some(name)) = (place.id, place.name) {
                    self.open_library(id, name, place.collection_type);
                    self.show_toast("Returned to where you left off.");
                    return true;
                }
            }
            "detail" => {
                if let Some(id) = place.id {
                    self.open_detail(id);
                    self.show_toast("Returned to where you left off.");
                    return true;
                }
            }
            "livetv" => {
                self.open_live_tv();
                self.show_toast("Returned to where you left off.");
                return true;
            }
            _ => {}
        }
        false
    }

    pub fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Connected(Ok(session)) => self.apply_session(session),
            Msg::Connected(Err(failure)) => self.step = Step::Failed(failure),
            Msg::Image {
                key,
                bytes,
                placeholder,
            } => {
                // A tile evicted while its request was in flight must not come back: the
                // request set is forgotten by `forget_image` before the answer lands.
                if !self.requested_images.contains(&key) {
                    return;
                }
                match (bytes, &self.image_cache) {
                    (Ok(bytes), Some(cache)) => {
                        let image = cache.load(bytes);
                        // Start the off-UI-thread GPU texture upload as soon as the decode lands so a
                        // first reveal on scroll binds a resident texture with no atlas copy or upload.
                        image.warm();
                        let first = self.images.insert(key.clone(), image).is_none();
                        if let Some(rgba) = placeholder {
                            let pixels = Pixels::new();
                            pixels.set(
                                crate::image::PLACEHOLDER_WIDTH,
                                crate::image::PLACEHOLDER_HEIGHT,
                                rgba,
                            );
                            self.placeholders.insert(key.clone(), pixels);
                        }
                        if first {
                            self.image_order.push_back(key.clone());
                            if !cfg!(feature = "tizen") && self.placeholders.contains_key(&key) {
                                self.image_fades.insert(key, Instant::now());
                            }
                        }
                        self.trim_image_cache();
                    }
                    // Let the next visible/page pass retry a failed fetch.
                    (Err(_), _) => {
                        self.requested_images.remove(&key);
                    }
                    (Ok(_), None) => {
                        // The cache is not ready yet; let a later pass fetch it again.
                        self.requested_images.remove(&key);
                    }
                }
            }
            Msg::Download { id, event } => self.apply_download(id, event),
            Msg::Playback { generation, event } => self.on_playback_event(generation, event),
            Msg::Reported { kind, result } => self.on_reported(kind, result),
            Msg::Remote(result) => self.remote_command_finished(result),
            Msg::SeerrRequested(result) => {
                self.apply_seerr_requested(result.map(|request| *request))
            }
            Msg::Favorite(Ok(())) => {}
            Msg::Favorite(Err(message)) => {
                self.detail_notice = Some(format!("Could not update favourite: {message}"));
            }
            Msg::Played(Ok(())) => {}
            Msg::Played(Err(message)) => {
                self.detail_notice = Some(format!("Could not update watched state: {message}"));
            }
            Msg::Rated(Ok(())) => {}
            Msg::Rated(Err(message)) => {
                self.show_toast(format!("Could not save the rating: {message}"));
            }
            Msg::PlaylistOrder(Ok(())) => {}
            Msg::PlaylistAdded(Err(message)) => {
                self.show_toast(format!("Could not restore the entry: {message}"));
            }
            Msg::PlaylistAdded(Ok(())) => {}
            Msg::Collection(Ok(())) => {}
            Msg::Collection(Err(message)) => {
                self.show_toast(format!("Collection: {message}"));
            }
            Msg::ResumeCleared(Ok(())) => {}
            Msg::ResumeCleared(Err(message)) => {
                self.show_toast(format!(
                    "Could not remove it from Continue Watching: {message}"
                ));
            }
            Msg::PlaylistOrder(Err(message)) => {
                // The optimistic order is now wrong: re-read the server's.
                if let Some(library) = &mut self.library {
                    library.notice = Some(format!("Could not reorder the playlist: {message}"));
                }
                self.load_library_page(true);
            }
            Msg::ImagesCleared(result) => {
                self.images.clear();
                self.placeholders.clear();
                self.image_order.clear();
                self.image_fades.clear();
                self.pending_images.clear();
                self.requested_images.clear();
                self.image_notice = Some(match result {
                    Ok(count) => format!("Removed {count} cached poster(s)."),
                    Err(error) => format!("Could not clear posters: {error}"),
                });
            }
        }
    }

    /// Ask the server for the home screen. `Latest` cancels an older request, so a retry after a
    /// failure cannot be overtaken by the failure it replaces.
    pub fn load_home(&mut self) {
        if !self.fetch_home || !self.is_signed_in() {
            return;
        }
        let Some(client) = self.client() else {
            return;
        };
        if self.home_data.is_empty() {
            self.home_loaded = false;
        }
        self.home_error = None;
        let now = crate::home::now_days();
        let next_client = client.clone();
        let on_now_client = client.clone();
        let collections_client = client.clone();
        let watching_client = client.clone();
        let pins = self.config.home_libraries.clone().unwrap_or_default();
        self.home_watching.request((), move |()| {
            let t = crate::bench::timer();
            let answer = crate::home::load_watching(&watching_client, now);
            crate::bench::lap("watching", t);
            answer
        });
        // A snapshot already has the rails. On a page without JSPI refreshing all of them
        // costs several frozen frames, so only Continue Watching is refreshed; the optional
        // rails wait for a full load.
        if LEAN_FETCH && self.home_from_cache {
            return;
        }
        self.home_rails.request((), move |()| {
            let t = crate::bench::timer();
            let answer = crate::home::load_rails(&client, &pins);
            crate::bench::lap("home.rails", t);
            answer
        });
        // In parallel with the rest: this query is the slowest one on a large library, and it
        // only adds a rail, so it must not hold the first paint.
        self.home_next_up.request((), move |()| {
            let t = crate::bench::timer();
            let answer = crate::home::load_next_up(&next_client);
            crate::bench::lap("next_up", t);
            answer
        });
        self.home_on_now.request((), move |()| {
            let t = crate::bench::timer();
            let answer = crate::home::load_on_now(&on_now_client);
            crate::bench::lap("on_now", t);
            answer
        });
        self.home_collections.request((), move |()| {
            let t = crate::bench::timer();
            let answer = crate::home::load_collections(&collections_client);
            crate::bench::lap("collections", t);
            answer
        });
    }

    /// Hands the rails on screen to the on-disk snapshot, which writes them once they settle.
    fn save_home_snapshot(&self) {
        if self.persist && self.is_signed_in() {
            crate::home_cache::save_soon(
                self.config.server_url.clone(),
                self.config.user_id.clone(),
                self.home_data.clone(),
            );
        }
    }

    /// Continue Watching landed: the screen can draw. Its rails come separately, so a first
    /// paint is 130–250 ms rather than the 355–525 ms all of them together take here.
    fn apply_watching(&mut self, items: Vec<Item>) {
        self.home_data.resume = items;
        self.home_loaded = true;
        self.home_from_cache = false;
        self.home_error = None;
        self.request_current_images();
        self.save_home_snapshot();
        crate::bench::mark("bench.home.watching");
    }

    /// The libraries and their Recently Added rails landed.
    fn apply_rails(&mut self, rails: HomeRails) {
        self.home_data.libraries = rails.libraries;
        self.home_data.latest = rails.latest;
        self.home_loaded = true;
        self.home_from_cache = false;
        // Recently Played dedupes against Continue Watching, which is known by now.
        self.home_data.recently_played = crate::home::merge_recently_played(
            std::mem::take(&mut self.home_data.recently_played),
            &self.home_data.resume,
        );
        self.request_current_images();
        self.save_home_snapshot();
        crate::bench::mark("bench.home.rails");
    }

    /// A home request failed. A revoked token must not leave a dead Home behind a Retry button:
    /// the API's 401 message is the one place that distinction survives the worker boundary.
    fn home_failed(&mut self, message: String) {
        if message.contains("session expired") {
            self.sign_out();
            self.step = Step::Failed(Failure {
                stage: Stage::Credentials,
                message,
            });
            return;
        }
        self.home_loaded = true;
        self.home_from_cache = false;
        self.home_error = Some(message);
    }

    /// The air-date lookahead rides behind the first paint: it is a whole extra query and its
    /// rail sits below Next Up, so it must not compete with the rails the reader sees first.
    fn load_upcoming(&mut self) {
        if !self.fetch_home || !self.is_signed_in() {
            return;
        }
        let Some(client) = self.client() else {
            return;
        };
        self.home_upcoming.request((), move |()| {
            let t = crate::bench::timer();
            let answer = crate::home::load_upcoming(&client);
            crate::bench::lap("upcoming", t);
            answer
        });
    }

    /// The trailing rail, asked for once the first paint is out of the way.
    fn load_recently_played(&mut self) {
        if !self.fetch_home || !self.is_signed_in() {
            return;
        }
        let Some(client) = self.client() else {
            return;
        };
        self.home_recently_played.request((), move |()| {
            let t = crate::bench::timer();
            let answer = crate::home::load_recently_played(&client);
            crate::bench::lap("recently_played", t);
            answer
        });
    }

    /// Open a library from the sidebar. The first page starts immediately; the viewport returns
    /// to the position it had the last time this library was open.
    /// The libraries the sidebar shows and the D-pad can reach. Music, photo, book and
    /// audiobook libraries have no browse surface in this client, and a Playlists view is
    /// virtual: opening it as a library asks for its items and gets a 404. The app's own
    /// playlist list below the libraries opens each real playlist by id.
    pub fn sidebar_libraries(&self) -> impl Iterator<Item = &jellyfin_api::LibraryView> {
        self.home_data.libraries.iter().filter(|library| {
            !matches!(
                library.collection_type.as_deref(),
                Some("music" | "photos" | "books" | "audiobooks" | "playlists")
            )
        })
    }

    /// Open the Home rails chooser. The sheet is a layer; Back closes it.
    pub fn open_home_rails(&mut self) {
        self.home_rails_open = true;
    }

    pub fn close_home_rails(&mut self) {
        self.home_rails_open = false;
        let _ = self.config.save();
        self.load_home();
    }

    /// Toggle a library pin. Four is the cap; the selection order is the rail order.
    pub fn toggle_home_library(&mut self, id: String) {
        let mut pins = self.config.home_libraries.clone().unwrap_or_default();
        if let Some(index) = pins.iter().position(|pinned| pinned == &id) {
            pins.remove(index);
        } else if pins.len() < 4 {
            pins.push(id);
        } else {
            self.show_toast("Remove a library before adding another.");
            return;
        }
        self.config.home_libraries = Some(pins);
    }

    pub fn reset_home_libraries(&mut self) {
        self.config.home_libraries = None;
    }

    pub fn home_pins(&self) -> Vec<String> {
        self.config.home_libraries.clone().unwrap_or_default()
    }

    pub fn open_libraries(&mut self) {
        self.capture_library_scroll();
        self.stop_theme_media();
        self.route = Route::Libraries;
        self.remember_place();
        self.request_images();
    }

    /// The Back button's destination label on a library page.
    pub fn library_back_label(&self) -> &'static str {
        if matches!(self.library_return, Route::Libraries) {
            "Libraries"
        } else {
            "Home"
        }
    }

    /// Back from a library: the hub it came from, or Home.
    pub fn back_from_library(&mut self) {
        if matches!(self.library_return, Route::Libraries) {
            self.open_libraries();
        } else {
            self.go_home();
        }
    }

    pub fn open_library(&mut self, id: String, name: String, collection_type: Option<String>) {
        self.library_return = if matches!(self.route, Route::Libraries) {
            Route::Libraries
        } else {
            Route::Home
        };
        self.recent_libraries.retain(|recent| recent != &id);
        self.recent_libraries.insert(0, id.clone());
        self.recent_libraries.truncate(3);
        self.capture_library_scroll();
        self.stop_theme_media();
        self.detail_stack.clear();
        self.library_genres.cancel();
        self.library_search = rune::TextEdit::new("");
        self.library_search_due = None;
        self.library = Some(LibraryState::new(id.clone(), name, collection_type));
        self.route = Route::Library { id: id.clone() };
        self.remember_place();
        if let Some(y) = self.library_scrolls.get(&id).copied()
            && let Some(library) = &mut self.library
        {
            library.set_scroll_y(y);
            self.pending_scroll = Some(y);
        }
        self.load_library_page(true);
    }

    /// Back to the home screen, remembering where the library was scrolled to.
    pub fn open_shelf(&mut self, shelf: HomeShelf) {
        self.shelf = Some(shelf);
    }

    pub fn close_shelf(&mut self) {
        self.shelf = None;
    }

    pub fn go_home(&mut self) {
        if self.in_app.is_some() && !self.in_app_minimized {
            self.stop_in_app();
        }
        self.capture_library_scroll();
        self.stop_theme_media();
        self.route = Route::Home;
        self.remember_place();
        self.shelf = None;
        self.library = None;
        self.library_selecting = false;
        self.library_selected.clear();
        self.library_page.cancel();
        self.library_counts.cancel();
        self.library_facets.cancel();
        self.library_genres.cancel();
        self.detail_page.cancel();
        self.detail_episodes.cancel();
        self.detail = None;
        self.person = None;
        self.person_detail = None;
        self.person_latest.cancel();
        self.detail_return = Route::Home;
        self.detail_stack.clear();
        self.detail_notice = None;
        self.detail_overview_open = false;
        self.search.query.focused = false;
        self.search_latest.cancel();
        self.pending_scroll = None;
        self.request_images();
    }

    fn capture_library_scroll(&mut self) {
        if let Some(library) = &self.library {
            self.library_scrolls
                .insert(library.id.clone(), library.scroll_y());
        }
    }

    /// The offset `main::poll` should apply once the library screen has laid out. While the
    /// first page is still loading the viewport does not exist, so the request waits rather than
    /// scrolling an empty screen and being forgotten.
    /// F11 and the OSD's fullscreen chip. The window itself is asked in `poll`, which holds
    /// the `Tx`.
    pub fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        self.pending_fullscreen = Some(self.fullscreen);
    }

    pub fn take_pending_scroll(&mut self) -> Option<f32> {
        if self
            .library
            .as_ref()
            .is_some_and(|library| library.items.is_empty())
        {
            return None;
        }
        self.pending_scroll.take()
    }

    pub fn toggle_library_selecting(&mut self) {
        self.library_selecting = !self.library_selecting;
        if !self.library_selecting {
            self.library_selected.clear();
        }
    }

    pub fn toggle_library_selected(&mut self, id: &str) {
        if !self.library_selected.remove(id) {
            self.library_selected.insert(id.to_string());
        }
    }

    pub fn clear_library_selection(&mut self) {
        self.library_selected.clear();
    }

    /// Bulk watched. One server write per item, off-thread; the visible cards change at once.
    pub fn mark_selected_watched(&mut self) {
        let ids: Vec<String> = self.library_selected.iter().cloned().collect();
        if ids.is_empty() {
            return;
        }
        if let Some(client) = self.client() {
            for id in &ids {
                self.worker.set_played(client.clone(), id.clone(), true);
            }
        }
        for id in &ids {
            self.update_item(id, |item| {
                item.user_data
                    .get_or_insert_with(jellyfin_api::UserData::default)
                    .played = true;
            });
        }
        self.library_selected.clear();
        self.show_toast(format!("Marked {} item(s) watched.", ids.len()));
    }

    pub fn set_sort(&mut self, sort: SortMode) {
        let changed = match &mut self.library {
            Some(library) if library.sort != sort => {
                library.sort = sort;
                library.ascending = !sort.descending();
                library.letter = None;
                library.set_scroll_y(0.0);
                true
            }
            _ => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    /// Flip the sort direction in place. Re-reading from the first page is required: the
    /// server's order is the only order, so a client-side reverse would be wrong past page one.
    pub fn toggle_sort_direction(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.ascending = !library.ascending;
                library.letter = None;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    pub fn set_view(&mut self, view: ViewMode) {
        if let Some(library) = &mut self.library {
            library.view = view;
        }
    }

    pub fn toggle_unwatched(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.unwatched = !library.unwatched;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    /// The filter/sort sheet: everything the toolbar does not fit, in one place.
    pub fn adjust_library_year(&mut self, delta: i32) {
        let changed = match &mut self.library {
            Some(library) => {
                library.year = match (library.year, delta) {
                    (None, d) if d < 0 => Some(2026),
                    (None, _) => None,
                    (Some(year), d) => {
                        let next = year + d;
                        (1990..=2026).contains(&next).then_some(next)
                    }
                };
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    pub fn cycle_library_rating(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.min_rating = match library.min_rating {
                    None => Some(7),
                    Some(7) => Some(8),
                    Some(8) => Some(9),
                    _ => None,
                };
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    pub fn cycle_library_audio_language(&mut self) {
        self.cycle_language(true);
    }

    pub fn cycle_library_subtitle_language(&mut self) {
        self.cycle_language(false);
    }

    fn cycle_language(&mut self, audio: bool) {
        const LANGUAGES: [&str; 5] = ["eng", "spa", "fre", "ger", "jpn"];
        let changed = match &mut self.library {
            Some(library) => {
                let slot = if audio {
                    &mut library.audio_language
                } else {
                    &mut library.subtitle_language
                };
                *slot = match slot.as_deref() {
                    None => Some(LANGUAGES[0].to_string()),
                    Some(current) => {
                        let at = LANGUAGES.iter().position(|code| *code == current);
                        at.and_then(|at| LANGUAGES.get(at + 1))
                            .map(|code| (*code).to_string())
                    }
                };
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    /// Type-ahead is debounced: one request after the reader stops, not one per key.
    /// Create one server-owned collection from the current multi-select. The name is a
    /// placeholder the reader can rename in Jellyfin; there is no native rename here.
    pub fn create_collection_from_selection(&mut self) {
        let ids: Vec<String> = self.library_selected.iter().cloned().collect();
        if ids.is_empty() {
            return;
        }
        let Some(client) = self.client() else {
            return;
        };
        let name = format!("Runefin collection {}", self.saved_views.len() + 1);
        self.worker
            .create_collection(client, name.clone(), ids.clone());
        self.library_selected.clear();
        self.show_toast(format!("Creating {name}."));
    }

    /// Remove an item from the collection page currently open.
    pub fn remove_from_current_collection(&mut self, item_id: String) {
        let Some(collection_id) = self
            .detail
            .as_ref()
            .filter(|detail| detail.item.kind == "BoxSet")
            .map(|detail| detail.item.id.clone())
        else {
            return;
        };
        if let Some(detail) = &mut self.detail {
            detail.collection.retain(|item| item.id != item_id);
        }
        if let Some(client) = self.client() {
            self.worker
                .remove_from_collection(client, collection_id, vec![item_id]);
        }
        self.show_toast("Removed from the collection.");
    }

    /// Keep live reminders across a restart. One small write per change, off the UI thread.
    pub(crate) fn persist_reminders(&mut self) {
        self.config.live_reminders = Some(self.live_reminders.clone());
        if self.persist {
            let config = self.config.clone();
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(move || {
                let _ = config.save();
            });
            // The web's save is a localStorage write, which is quick enough to do here.
            #[cfg(target_arch = "wasm32")]
            let _ = config.save();
        }
    }

    pub fn toggle_notifications(&mut self) {
        self.notifications = !self.notifications;
        self.show_toast(if self.notifications {
            "Desktop notifications on."
        } else {
            "Desktop notifications off."
        });
    }

    /// Persist the current place for the next launch. The write is off-thread: navigation must
    /// never block on the config file.
    fn remember_place(&mut self) {
        let place = match &self.route {
            Route::Library { id } => crate::config::LastPlace {
                kind: "library".into(),
                id: Some(id.clone()),
                name: self.library.as_ref().map(|library| library.name.clone()),
                collection_type: self
                    .library
                    .as_ref()
                    .and_then(|library| library.collection_type.clone()),
            },
            Route::Detail { id } => crate::config::LastPlace {
                kind: "detail".into(),
                id: Some(id.clone()),
                name: None,
                collection_type: None,
            },
            Route::LiveTv => crate::config::LastPlace {
                kind: "livetv".into(),
                id: None,
                name: None,
                collection_type: None,
            },
            _ => crate::config::LastPlace {
                kind: "home".into(),
                id: None,
                name: None,
                collection_type: None,
            },
        };
        self.config.last_place = Some(place);
        self.config.live_favorites = Some(self.live.favorites.iter().cloned().collect());
        self.config.live_reminders = Some(self.live_reminders.clone());
        if self.persist {
            let config = self.config.clone();
            #[cfg(not(target_arch = "wasm32"))]
            std::thread::spawn(move || {
                let _ = config.save();
            });
            #[cfg(target_arch = "wasm32")]
            let _ = config.save();
        }
    }

    pub fn toggle_high_contrast(&mut self) {
        self.high_contrast = !self.high_contrast;
        crate::theme::set_high_contrast(self.high_contrast);
    }

    pub fn toggle_light_theme(&mut self) {
        self.light_theme = !self.light_theme;
        crate::theme::set_light(self.light_theme);
    }

    /// Remember the key the app asked Rune to focus. A card whose key matches records its
    /// drawn rect in `on_drawn_layout`, and the window paints the halo outside the rail's clip.
    /// Wake the app after `delay`. The runtime's waker only wakes now, so a timed state
    /// machine (Quick Connect's poll) needs its own timer: a thread on the desktop, a page
    /// timeout on the web. Without this the app went to rest after the first poll answer and
    /// never asked the server again.
    pub(crate) fn wake_after(&self, delay: std::time::Duration) {
        let Some(waker) = self.waker.clone() else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;
            let callback = wasm_bindgen::closure::Closure::once_into_js(move || waker());
            if let Some(window) = web_sys::window() {
                let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                    callback.unchecked_ref(),
                    delay.as_millis().min(i32::MAX as u128) as i32,
                );
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                waker();
            });
        }
    }

    pub fn note_focus(&mut self, key: String) {
        // The connect card draws its border from these flags. A web text field focuses a hidden
        // textarea, so Rune's focus key can be absent while the address is still the active
        // field; the flags are the fallback the D-pad router reads.
        if !self.is_signed_in() {
            self.server.focused = key == "server";
            self.user.focused = key == "username";
            self.password.focused = key == "password";
        }
        self.focused_key = Some(key);
        self.focused_card_rect = None;
    }

    /// The connect field that holds focus, when Rune reports no element key (a web text input's
    /// hidden textarea is focused instead). Used only to let the TV router step from the field
    /// the reader is actually in.
    pub fn connect_field_focus(&self) -> Option<&'static str> {
        if !self.is_signed_in() {
            if self.password.focused {
                return Some("password");
            }
            if self.user.focused {
                return Some("username");
            }
            if self.server.focused {
                return Some("server");
            }
        }
        None
    }

    /// The key to focus after a big-screen launch or a route change, once that screen has data.
    /// Returns `None` while a screen is still loading; the request stays armed.
    pub fn take_focus_key(&mut self) -> Option<String> {
        if !self.big_screen {
            return None;
        }
        if self.focus_route.as_ref() != Some(&self.route) {
            self.focus_route = Some(self.route.clone());
            self.nav_col = None;
            if let Some(saved) = self.detail_return_focus.take()
                && !matches!(self.route, Route::Detail { .. })
                && crate::tv_focus::contains(self, &saved)
            {
                self.nav_col = crate::tv_focus::column_of(self, &saved);
                self.focus_first = false;
                return Some(saved);
            }
            self.focus_first = true;
        }
        let ready = matches!(self.step, Step::Ready { .. });
        if ready != self.focus_layers.ready {
            self.focus_layers.ready = ready;
            self.focus_first = true;
        }
        let quick = self.quick.is_some();
        if quick != self.focus_layers.quick {
            self.focus_layers.quick = quick;
            if quick {
                self.focus_first = false;
                return Some("quick-connect-cancel".into());
            }
            self.focus_first = true;
        }
        if let Some(key) = self.layer_focus_key() {
            // The layer owns the screen now; a still-armed route or OSD focus must not steal it
            // back on the next poll.
            self.focus_first = false;
            self.osd_focus_pending = false;
            return Some(key);
        }
        if self.in_app_next_focus > 0 {
            self.in_app_next_focus = self.in_app_next_focus.saturating_sub(1);
            if self.next_up_eligible() && !self.player_panel_open() && !self.player_gear_visible() {
                self.focus_first = false;
                return Some("in-app-next-play".into());
            }
        }
        if self.osd_focus_pending {
            self.osd_focus_pending = false;
            if self.in_app.is_some() && self.osd_visible {
                // The OSD is the screen now; any pending route focus belongs behind it.
                self.focus_first = false;
                let live = self.in_app.as_ref().is_some_and(|session| session.live);
                return Some(if live { "in-app-pause" } else { "in-app-seek" }.into());
            }
        }
        if !self.focus_first {
            return None;
        }
        if !ready {
            // The connect screen is a form, not a route: start on its first field, or on the
            // only control of the Quick Connect card.
            self.focus_first = false;
            return Some(if self.quick.is_some() {
                "quick-connect-cancel".into()
            } else {
                "server".into()
            });
        }
        let key = match &self.route {
            Route::Home => self
                .home_data
                .resume
                .iter()
                .find(|item| !self.is_home_hidden(&item.id))
                .map(|item| {
                    format!(
                        "rail-continue-watching-{}",
                        item.series_id.as_deref().unwrap_or(&item.id)
                    )
                })
                .or_else(|| {
                    (self.home_hero && self.hero_item().is_some())
                        .then(|| "home-hero-play".to_string())
                })
                .or_else(|| {
                    self.home_data
                        .next_up
                        .iter()
                        .find(|item| !self.is_home_hidden(&item.id))
                        .map(|item| {
                            format!(
                                "rail-next-up-{}",
                                item.series_id.as_deref().unwrap_or(&item.id)
                            )
                        })
                })
                .or_else(|| {
                    self.home_data
                        .latest
                        .iter()
                        .enumerate()
                        .find_map(|(i, rail)| {
                            rail.items
                                .iter()
                                .find(|item| !self.is_home_hidden(&item.id))
                                .map(|item| {
                                    format!(
                                        "rail-recent-{i}-{}",
                                        item.series_id.as_deref().unwrap_or(&item.id)
                                    )
                                })
                        })
                })
                .or_else(|| Some("nav-home".into())),
            Route::Library { .. } => self.library.as_ref().map(|library| {
                library.items.first().map_or_else(
                    || "library-back".into(),
                    |item| {
                        // The list and the grid name the same item differently.
                        if library.view == ViewMode::Grid {
                            format!("library-{}", item.id)
                        } else {
                            format!("library-item-{}", item.id)
                        }
                    },
                )
            }),
            Route::Detail { .. } => self
                .detail
                .as_ref()
                .filter(|detail| {
                    !detail.loading && (!detail.item.id.is_empty() || detail.error.is_some())
                })
                .map(|detail| {
                    if detail.error.is_some() {
                        "detail-retry".into()
                    } else if detail.item.kind == "BoxSet" {
                        if detail.collection.is_empty() {
                            "detail-back".into()
                        } else {
                            "detail-play-all".into()
                        }
                    } else {
                        "detail-play".into()
                    }
                }),
            Route::Person { .. } | Route::SeerrPerson { .. } => {
                self.person.as_ref().map(|_| "person-back".into())
            }
            Route::Search { .. } => Some("search-input".into()),
            Route::Remote => Some("remote-refresh".into()),
            Route::Downloads => Some(
                self.downloads
                    .entries
                    .first()
                    .map(|entry| {
                        if entry.state.is_watchable() {
                            format!("download-play-{}", entry.item.id)
                        } else {
                            format!("download-keep-{}", entry.item.id)
                        }
                    })
                    .unwrap_or_else(|| "nav-libraries".into()),
            ),
            Route::Settings => Some("setting-ui-mode-value".into()),
            Route::Seerr => Some("seerr-tab-discover".into()),
            Route::SeerrDetail { .. } => self
                .seerr
                .detail
                .as_ref()
                .map(|_| "seerr-detail-back".into()),
            Route::LiveTv => Some(if self.live.error.is_some() {
                "live-retry".into()
            } else {
                self.live
                    .channels
                    .first()
                    .map(|channel| {
                        if self.live.guide_open {
                            // The first focus is the first programme the guide actually draws; an
                            // empty channel is skipped rather than focused as a row.
                            self.live
                                .channels
                                .iter()
                                .find_map(|channel| {
                                    crate::screens::live_guide_program_keys(self, channel)
                                        .into_iter()
                                        .next()
                                })
                                .unwrap_or_else(|| "live-guide-toggle".to_string())
                        } else {
                            format!("live-channel-{}", channel.id)
                        }
                    })
                    .unwrap_or_else(|| "live-refresh".into())
            }),
            Route::Libraries => {
                if cfg!(feature = "tizen") {
                    self.sidebar_libraries()
                        .next()
                        .map(|library| format!("hub-library-{}", library.id))
                } else {
                    self.recent_libraries
                        .first()
                        .cloned()
                        .or_else(|| {
                            self.sidebar_libraries()
                                .next()
                                .map(|library| library.id.clone())
                        })
                        .map(|id| format!("hub-recent-{id}"))
                }
            }
        };
        if key.is_some() {
            self.focus_first = false;
        }
        key
    }

    /// The first control of a layer that just opened, so Start on a card lands inside the menu
    /// and A on a gear row lands inside the panel. Only edges return a key.
    /// Focus a key that lives in the player chrome. When the player is gone, fall back to the
    /// ordinary route focus so a stale key can never be requested.
    fn in_app_focus(&mut self, key: &str) -> Option<String> {
        if self.in_app.is_some() && self.osd_visible {
            self.focus_first = false;
            Some(key.into())
        } else {
            self.focus_first = true;
            None
        }
    }

    fn layer_focus_key(&mut self) -> Option<String> {
        let rails = self.home_rails_open;
        if rails != self.focus_layers.home_rails {
            self.focus_layers.home_rails = rails;
            if rails {
                self.overlay_return_focus = self.focused_key.clone();
                return Some("home-rails-all".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        let card = self.card_menu.is_some();
        if card != self.focus_layers.card {
            self.focus_layers.card = card;
            if card {
                return Some("card-menu-open".into());
            }
            // If another modal (Cast / Playlist / Collection picker) replaced the card menu,
            // carry the card's focus key forward so closing that modal returns to the card.
            if self.cast_picker_open || self.playlist_picker_open || self.collection_picker_open {
                if let Some(key) = self.card_menu_focus.take() {
                    self.overlay_return_focus = Some(key);
                }
            } else if let Some(key) = self.card_menu_focus.take() {
                return Some(key);
            } else {
                self.focus_first = true;
            }
        }
        let gear = self.in_app_gear_open;
        if gear != self.focus_layers.gear {
            self.focus_layers.gear = gear;
            if gear {
                return Some("in-app-subtitles".into());
            }
            // A panel replaced the sheet: its own branch below takes the focus. Only a plain
            // close returns to the gear button.
            if !self.player_panel_open()
                && let Some(key) = self.in_app_focus("in-app-gear")
            {
                return Some(key);
            }
        }
        // The sheet can also disappear without `gear` changing: a panel opened from it keeps
        // `gear_returns` set, and dismissing both makes it vanish. Hand focus back to the OSD.
        let gear_visible = self.player_gear_visible();
        if gear_visible != self.focus_layers.gear_visible {
            self.focus_layers.gear_visible = gear_visible;
            if !gear_visible
                && !self.player_panel_open()
                && let Some(key) = self.in_app_focus("in-app-gear")
            {
                return Some(key);
            }
        }
        let subtitles = self.in_app_subtitles.open;
        if subtitles != self.focus_layers.subtitles {
            self.focus_layers.subtitles = subtitles;
            if subtitles {
                return Some("subtitle-track-off".into());
            }
            let back = if self.player_gear_visible() {
                "in-app-subtitles"
            } else if cfg!(feature = "tizen") {
                "in-app-quick-subtitles"
            } else {
                "in-app-gear"
            };
            return self.in_app_focus(back);
        }
        let search = self.in_app_subtitle_search.open;
        if search != self.focus_layers.subtitle_search {
            self.focus_layers.subtitle_search = search;
            if search {
                return Some("subtitle-search-close".into());
            }
            return self.in_app_focus("subtitle-search-open");
        }
        let audio = self.in_app_audio_open;
        if audio != self.focus_layers.audio {
            self.focus_layers.audio = audio;
            if audio {
                let current = self
                    .in_app
                    .as_ref()
                    .map(|session| session.player.audio_tracks().1)
                    .unwrap_or(0);
                let active = self
                    .in_app_audio_tracks
                    .iter()
                    .find(|track| track.ordinal == current)
                    .or_else(|| self.in_app_audio_tracks.first())
                    .map(|track| format!("audio-track-{}", track.ordinal));
                return active.or_else(|| {
                    Some(if cfg!(feature = "tizen") {
                        "audio-close".into()
                    } else {
                        "audio-downmix".into()
                    })
                });
            }
            let back = if self.player_gear_visible() {
                "in-app-audio"
            } else if cfg!(feature = "tizen") {
                "in-app-quick-audio"
            } else {
                "in-app-gear"
            };
            return self.in_app_focus(back);
        }
        let chapters = self.in_app_chapters_open;
        if chapters != self.focus_layers.chapters {
            self.focus_layers.chapters = chapters;
            if chapters {
                let count = self
                    .in_app
                    .as_ref()
                    .map_or(0, |session| session.item.chapters.len());
                if count > 0 {
                    let pos = self
                        .in_app
                        .as_ref()
                        .map_or(0, |session| session.position_ms);
                    let current = self
                        .in_app
                        .as_ref()
                        .and_then(|session| {
                            session
                                .item
                                .chapters
                                .iter()
                                .rposition(|chapter| chapter.start_ms() <= pos)
                        })
                        .unwrap_or(0);
                    return Some(format!("in-app-chapter-{current}"));
                }
                return Some("in-app-gear".into());
            }
            let has_chapters = self
                .in_app
                .as_ref()
                .is_some_and(|session| !session.item.chapters.is_empty());
            let back = if self.player_gear_visible() {
                "in-app-chapters"
            } else if cfg!(feature = "tizen") && has_chapters {
                "in-app-quick-chapters"
            } else {
                "in-app-gear"
            };
            return self.in_app_focus(back);
        }
        let shortcuts = self.shortcuts_open;
        if shortcuts != self.focus_layers.shortcuts {
            self.focus_layers.shortcuts = shortcuts;
            if shortcuts {
                self.overlay_return_focus = self.focused_key.clone();
                return Some("shortcut-close".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        // Every overlay a controller can open takes focus once, so arrows do not start from a
        // node that the overlay covered.
        let shelf = self.shelf.is_some();
        if shelf != self.focus_layers.shelf {
            self.focus_layers.shelf = shelf;
            if shelf {
                self.overlay_return_focus = self.focused_key.clone();
                return Some("shelf-back".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
        }
        let filters = self
            .library
            .as_ref()
            .is_some_and(|library| library.filters_open);
        if filters != self.focus_layers.filters {
            self.focus_layers.filters = filters;
            if filters {
                self.overlay_return_focus = self.focused_key.clone();
                return Some("filters-unwatched".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        let genres = self
            .library
            .as_ref()
            .is_some_and(|library| library.genres_open);
        if genres != self.focus_layers.genres {
            self.focus_layers.genres = genres;
            if genres {
                self.overlay_return_focus = self.focused_key.clone();
                return Some("genre-all".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        let playlist_picker = self.playlist_picker_open;
        if playlist_picker != self.focus_layers.playlist_picker {
            self.focus_layers.playlist_picker = playlist_picker;
            if playlist_picker {
                if self.overlay_return_focus.is_none() {
                    self.overlay_return_focus = self.focused_key.clone();
                }
                return Some("playlist-picker-close".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        let collection_picker = self.collection_picker_open;
        if collection_picker != self.focus_layers.collection_picker {
            self.focus_layers.collection_picker = collection_picker;
            if collection_picker {
                if self.overlay_return_focus.is_none() {
                    self.overlay_return_focus = self.focused_key.clone();
                }
                return Some("collection-picker-close".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        let playlist_create = self.playlist_create_open;
        if playlist_create != self.focus_layers.playlist_create {
            self.focus_layers.playlist_create = playlist_create;
            if playlist_create {
                if self.overlay_return_focus.is_none() {
                    self.overlay_return_focus = self.focused_key.clone();
                }
                return Some("playlist-name-input".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        let cast_picker = self.cast_picker_open;
        if cast_picker != self.focus_layers.cast_picker {
            self.focus_layers.cast_picker = cast_picker;
            if cast_picker {
                if self.overlay_return_focus.is_none() {
                    self.overlay_return_focus = self.focused_key.clone();
                }
                return Some("cast-picker-close".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        let preplay = self.preplay_open;
        if preplay != self.focus_layers.preplay {
            self.focus_layers.preplay = preplay;
            if preplay {
                self.overlay_return_focus = self.focused_key.clone();
                return Some("preplay-play".into());
            }
            if let Some(saved) = self.overlay_return_focus.take()
                && crate::tv_focus::contains(self, &saved)
            {
                return Some(saved);
            }
            self.focus_first = true;
        }
        let still_watching = self.still_watching_open;
        if still_watching != self.focus_layers.still_watching {
            self.focus_layers.still_watching = still_watching;
            if still_watching {
                return Some("still-watching-continue".into());
            }
            return self.in_app_focus("in-app-seek");
        }
        let resume_conflict = self.resume_conflict.is_some();
        if resume_conflict != self.focus_layers.resume_conflict {
            self.focus_layers.resume_conflict = resume_conflict;
            if resume_conflict {
                return Some("resume-conflict-local".into());
            }
            return self.in_app_focus("in-app-seek");
        }
        let quality = self.in_app_quality_open;
        if quality != self.focus_layers.quality {
            self.focus_layers.quality = quality;
            if quality {
                return Some("quality-auto".into());
            }
            let back = if self.player_gear_visible() {
                "in-app-quality"
            } else {
                "in-app-gear"
            };
            return self.in_app_focus(back);
        }
        let sleep = self.in_app_sleep_open;
        if sleep != self.focus_layers.sleep {
            self.focus_layers.sleep = sleep;
            if sleep {
                return Some("sleep-off".into());
            }
            let back = if self.player_gear_visible() {
                "in-app-sleep"
            } else {
                "in-app-gear"
            };
            return self.in_app_focus(back);
        }
        let goto = self.in_app_goto_open;
        if goto != self.focus_layers.goto {
            self.focus_layers.goto = goto;
            if goto {
                return Some("in-app-goto-input".into());
            }
            let back = if self.player_gear_visible() {
                "in-app-goto"
            } else {
                "in-app-gear"
            };
            return self.in_app_focus(back);
        }
        let queue = self.in_app_queue_open;
        if queue != self.focus_layers.queue {
            self.focus_layers.queue = queue;
            if queue {
                return Some(format!("in-app-queue-{}", self.queue_at.min(11)));
            }
            let back = if self.queue.len() > 1 {
                "in-app-queue"
            } else {
                "in-app-gear"
            };
            return self.in_app_focus(back);
        }
        None
    }

    /// Save the other interface mode. The running layout keeps its scale; the Settings card
    /// says a restart applies it.
    pub fn toggle_ui_mode(&mut self) {
        self.config.ui_mode = Some(if self.shown_big_screen() {
            "desktop".into()
        } else {
            "big-screen".into()
        });
        self.ui_mode_restart = true;
        if self.persist {
            let _ = self.config.save();
        }
    }

    /// The mode the Interface card shows: the pending saved choice after a change, else the mode
    /// this window launched in (a launch flag may override the file).
    pub fn shown_big_screen(&self) -> bool {
        if self.ui_mode_restart {
            self.config.big_screen()
        } else {
            self.big_screen
        }
    }

    /// 100% → 115% → 130% → 85% → 100%. Scaling every type token keeps cards readable
    /// without changing the poster geometry.
    pub fn cycle_text_scale(&mut self) {
        let next = match (self.text_scale * 100.0).round() as i32 {
            100 => 1.15,
            115 => 1.30,
            130 => 0.85,
            _ => 1.0,
        };
        self.text_scale = next;
        crate::theme::set_text_scale(next);
        self.show_toast(format!("Text size: {}%", (next * 100.0).round() as i32));
    }

    pub fn toggle_home_hero(&mut self) {
        self.home_hero = !self.home_hero;
    }

    pub fn toggle_hover_preview(&mut self) {
        self.hover_preview_enabled = !self.hover_preview_enabled;
        if !self.hover_preview_enabled {
            self.stop_hover_preview();
        }
    }

    /// The pointer entered a poster. Nothing is fetched or drawn for the first second: a
    /// preview that starts while the pointer crosses a rail would be a strobe.
    pub fn start_hover_preview(&mut self, item_id: String) {
        if !self.hover_preview_enabled {
            return;
        }
        if self
            .hover_preview
            .as_ref()
            .is_some_and(|preview| preview.item_id == item_id)
        {
            return;
        }
        self.stop_hover_preview();
        self.hover_preview = Some(HoverPreview {
            item_id,
            since: rune::time::Instant::now(),
            item: None,
            requested: false,
            tile: None,
            frame_ms: 0,
            tile_at: None,
        });
    }

    pub fn stop_hover_preview(&mut self) {
        let Some(preview) = self.hover_preview.take() else {
            return;
        };
        self.hover_preview_load.cancel();
        if let Some(key) = preview.tile {
            self.forget_image(&key);
        }
    }

    fn forget_image(&mut self, key: &str) {
        self.images.remove(key);
        self.placeholders.remove(key);
        self.image_fades.remove(key);
        self.image_order.retain(|old| old != key);
        self.requested_images.remove(key);
        self.current_images.remove(key);
    }

    /// Evict offscreen art until both the handle cap and the byte budget hold. Images the
    /// current screen draws are pinned: if the pins alone exceed the budget we stay over it
    /// rather than wipe the visible cards into letter placeholders. Pending images have no
    /// size yet; the frame that wakes after their decode trims again.
    fn trim_image_cache(&mut self) {
        if self.images.is_empty() {
            return;
        }
        let mut total: usize = self.images.values().map(decoded_image_bytes).sum();
        if self.images.len() <= IMAGE_CACHE_LIMIT && total <= IMAGE_CACHE_BYTES {
            return;
        }
        let order: Vec<String> = self.image_order.iter().cloned().collect();
        for old in order {
            if self.images.len() <= IMAGE_CACHE_LIMIT && total <= IMAGE_CACHE_BYTES {
                break;
            }
            if self.current_images.contains(&old) {
                continue;
            }
            if let Some(image) = self.images.remove(&old) {
                total = total.saturating_sub(decoded_image_bytes(&image));
                // A later visible-row pass may ask for it again.
                self.requested_images.remove(&old);
                self.placeholders.remove(&old);
                self.image_fades.remove(&old);
            }
        }
        self.image_order.retain(|key| self.images.contains_key(key));
    }

    /// Fetch the manifest once, then one tile at a time. Returns true when the drawn frame
    /// changed. Called from `main::poll`, which owns the wake lane.
    pub fn poll_hover_preview(&mut self) -> bool {
        let Some(preview) = &self.hover_preview else {
            return false;
        };
        let elapsed = preview.since.elapsed();
        let requested = preview.requested;
        let item = preview.item.clone();
        let tile_at = preview.tile_at;
        let item_id = preview.item_id.clone();
        if !self.hover_preview_enabled {
            self.stop_hover_preview();
            return true;
        }
        if elapsed < std::time::Duration::from_millis(1_100) {
            return false;
        }
        let Some(item) = item else {
            if !requested && let Some(client) = self.client() {
                if let Some(preview) = &mut self.hover_preview {
                    preview.requested = true;
                }
                self.hover_preview_load.request(item_id.clone(), move |id| {
                    (id.clone(), client.trickplay_item(&id).ok())
                });
            }
            return false;
        };
        if tile_at.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(750)) {
            return false;
        }
        let runtime = item.runtime_ms().unwrap_or(0);
        if runtime <= 0 {
            return false;
        }
        // Loop through the middle 76 % of the item at 1.2× real time: enough motion to read,
        // never a spoiler for the last act.
        let started = (elapsed.as_secs_f32() - 1.1).max(0.0);
        let phase = (started * 0.02).rem_euclid(1.0);
        let ms = (runtime as f32 * 0.12 + runtime as f32 * 0.76 * phase) as i64;
        let Some(key) = self.ensure_hover_tile(&item, ms) else {
            return false;
        };
        // Keep the previous frame until the next one is decoded; a blank poster every 750 ms
        // would be worse than no preview.
        if !self.images.contains_key(&key) {
            return false;
        }
        let old = self.hover_preview.as_ref().and_then(|p| p.tile.clone());
        if let Some(preview) = &mut self.hover_preview {
            preview.tile = Some(key.clone());
            preview.frame_ms = ms;
            preview.tile_at = Some(rune::time::Instant::now());
        }
        if let Some(old) = old
            && old != key
        {
            self.forget_image(&old);
        }
        true
    }

    fn ensure_hover_tile(&mut self, item: &Item, ms: i64) -> Option<String> {
        let min_width = self.hover_trickplay_min_width();
        let (width, info) = item.trickplay_manifest_for(min_width)?;
        let key = self.trickplay_key_for(item, ms, min_width)?;
        if !self.images.contains_key(&key) && !self.requested_images.contains(&key) {
            let client = self.client()?;
            let tile = info.tile_of(info.thumbnail_at(ms));
            if let Some(url) = client.trickplay_url(&item.id, width, tile) {
                self.send_images(vec![(
                    key.clone(),
                    url,
                    None,
                    crate::net::ImagePriority::Low,
                )]);
            }
        }
        Some(key)
    }

    pub fn export_history(&mut self) {
        if self.history.is_empty() {
            self.show_toast("There is no history to export.");
            return;
        }
        crate::history::export_csv(&self.history);
        #[cfg(target_arch = "wasm32")]
        self.show_toast("Downloaded letterboxd.csv.");
        #[cfg(not(target_arch = "wasm32"))]
        self.show_toast("Exported letterboxd.csv to the cache.");
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.history_ms = 0;
        crate::history::clear();
        self.show_toast("Local watch history cleared.");
    }

    pub fn save_library_view(&mut self) {
        let Some(library) = &self.library else {
            return;
        };
        let name = format!("View {}", self.saved_views.len() + 1);
        self.saved_views.push(crate::config::SavedView {
            name: name.clone(),
            sort: library.sort,
            ascending: library.ascending,
            unwatched: library.unwatched,
            favorites: library.favorites,
            genre: library.genre.clone(),
            year: library.year,
            min_rating: library.min_rating,
            audio_language: library.audio_language.clone(),
            subtitle_language: library.subtitle_language.clone(),
            has_subtitles: library.has_subtitles,
            only_4k: library.only_4k,
            missing_only: library.missing_only,
            unaired_only: library.unaired_only,
            letter: library.letter.clone(),
            search: library.search.clone(),
        });
        self.show_toast(format!("Saved {name}."));
    }

    pub fn apply_library_view(&mut self, index: usize) {
        let Some(view) = self.saved_views.get(index).cloned() else {
            return;
        };
        if let Some(library) = &mut self.library {
            library.sort = view.sort;
            library.ascending = view.ascending;
            library.unwatched = view.unwatched;
            library.favorites = view.favorites;
            library.genre = view.genre;
            library.year = view.year;
            library.min_rating = view.min_rating;
            library.audio_language = view.audio_language;
            library.subtitle_language = view.subtitle_language;
            library.has_subtitles = view.has_subtitles;
            library.only_4k = view.only_4k;
            library.missing_only = view.missing_only;
            library.unaired_only = view.unaired_only;
            library.letter = view.letter;
            library.search = view.search;
            library.set_scroll_y(0.0);
        }
        self.library_search = rune::TextEdit::new(
            self.library
                .as_ref()
                .and_then(|library| library.search.clone())
                .unwrap_or_default(),
        );
        self.load_library_page(true);
        self.pending_scroll = Some(0.0);
    }

    pub fn delete_library_view(&mut self, index: usize) {
        if index < self.saved_views.len() {
            self.saved_views.remove(index);
        }
    }

    pub fn library_search_changed(&mut self) {
        let term = self.library_search.text.trim().to_string();
        if let Some(library) = &mut self.library {
            library.search = (!term.is_empty()).then_some(term);
            library.set_scroll_y(0.0);
        }
        self.library_search_due = Some(Instant::now() + Duration::from_millis(200));
    }

    pub fn clear_library_search(&mut self) {
        self.library_search = rune::TextEdit::new("");
        self.library_search_due = None;
        if let Some(library) = &mut self.library {
            library.search = None;
        }
        self.load_library_page(true);
        self.pending_scroll = Some(0.0);
    }

    pub fn toggle_library_missing(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.missing_only = !library.missing_only;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    /// Show or hide the two maintenance filters under the toolbar.
    pub fn toggle_library_attention(&mut self) {
        if let Some(library) = &mut self.library {
            library.attention_open = !library.attention_open;
        }
    }

    /// Scroll the library viewport to `y` on the next frame, updating the recorded offset too.
    pub(crate) fn scroll_library_to(&mut self, y: f32) {
        if let Some(library) = &mut self.library {
            library.set_scroll_y(y);
        }
        self.pending_scroll = Some(y);
    }

    /// The back-to-top pill: the same scroll path as opening the library at the top.
    pub fn scroll_library_top(&mut self) {
        self.scroll_library_to(0.0);
    }

    pub fn toggle_library_unaired(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.unaired_only = !library.unaired_only;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    pub fn toggle_library_4k(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.only_4k = !library.only_4k;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    pub fn toggle_library_subtitles(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.has_subtitles = !library.has_subtitles;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    pub fn toggle_library_filters(&mut self) {
        let mut fetch = None;
        let mut facets = false;
        if let Some(library) = &mut self.library {
            library.filters_open = !library.filters_open;
            if library.filters_open && library.genres.is_empty() && !library.genres_loading {
                library.genres_loading = true;
                fetch = Some(library.id.clone());
            }
            facets = library.filters_open && library.studios.is_empty() && library.tags.is_empty();
        }
        if facets {
            self.load_library_facets();
        }
        if let Some(parent) = fetch
            && parent != "__watchlist__"
            && let Some(client) = self.client()
        {
            self.library_genres.request(parent.clone(), move |parent| {
                client
                    .genres(Some(&parent))
                    .map_err(|error| error.user_message())
            });
        }
    }

    /// Show or hide the genre chips, fetching the library's genre list the first time.
    pub fn toggle_library_genres(&mut self) {
        let mut fetch = None;
        if let Some(library) = &mut self.library {
            library.genres_open = !library.genres_open;
            if library.genres_open && library.genres.is_empty() && !library.genres_loading {
                library.genres_loading = true;
                fetch = Some(library.id.clone());
            }
        }
        if let Some(parent) = fetch
            && let Some(client) = self.client()
        {
            self.library_genres.request(parent.clone(), move |parent| {
                client
                    .genres(Some(&parent))
                    .map_err(|error| error.user_message())
            });
        }
    }

    pub(super) fn apply_library_genres(&mut self, load: Result<Vec<Item>, String>) {
        if let Some(library) = &mut self.library {
            library.genres_loading = false;
            match load {
                Ok(genres) => {
                    library.genres = genres;
                    library.error = None;
                }
                Err(message) => library.error = Some(message),
            }
        }
    }

    pub fn select_library_genre(&mut self, genre: Option<(String, String)>) {
        let changed = match &mut self.library {
            Some(library) => {
                library.genre = genre;
                library.genres_open = false;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    pub fn toggle_favorites(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.favorites = !library.favorites;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    /// Clear every filter the library screen exposes, and reload from the top.
    pub fn clear_library_filters(&mut self) {
        if let Some(library) = &mut self.library {
            library.unwatched = false;
            library.favorites = false;
            library.genre = None;
            library.studio = None;
            library.tag = None;
            library.series_status = None;
            library.letter = None;
            library.year = None;
            library.min_rating = None;
            library.audio_language = None;
            library.subtitle_language = None;
            library.has_subtitles = false;
            library.only_4k = false;
            library.missing_only = false;
            library.unaired_only = false;
            library.search = None;
            library.set_scroll_y(0.0);
        }
        self.library_search = rune::TextEdit::new("");
        self.load_library_page(true);
        self.pending_scroll = Some(0.0);
    }

    /// Remove one chip: only that field resets, then the first page reloads once.
    pub fn clear_library_filter(&mut self, filter: LibraryFilter) {
        let mut reload = true;
        match &mut self.library {
            Some(library) => {
                match filter {
                    LibraryFilter::Unwatched => library.unwatched = false,
                    LibraryFilter::Favorites => library.favorites = false,
                    LibraryFilter::Genre => library.genre = None,
                    LibraryFilter::Studio => library.studio = None,
                    LibraryFilter::Tag => library.tag = None,
                    LibraryFilter::Status => library.series_status = None,
                    LibraryFilter::Year => library.year = None,
                    LibraryFilter::Rating => library.min_rating = None,
                    LibraryFilter::Audio => library.audio_language = None,
                    LibraryFilter::Subtitles => library.subtitle_language = None,
                    LibraryFilter::HasSubtitles => library.has_subtitles = false,
                    LibraryFilter::FourK => library.only_4k = false,
                    LibraryFilter::Missing => library.missing_only = false,
                    LibraryFilter::Unaired => library.unaired_only = false,
                    LibraryFilter::Letter => library.letter = None,
                    LibraryFilter::Search => {
                        library.search = None;
                        self.library_search = rune::TextEdit::new("");
                        self.library_search_due = None;
                    }
                }
                library.set_scroll_y(0.0);
            }
            None => reload = false,
        }
        if reload {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    fn load_library_facets(&mut self) {
        let Some(client) = self.client() else {
            return;
        };
        let (parent, types) = match &mut self.library {
            Some(library) => {
                if library.facets_loading {
                    return;
                }
                library.facets_loading = true;
                (library.id.clone(), library.query().include_types.join(","))
            }
            None => return,
        };
        self.library_facets.request((), move |_| {
            let studios = client.studios(200).unwrap_or_default();
            let parent = (parent != "__watchlist__").then_some(parent.as_str());
            let tags = client
                .item_filters(parent, &types)
                .map(|filters| filters.tags)
                .unwrap_or_default();
            LibraryFacets { studios, tags }
        });
    }

    pub fn toggle_library_studios(&mut self) {
        let mut fetch = false;
        if let Some(library) = &mut self.library {
            library.studios_open = !library.studios_open;
            if library.studios_open {
                library.tags_open = false;
                fetch = library.studios.is_empty();
            }
        }
        if fetch {
            self.load_library_facets();
        }
    }

    pub fn toggle_library_tags(&mut self) {
        let mut fetch = false;
        if let Some(library) = &mut self.library {
            library.tags_open = !library.tags_open;
            if library.tags_open {
                library.studios_open = false;
                fetch = library.tags.is_empty();
            }
        }
        if fetch {
            self.load_library_facets();
        }
    }

    pub fn select_library_studio(&mut self, studio: Option<(String, String)>) {
        let changed = match &mut self.library {
            Some(library) => {
                library.studio = studio;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    pub fn select_library_tag(&mut self, tag: Option<String>) {
        let changed = match &mut self.library {
            Some(library) => {
                library.tag = tag;
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    /// Any → Continuing → Ended → any. Only meaningful for a series library.
    pub fn cycle_library_status(&mut self) {
        let changed = match &mut self.library {
            Some(library) => {
                library.series_status = match library.series_status.as_deref() {
                    None => Some("Continuing".into()),
                    Some("Continuing") => Some("Ended".into()),
                    Some(_) => None,
                };
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    /// The letter rail: pressing the selected letter clears it.
    pub fn toggle_letter(&mut self, letter: char) {
        let value = letter.to_string();
        let changed = match &mut self.library {
            Some(library) => {
                library.letter = if library.letter.as_deref() == Some(value.as_str()) {
                    None
                } else {
                    Some(value)
                };
                library.set_scroll_y(0.0);
                true
            }
            None => false,
        };
        if changed {
            self.load_library_page(true);
            self.pending_scroll = Some(0.0);
        }
    }

    /// Fetch the first page (`reset`) or the next one. A page in flight stops another request;
    /// the first page immediately queues one page ahead.
    /// Open a playlist in the library screen. A playlist is an ordered list with no sort, no
    /// filters and no paging: the server returns it whole on one endpoint.
    /// The watchlist is the server's favourite flag shown as one cross-library page. It is not
    /// a second store, so adding from a card and opening here always agree.
    pub fn open_watchlist(&mut self) {
        self.library_return = if matches!(self.route, Route::Libraries) {
            Route::Libraries
        } else {
            Route::Home
        };
        self.capture_library_scroll();
        self.stop_theme_media();
        self.detail_stack.clear();
        self.library_genres.cancel();
        self.library = Some(LibraryState::new(
            "__watchlist__".into(),
            "Watchlist".into(),
            Some("watchlist".into()),
        ));
        self.route = Route::Library {
            id: "__watchlist__".into(),
        };
        self.pending_scroll = Some(0.0);
        self.remember_place();
        self.load_library_page(true);
    }

    pub fn open_playlist(&mut self, id: String, name: String) {
        self.library_return = if matches!(self.route, Route::Libraries) {
            Route::Libraries
        } else {
            Route::Home
        };
        self.route = Route::Library { id: id.clone() };
        self.playlist_editing = false;
        self.library = Some(LibraryState::new(id, name, Some("playlists".into())));
        self.pending_scroll = Some(0.0);
        self.load_library_page(true);
        self.request_images();
    }

    /// Show or hide the remove controls on a playlist page. They never appear on a library.
    pub fn toggle_playlist_editing(&mut self) {
        let is_playlist = self
            .library
            .as_ref()
            .is_some_and(|library| library.collection_type.as_deref() == Some("playlists"));
        if is_playlist {
            self.playlist_editing = !self.playlist_editing;
        }
    }

    /// Move one entry by one place. The list reorders immediately and the server is asked in
    /// the background; a refusal reloads the page so the visible order is never a lie for long.
    pub fn move_playlist_entry(&mut self, entry_id: String, delta: isize) {
        if !self.playlist_editing {
            return;
        }
        let (playlist_id, from, to) = {
            let Some(library) = &mut self.library else {
                return;
            };
            if library.collection_type.as_deref() != Some("playlists") {
                return;
            }
            let Some(at) = library
                .items
                .iter()
                .position(|item| item.playlist_item_id.as_deref() == Some(entry_id.as_str()))
            else {
                return;
            };
            let last = library.items.len().saturating_sub(1) as isize;
            let target = (at as isize + delta).clamp(0, last) as usize;
            if target == at {
                return;
            }
            // Rotate rather than swap: a drag can move several places, and the entries between
            // the old and new position should shift by one, not jump into each other's slots.
            let moved = library.items.remove(at);
            library.items.insert(target, moved);
            library.notice = None;
            (library.id.clone(), at, target)
        };
        if let Some(client) = self.client() {
            self.worker
                .move_playlist_entry(client, playlist_id.clone(), entry_id.clone(), to);
        }
        self.show_undo_toast(
            "Moved the entry.",
            crate::state::UndoAction::PlaylistMove {
                playlist_id,
                entry_id,
                from,
                to,
            },
        );
    }

    pub fn remove_playlist_entry(&mut self, entry_id: String) {
        let Some(library) = &self.library else {
            return;
        };
        let client = self.client();
        if library.collection_type.as_deref() != Some("playlists") {
            return;
        }
        let playlist_id = library.id.clone();
        let Some((index, item)) = library
            .items
            .iter()
            .position(|item| item.playlist_item_id.as_deref() == Some(entry_id.as_str()))
            .and_then(|at| library.items.get(at).cloned().map(|item| (at, item)))
        else {
            return;
        };
        if let Some(library) = &mut self.library {
            library.items.remove(index);
            library.total = (library.total - 1).max(0);
        }
        let remove_playlist = playlist_id.clone();
        if let Some(client) = client {
            self.playlist_remove_load
                .request(entry_id.clone(), move |entry_id| {
                    client
                        .remove_from_playlist(&remove_playlist, &[entry_id])
                        .map_err(|error| error.user_message())
                });
        }
        self.show_undo_toast(
            "Removed from the playlist.",
            crate::state::UndoAction::PlaylistRemove {
                playlist_id,
                item,
                index,
            },
        );
    }

    pub(super) fn apply_playlist_remove(&mut self, load: Result<(), String>) {
        match load {
            // The page already removed the row; a reload here would race the Undo toast.
            Ok(()) => {}
            Err(message) => {
                if let Some(library) = &mut self.library {
                    library.error = Some(format!("Could not remove the entry: {message}"));
                }
            }
        }
    }

    pub fn load_library_page(&mut self, reset: bool) {
        if !self.fetch_home {
            return;
        }
        let Some(client) = self.client() else {
            return;
        };
        let Some(library) = &mut self.library else {
            return;
        };
        if library.loading && !reset {
            return;
        }
        if !reset && !library.has_more() {
            return;
        }
        let start = if reset {
            library.items.clear();
            library.total = 0;
            library.prefetched = false;
            library.error = None;
            0
        } else {
            library.items.len() as u32
        };
        library.loading = true;
        let mut query = library.query();
        query.start_index = start;
        if library.collection_type.as_deref() == Some("playlists") {
            let playlist_id = library.id.clone();
            self.library_page
                .request(
                    LibraryRequest { query, start: 0 },
                    move |_request| match client.playlist_items(&playlist_id) {
                        Ok(items) => LibraryPage {
                            start_index: 0,
                            total: items.len() as i32,
                            items,
                            error: None,
                        },
                        Err(error) => LibraryPage {
                            start_index: 0,
                            items: Vec::new(),
                            total: 0,
                            error: Some(error.user_message()),
                        },
                    },
                );
            return;
        }
        let count_query = reset.then(|| {
            let mut query = query.clone();
            query.limit = 1;
            query.start_index = 0;
            query
        });
        self.library_page
            .request(LibraryRequest { query, start }, move |request| match client
                .items(&request.query)
            {
                Ok(page) => LibraryPage {
                    start_index: request.start,
                    items: page.items,
                    total: page.total_record_count,
                    error: None,
                },
                Err(error) => LibraryPage {
                    start_index: request.start,
                    items: Vec::new(),
                    total: 0,
                    error: Some(error.user_message()),
                },
            });
        if let Some(base) = count_query {
            self.load_library_counts(base);
        }
    }

    /// Three exact counts for the header and the attention panel, in one background job. Each
    /// query keeps the page's filters and adds one server filter, so the numbers match what a
    /// click on that filter will show.
    fn load_library_counts(&mut self, mut base: jellyfin_api::ItemQuery) {
        let Some(client) = self.client() else {
            return;
        };
        base.extra_fields = None;
        base.sort_by = None;
        let with_filter = |apply: fn(&mut jellyfin_api::ItemQuery)| {
            let mut query = base.clone();
            query.limit = 0;
            query.start_index = 0;
            apply(&mut query);
            query
        };
        let unwatched = with_filter(|query| query.unwatched_only = true);
        let missing = with_filter(|query| query.missing_only = true);
        let unaired = with_filter(|query| query.unaired_only = true);
        self.library_counts.request((), move |_| {
            #[cfg(not(target_arch = "wasm32"))]
            {
                std::thread::scope(|scope| {
                    let u = scope.spawn(|| {
                        client
                            .items(&unwatched)
                            .map_or(0, |page| page.total_record_count.max(0))
                    });
                    let m = scope.spawn(|| {
                        client
                            .items(&missing)
                            .map_or(0, |page| page.total_record_count.max(0))
                    });
                    let n = scope.spawn(|| {
                        client
                            .items(&unaired)
                            .map_or(0, |page| page.total_record_count.max(0))
                    });
                    LibraryCounts {
                        unwatched: u.join().unwrap_or(0),
                        missing: m.join().unwrap_or(0),
                        unaired: n.join().unwrap_or(0),
                    }
                })
            }
            #[cfg(target_arch = "wasm32")]
            LibraryCounts {
                unwatched: client
                    .items(&unwatched)
                    .map_or(0, |page| page.total_record_count.max(0)),
                missing: client
                    .items(&missing)
                    .map_or(0, |page| page.total_record_count.max(0)),
                unaired: client
                    .items(&unaired)
                    .map_or(0, |page| page.total_record_count.max(0)),
            }
        });
    }

    fn apply_library_page(&mut self, page: LibraryPage) {
        let prefetch = match &mut self.library {
            Some(library) => {
                library.loading = false;
                if let Some(error) = page.error {
                    library.error = Some(error);
                    false
                } else {
                    if page.start_index == 0 {
                        library.items = page.items;
                    } else if page.start_index as usize == library.items.len() {
                        library.items.extend(page.items);
                    }
                    library.total = page.total;
                    library.error = None;
                    let prefetch =
                        page.start_index == 0 && !library.prefetched && library.has_more();
                    if prefetch {
                        library.prefetched = true;
                    }
                    prefetch
                }
            }
            None => false,
        };
        if prefetch {
            self.load_library_page(false);
        }
    }

    /// Zero while the placeholder beat holds, then one; the full image opacity springs between.
    /// On Tizen every poster draws at full opacity so reveals never allocate an offscreen FBO pass.
    pub fn image_alpha(&self, key: &str) -> f32 {
        if cfg!(feature = "tizen") || !self.image_fades.contains_key(key) {
            1.0
        } else {
            0.0
        }
    }

    /// Record a user input timestamp so Tizen can defer Mali-G51 texture uploads until scrolling
    /// pauses.
    pub fn note_input(&mut self) {
        self.last_input_at = Some(Instant::now());
    }

    /// True while Tizen is waiting one frame to mount below-the-fold Detail sections.
    pub fn detail_below_fold_pending(&self) -> bool {
        !self.detail_below_fold_ready && matches!(self.route, Route::Detail { .. })
    }

    /// How long to wait before flushing `pending_images` on Tizen: `None` if nothing is queued,
    /// `Some(ZERO)` when ready to flush now, or the remaining idle cooldown.
    pub fn pending_image_delay(&self) -> Option<Duration> {
        if self.pending_images.is_empty() {
            return None;
        }
        const IDLE_COOLDOWN: Duration = Duration::from_millis(200);
        let Some(last) = self.last_input_at else {
            return Some(Duration::ZERO);
        };
        Some(IDLE_COOLDOWN.saturating_sub(last.elapsed()))
    }

    pub fn toggle_shortcuts(&mut self) {
        self.shortcuts_open = !self.shortcuts_open;
    }

    /// Wait for the next key and bind it to `action`. The sheet stays open behind the settings
    /// page so the reader can see the row change.
    pub fn begin_rebind(&mut self, action: ShortcutAction) {
        self.rebinding = Some(action);
    }

    pub fn cancel_rebind(&mut self) {
        self.rebinding = None;
    }

    /// Bind the captured key unless another action already owns it. Returns false on a clash,
    /// which leaves the old binding in place.
    pub fn capture_shortcut(&mut self, key: &str) -> bool {
        let Some(action) = self.rebinding.take() else {
            return false;
        };
        if self.key_bindings.used_by_other(action, key) {
            self.show_toast(format!(
                "{} is already used by another shortcut.",
                crate::shortcuts::display(key)
            ));
            return false;
        }
        self.key_bindings.set(action, key);
        self.show_toast(format!(
            "{} is now {}.",
            action.label(),
            crate::shortcuts::display(key)
        ));
        true
    }

    pub fn reset_shortcuts(&mut self) {
        self.key_bindings = KeyBindings::default();
        self.show_toast("Shortcuts restored to their defaults.");
    }

    pub fn shortcut_matches(&self, action: ShortcutAction, key: &rune::KeyEvent) -> bool {
        crate::shortcuts::matches(self.key_bindings.get(action), key)
    }

    pub fn close_shortcuts(&mut self) {
        self.shortcuts_open = false;
    }

    /// The backdrop behind Home: the newest item that actually has one. It is deliberately one
    /// image, not a rotating hero, so the page stays quiet and cheap.
    /// The hero's own backdrop. It must not borrow another film's art just because that film
    /// has one: a title over the wrong picture is worse than a plain card.
    pub fn hero_backdrop_key(&self) -> Option<String> {
        let item = self.hero_item()?;
        let tag = item.image_tag(ImageKind::Backdrop)?;
        Some(crate::image::key(
            &self.config.server_url,
            &item.id,
            "Backdrop",
            Some(tag),
            self.image_width(HOME_BACKDROP_WIDTH),
        ))
    }

    pub fn home_backdrop_key(&self) -> Option<String> {
        let item = self
            .hero_item()
            .filter(|item| item.image_tag(ImageKind::Backdrop).is_some())
            .or_else(|| {
                self.home_data
                    .latest
                    .iter()
                    .flat_map(|rail| rail.items.iter())
                    .find(|item| item.image_tag(ImageKind::Backdrop).is_some())
            })?;
        let tag = item.image_tag(ImageKind::Backdrop)?;
        Some(crate::image::key(
            &self.config.server_url,
            &item.id,
            "Backdrop",
            Some(tag),
            self.image_width(HOME_BACKDROP_WIDTH),
        ))
    }

    /// The small portrait used by the cast rail.
    pub fn person_image_key(&self, person: &jellyfin_api::Person) -> Option<String> {
        let tag = person.primary_image_tag.as_deref()?;
        Some(crate::image::key(
            &self.config.server_url,
            &person.id,
            "Primary",
            Some(tag),
            self.image_width(160),
        ))
    }

    /// The 16:9 still used by an episode row.
    pub fn episode_image_key(&self, item: &Item) -> Option<String> {
        let (id, tag, kind) = crate::home::own_image_source(item)?;
        Some(crate::image::key(
            &self.config.server_url,
            id,
            kind.as_str(),
            Some(tag),
            self.image_width(320),
        ))
    }

    /// The still for one chapter of the playing item, at the size the chapter list draws.
    pub fn chapter_image_key(&self, item: &Item, at: usize) -> Option<String> {
        let tag = item.chapters.get(at)?.image_tag.as_deref()?;
        Some(crate::image::key(
            &self.config.server_url,
            &item.id,
            &format!("Chapter{at}"),
            Some(tag),
            self.image_width(160),
        ))
    }

    /// The landscape image for Continue Watching: the item's backdrop, or its poster when the
    /// server has no backdrop. The card crops it to 16:9.
    pub fn resume_image_key(&self, item: &Item) -> Option<String> {
        let backdrop = item.image_tag(ImageKind::Backdrop).map(|tag| {
            crate::image::key(
                &self.config.server_url,
                &item.id,
                "Backdrop",
                Some(tag),
                self.image_width(640),
            )
        });
        backdrop.or_else(|| self.image_key(item))
    }

    /// The cache key for an item's poster, as the view looks it up.
    pub fn image_key(&self, item: &Item) -> Option<String> {
        let (id, tag, kind) = crate::home::poster_source(item)?;
        Some(crate::image::key(
            &self.config.server_url,
            id,
            kind.as_str(),
            Some(tag),
            self.image_width(POSTER_WIDTH),
        ))
    }

    fn client(&self) -> Option<Client> {
        if !self.config.has_session() {
            return None;
        }
        Some(
            Client::new(&self.config.server_url, self.config.device_id.clone())
                .with_session(self.config.token.clone(), self.config.user_id.clone()),
        )
    }

    /// Complete any sign-in path: password or Quick Connect. Stores the session, persists it if
    /// this is a real app (not a fixture), and moves to the home screen.
    pub(super) fn apply_session(&mut self, session: Session) {
        // Wipe the previous session (and its token buffer) before storing the new one.
        self.config.sign_out();
        self.config.server_url = session.server_url;
        self.config.user_id = session.user_id;
        self.config.user_name = session.user_name.clone();
        self.config.server_name = session.server_name.clone();
        self.config.token = session.token;
        // A failed write is not worth blocking the UI for; the session still works for
        // this run, and the next launch simply asks to sign in again.
        if self.persist {
            let _ = self.config.save();
        }
        self.server = TextEdit::new(self.config.server_url.clone());
        self.user = TextEdit::new(self.config.user_name.clone());
        self.password = TextEdit::new("").secure();
        self.step = Step::Ready {
            server_name: session.server_name,
        };
        self.quick = None;
        self.route = Route::Home;
        self.remember_place();
        self.shelf = None;
        self.library = None;
        self.library_selecting = false;
        self.library_selected.clear();
        self.detail = None;
        self.detail_return = Route::Home;
        self.search.query = TextEdit::new("");
        self.search_latest.cancel();
        self.library_scrolls.clear();
        self.home_started = true;
        self.load_home();
        if self.seerr_configured() {
            self.refresh_seerr_badge();
            self.test_seerr();
        }
    }

    /// The connect button. Returns false when the form cannot be submitted yet (and sets the
    /// failure the screen shows), so the view stays a pure read.
    pub fn connect(&mut self) -> bool {
        let url = self.server.text.trim().to_string();
        if url.is_empty() {
            self.step = Step::Failed(Failure {
                stage: Stage::Server,
                message: "Enter your server's address.".into(),
            });
            return false;
        }
        let user = self.user.text.trim().to_string();
        if user.is_empty() {
            self.step = Step::Failed(Failure {
                stage: Stage::Credentials,
                message: "Enter your username.".into(),
            });
            return false;
        }
        if self.config.device_id.is_empty() {
            self.config.device_id = Config::fresh().device_id;
        }
        self.config.server_url = jellyfin_api::normalise_base_url(&url);
        self.step = Step::SigningIn;
        self.worker.connect(
            self.config.server_url.clone(),
            self.config.device_id.clone(),
            user,
            self.password.text.clone(),
        );
        true
    }

    pub fn clear_image_cache(&mut self) {
        self.image_notice = Some("Clearing poster cache…".into());
        self.worker.clear_image_cache();
    }

    pub fn open_settings(&mut self) {
        self.stop_theme_media();
        self.route = Route::Settings;
        self.search.query.focused = false;
    }

    pub fn sign_out(&mut self) {
        self.stop_in_app();
        if self.persist {
            crate::home_cache::forget(&self.config.server_url, &self.config.user_id);
        }
        self.config.sign_out();
        if self.persist {
            let _ = self.config.save();
        }
        self.home_watching.cancel();
        self.home_rails.cancel();
        self.home_next_up.cancel();
        self.home_upcoming.cancel();
        self.home_collections.cancel();
        self.playlists_load.cancel();
        self.library_page.cancel();
        self.library_genres.cancel();
        self.detail_page.cancel();
        self.detail_episodes.cancel();
        self.home_data = HomeData::default();
        self.home_loaded = false;
        self.home_error = None;
        self.home_started = false;
        self.route = Route::Home;
        self.remember_place();
        self.shelf = None;
        self.library = None;
        self.library_selecting = false;
        self.library_selected.clear();
        self.detail = None;
        self.person = None;
        self.person_detail = None;
        self.person_latest.cancel();
        self.detail_return = Route::Home;
        self.detail_stack.clear();
        self.detail_notice = None;
        self.detail_overview_open = false;
        self.search.query = TextEdit::new("");
        self.search.query.focused = false;
        self.search_latest.cancel();
        self.remote = RemoteState::default();
        self.seerr.testing = false;
        self.seerr.probe = None;
        self.seerr.error = None;
        self.seerr_probe.cancel();
        self.seerr_requests.cancel();
        self.seerr_counts.cancel();
        self.seerr_summaries.cancel();
        self.seerr_discover.cancel();
        self.seerr_search.cancel();
        self.seerr_detail_load.cancel();
        self.seerr_series_load.cancel();
        self.seerr_library_load.cancel();
        self.seerr_genres.cancel();
        self.seerr_browse.cancel();
        self.seerr_search_global.cancel();
        self.seerr.series = None;
        self.seerr.series_error = None;
        self.seerr_series_for = None;
        self.seerr.requests.clear();
        self.seerr.counts = None;
        self.seerr.summaries.clear();
        self.seerr.discover = SeerrDiscover::default();
        self.seerr.search = SearchResults::default();
        self.seerr.detail = None;
        self.seerr.in_flight = false;
        self.seerr.loading = false;
        self.seerr.summaries_loading = false;
        self.seerr.discover_loading = false;
        self.seerr.searching = false;
        self.seerr.last_loaded = None;
        self.remote_latest.cancel();
        self.library_scrolls.clear();
        self.pending_scroll = None;
        self.images.clear();
        self.requested_images.clear();
        self.image_order.clear();
        self.image_notice = None;
        self.image_dirty.store(false, Ordering::Relaxed);
        self.step = Step::Idle;
        self.password = TextEdit::new("").secure();
        self.server.focused = true;
    }

    /// Whether the pending in-app start is a file on this device, and whether it reports.
    /// Test-only: the flags decide whether a download plays with no server at all.
    #[cfg(test)]
    pub(crate) fn pending_is_local(&self) -> Option<(bool, bool)> {
        self.pending_in_app
            .as_ref()
            .map(|pending| (pending.local, pending.report))
    }

    pub fn is_signed_in(&self) -> bool {
        matches!(self.step, Step::Ready { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handoff::PlaybackEvent;
    use rune::time::Instant;

    fn state() -> State {
        State {
            server: TextEdit::new(""),
            user: TextEdit::new(""),
            password: TextEdit::new("").secure(),
            step: Step::Idle,
            worker: Worker::new(),
            home_watching: Latest::default(),
            home_rails: Latest::default(),
            home_data: HomeData::default(),
            home_next_up: Latest::default(),
            home_upcoming: Latest::default(),
            home_on_now: Latest::default(),
            home_recently_played: Latest::default(),
            home_collections: Latest::default(),
            home_loaded: false,
            home_error: None,
            home_rails_open: false,
            person_show_all: false,
            hub_filter: rune::TextEdit::new(""),
            home_started: false,
            home_deferred: false,
            image_cache: None,
            images: HashMap::new(),
            placeholders: HashMap::new(),
            requested_images: HashSet::new(),
            current_images: HashSet::new(),
            last_route: Route::Home,
            nav_delta: 0,
            library_return: Route::Home,
            recent_libraries: Vec::new(),
            image_notice: None,
            image_order: VecDeque::new(),
            image_fades: HashMap::new(),
            pending_images: VecDeque::new(),
            last_input_at: None,
            detail_below_fold_ready: true,
            detail_opened_at: None,
            route: Route::Home,
            shelf: None,
            library: None,
            library_selecting: false,
            library_selected: std::collections::HashSet::new(),
            playlist_editing: false,
            playlist_remove_load: Latest::default(),
            library_page: Latest::default(),
            library_counts: Latest::default(),
            library_facets: Latest::default(),
            hover_preview_load: Latest::default(),
            library_genres: Latest::default(),
            detail: None,
            person: None,
            person_return: Route::Home,
            person_detail: None,
            person_latest: Latest::default(),
            seerr_person_load: Latest::default(),
            detail_page: Latest::default(),
            deep_link_load: Latest::default(),
            pending_deep_link: None,
            detail_similar_load: Latest::default(),
            detail_similar_for: None,
            detail_episodes: Latest::default(),
            detail_return: Route::Home,
            detail_return_focus: None,
            overlay_return_focus: None,
            detail_stack: Vec::new(),
            detail_notice: None,
            detail_imdb: None,
            detail_imdb_for: None,
            detail_match_id: None,
            home_from_cache: false,
            next_up_announced: false,
            detail_extras: Vec::new(),
            detail_collections: Vec::new(),
            detail_collections_for: None,
            detail_collections_load: Latest::default(),
            detail_theme_songs: Vec::new(),
            detail_theme_videos: Vec::new(),
            detail_theme_load: Latest::default(),
            detail_theme_for: None,
            theme_audio: None,
            theme_audio_title: None,
            theme_audio_load: Latest::default(),
            theme_audio_starting: false,
            theme_video: None,
            theme_video_on: false,
            theme_video_load: Latest::default(),
            theme_video_starting: false,
            resume_conflict: None,
            detail_extras_for: None,
            detail_extras_load: Latest::default(),
            detail_imdb_load: Latest::default(),
            imdb_ratings: None,
            imdb_ratings_loading: false,
            imdb_ratings_error: None,
            imdb_ratings_load: Latest::default(),
            omdb_key: TextEdit::new("").secure(),
            downloads_path: TextEdit::new(""),
            seerr: SeerrState::new(&Config::default()),
            downloads: DownloadsState::default(),
            seerr_probe: Latest::default(),
            seerr_requests: Latest::default(),
            seerr_counts: Latest::default(),
            seerr_summaries: Latest::default(),
            seerr_discover: Latest::default(),
            seerr_search: Latest::default(),
            seerr_detail_load: Latest::default(),
            seerr_detail_for: None,
            seerr_series_load: Latest::default(),
            seerr_library_load: Latest::default(),
            seerr_genres: Latest::default(),
            seerr_browse: Latest::default(),
            seerr_search_global: Latest::default(),
            seerr_browse_for: None,
            seerr_series_for: None,
            card_menu: None,
            discovered: Vec::new(),
            discovering: false,
            discovery_load: Latest::default(),
            idle: idle::IdleGuard::default(),
            playlist_picker_open: false,
            playlist_picker_item: None,
            playlist_picker_ids: None,
            playlist_add_load: Latest::default(),
            playlist_add_pending: None,
            collection_picker_open: false,
            collection_picker_item: None,
            collection_picker_ids: None,
            collection_choices: Vec::new(),
            collection_choices_loading: false,
            collection_choices_load: Latest::default(),
            collection_add_load: Latest::default(),
            collection_add_pending: None,
            playlist_create_open: false,
            playlist_new_name: TextEdit::new(""),
            cast_picker_open: false,
            cast_item: None,
            cast_sessions: Vec::new(),
            cast_loading: false,
            cast_sessions_load: Latest::default(),
            cast_send_load: Latest::default(),
            transfer_after_cast: false,
            toast: Toast::default(),
            playlist_create_load: Latest::default(),
            detail_overview_open: false,
            detail_tech_open: false,
            playback_start: Latest::default(),
            playback: None,
            launching: false,
            playback_error: None,
            pending_play: None,
            next_playback: 0,
            search: SearchState::new(),
            search_latest: Latest::default(),
            search_hints: Latest::default(),
            search_return: Route::Home,
            remote: RemoteState::default(),
            remote_latest: Latest::default(),
            live: LiveState::default(),
            notifications: false,
            key_bindings: KeyBindings::default(),
            rebinding: None,
            live_reminders: Vec::new(),
            reminders_fired: HashSet::new(),
            last_reminder_check: Instant::now(),
            quick: None,
            quick_start: Latest::default(),
            quick_poll: Latest::default(),
            quick_auth: Latest::default(),
            live_latest: Latest::default(),
            live_open: Latest::default(),
            live_close: Latest::default(),
            pending_zap: None,
            pending_live: None,
            in_app: None,
            in_app_fill: false,
            in_app_speed: 1.0,
            in_app_volume: 1.0,
            queue: Vec::new(),
            queue_at: 0,
            in_app_queue_open: false,
            autoplay_next: true,
            subtitle_mode: SubtitleMode::Forced,
            skip_mode: crate::config::SkipMode::Ask,
            still_watching: true,
            still_watching_episodes: 3,
            still_watching_minutes: 90,
            resume_rewind_seconds: 10,
            downmix_stereo: false,
            audio_passthrough: false,
            audio_delay_ms: 0,
            audio_mode: crate::config::AudioMode::Off,
            reduce_motion: false,
            hdr: crate::config::HdrMode::Auto,
            hdr_status: rune::HdrStatus::Unknown,
            hdr_pending: None,
            settings_query: rune::TextEdit::new(""),
            library_search: rune::TextEdit::new(""),
            library_search_due: None,
            in_app_run_episodes: 0,
            in_app_last_input: Instant::now(),
            in_app_play_since: Instant::now(),
            in_app_query_at: Instant::now(),
            last_in_app_error: None,
            still_watching_open: false,
            still_watching_next: None,
            still_watching_since: None,
            still_watching_countdown: 60,
            sleep_fade_percent: 100,
            sleep_deadline: None,
            sleep_end_of_episode: false,
            in_app_sleep_open: false,
            in_app_quality_open: false,
            in_app_goto_open: false,
            in_app_gear_open: false,
            in_app_gear_returns: false,
            in_app_goto: rune::TextEdit::new(""),
            loop_a: None,
            loop_b: None,
            checkpoints: std::collections::HashMap::new(),
            checkpoint_at: Instant::now(),
            subtitle_background: SubtitleBackground::Dim,
            subtitle_font: SubtitleFont::Sans,
            subtitle_color: SubtitleColor::White,
            subtitle_outline: SubtitleOutline::Off,
            subtitle_position: SubtitlePosition::Bottom,
            subtitle_style: SubtitleStyle::Normal,
            subtitle_opacity: 1.0,
            subtitle_background_opacity: 1.0,
            subtitle_language: String::new(),
            audio_language: String::new(),
            seek_step_ms: 10_000,
            window_size: (0.0, 0.0),
            fullscreen: false,
            pending_fullscreen: None,
            image_scale: 1.0,
            library_image_rows: 0..0,
            mpris: None,
            window_position: (0.0, 0.0),
            queue_load: Latest::default(),
            playlists: Vec::new(),
            playlists_load: Latest::default(),
            in_app_minimized: false,
            sidebar_collapsed: false,
            shortcuts_open: false,
            osd_visible: true,
            osd_hide_at: None,
            osd_focus_pending: false,
            in_app_next_focus: 0,
            in_app_next_offered: false,
            in_app_start: Latest::default(),
            play_prefetch: Latest::default(),
            prefetched_playback: None,
            trailer_loading: false,
            trailer_load: Latest::default(),
            in_app_segments: Vec::new(),
            in_app_segments_load: Latest::default(),
            in_app_subtitles: Subtitles::default(),
            loudness: false,
            loudness_cache: std::collections::HashMap::new(),
            loudness_load: Latest::default(),
            loudness_for: None,
            subtitle_sync: Latest::default(),
            subtitle_sync_progress: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            subtitle_sync_cancel: Arc::new(AtomicBool::new(false)),
            subtitle_sync_seen: 0,
            in_app_subtitle_search: SubtitleSearch::default(),
            in_app_subtitle_search_load: Latest::default(),
            in_app_subtitle_download_load: Latest::default(),
            pending_subtitle_before: None,
            in_app_subtitle_load: Latest::default(),
            in_app_image_load: Latest::default(),
            in_app_streams_load: Latest::default(),
            in_app_audio_tracks: Vec::new(),
            in_app_audio_open: false,
            in_app_audio_chosen: false,
            in_app_audio_index: None,
            in_app_audio_for: None,
            in_app_video: None,
            in_app_container: None,
            in_app_stats: false,
            in_app_prev: None,
            in_app_neighbours_load: Latest::default(),
            in_app_chapters_open: false,
            in_app_next: None,
            in_app_next_dismissed: false,

            in_app_hover: None,
            in_app_seek_width: 0.0,
            in_app_hover_armed: false,
            in_app_trickplay_key: None,
            trickplay_tiles: std::collections::VecDeque::new(),
            trickplay_due: None,
            in_app_launching: false,
            pending_in_app: None,
            waker: None,
            library_scrolls: HashMap::new(),
            pending_scroll: None,
            in_app_source: None,
            in_app_source_for: None,
            version_choices: std::collections::HashMap::new(),
            playback_quality: crate::config::PlaybackQuality::Auto,
            quality_choices: std::collections::HashMap::new(),
            hidden_home: std::collections::HashSet::new(),
            spoiler_guard: true,
            saved_views: Vec::new(),
            home_hero: false,
            hover_preview_enabled: false,
            hover_preview: None,
            light_theme: false,
            big_screen: false,
            ui_mode_restart: false,
            focus_first: false,
            focused_key: None,
            focused_card_rect: None,
            nav_col: None,
            focus_route: None,
            focus_layers: FocusLayers::default(),
            card_menu_focus: None,
            high_contrast: false,
            keyboard: Keyboard::default(),
            media: false,
            media_ready: false,
            pending_exit: None,
            text_scale: 1.0,
            mpris_shuffle: false,

            mpris_art_cache: std::cell::RefCell::new(None),
            tray: None,
            tray_events: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::VecDeque::new(),
            )),
            tray_tooltip: String::new(),
            quit_requested: false,
            open_requested: false,
            window_title: "Runefin".into(),
            history: Vec::new(),
            pending_place: None,
            history_ms: 0,
            preplay_open: false,
            image_dirty: Arc::new(AtomicBool::new(false)),
            fetch_home: false,
            persist: false,
            config: Config::fresh(),
        }
    }

    fn item(id: &str) -> Item {
        Item {
            id: id.into(),
            name: id.into(),
            ..Item::default()
        }
    }

    #[test]
    fn cached_home_art_is_not_requested_for_a_saved_non_home_screen() {
        let make = |kind: &str| crate::config::LastPlace {
            kind: kind.into(),
            id: None,
            name: None,
            collection_type: None,
        };
        assert!(!saved_place_opens_other_screen(None));
        assert!(!saved_place_opens_other_screen(Some(&make("home"))));
        for kind in ["library", "detail", "livetv"] {
            assert!(
                saved_place_opens_other_screen(Some(&make(kind))),
                "{kind} opens instead of Home and must not fetch cached Home posters"
            );
        }
    }

    #[test]
    fn reopening_a_library_restores_the_scroll_it_was_left_at() {
        let mut s = state();
        s.step = Step::Ready {
            server_name: "example".into(),
        };
        s.open_library("lib".into(), "Movies".into(), Some("movies".into()));
        if let Some(library) = &s.library {
            library.set_scroll_y(420.0);
        }
        s.go_home();
        assert_eq!(s.library_scrolls.get("lib"), Some(&420.0));
        s.open_library("lib".into(), "Movies".into(), Some("movies".into()));
        if let Some(library) = &mut s.library {
            library.items.push(item("x"));
        }
        assert_eq!(s.take_pending_scroll(), Some(420.0));
    }

    #[test]
    fn a_launch_override_shows_the_running_mode_until_settings_changes_it() {
        let mut s = state();
        s.config.ui_mode = None;
        s.big_screen = true; // `--big-screen` with a desktop file
        assert!(s.shown_big_screen(), "the card shows the mode in use");
        assert!(!s.ui_mode_restart, "a launch override is already applied");

        s.toggle_ui_mode();
        assert_eq!(s.config.ui_mode.as_deref(), Some("desktop"));
        assert!(!s.shown_big_screen(), "the pending choice shows at once");
        assert!(s.ui_mode_restart, "and asks for a restart");

        s.toggle_ui_mode();
        assert_eq!(s.config.ui_mode.as_deref(), Some("big-screen"));
        assert!(s.shown_big_screen());
        assert!(s.ui_mode_restart);
    }

    #[test]
    fn the_first_library_page_queues_one_page_ahead_and_later_pages_append() {
        let mut s = state();
        s.step = Step::Ready {
            server_name: "example".into(),
        };
        s.library = Some(LibraryState::new(
            "lib".into(),
            "Movies".into(),
            Some("movies".into()),
        ));
        s.apply_library_page(LibraryPage {
            start_index: 0,
            items: vec![item("a"), item("b")],
            total: 4,
            error: None,
        });
        let library = s.library.as_ref().expect("the library is open");
        assert_eq!(library.items.len(), 2);
        assert!(library.prefetched);
        s.apply_library_page(LibraryPage {
            start_index: 2,
            items: vec![item("c"), item("d")],
            total: 4,
            error: None,
        });
        let library = s.library.as_ref().expect("the library is open");
        assert_eq!(library.items.len(), 4);
        assert!(!library.has_more());
    }

    #[test]
    fn a_playback_event_from_an_old_session_is_ignored() {
        let mut s = state();
        s.playback = Some(PlaybackSession {
            item: item("episode"),
            item_id: "episode".into(),
            session_id: "session".into(),
            position_ms: 0,
            duration_ms: Some(60_000),
            paused: false,
            generation: 7,
            last_report: Instant::now(),
            handle: None,
        });
        s.on_playback_event(7, PlaybackEvent::Position(500));
        assert_eq!(
            s.playback.as_ref().map(|session| session.position_ms),
            Some(500)
        );
        s.on_playback_event(8, PlaybackEvent::Position(900));
        assert_eq!(
            s.playback.as_ref().map(|session| session.position_ms),
            Some(500)
        );
        s.stop_playback();
        assert!(s.playback.is_none());
    }

    #[test]
    fn a_late_image_for_a_forgotten_key_is_dropped() {
        let mut s = state();
        s.image_cache = Some(ImageCache::new(Arc::new(|| {})));
        s.apply(Msg::Image {
            key: "late-tile".into(),
            bytes: Ok(vec![0]),
            placeholder: None,
        });
        assert!(
            !s.images.contains_key("late-tile"),
            "an answer for a key nobody requests must not resurrect it"
        );
    }

    #[test]
    fn the_image_cache_counts_decoded_bytes() {
        let cache = ImageCache::new(Arc::new(|| {}));
        let pixels = vec![0; 64 * 64 * 4];
        let image = cache.rgba(64, 64, pixels);
        image.wait().expect("the RGBA image decodes");
        assert_eq!(decoded_image_bytes(&image), (64 * 64 * 4) * 4 / 3);
    }

    #[test]
    fn a_tile_change_waits_for_the_pointer_to_settle() {
        let mut s = state();
        let mut item = crate::demo::in_app().item;
        item.trickplay = Some(crate::demo::trickplay_manifest());
        s.in_app_trickplay_key = Some("old-tile".into());
        s.ensure_trickplay_tile(&item, 16 * 60_000);
        let (_, _, due) = s.trickplay_due.clone().expect("a tile change is debounced");
        assert!(
            due > Instant::now(),
            "not fetched while the pointer is moving"
        );
        assert!(
            s.trickplay_pending(),
            "the host must keep a wake scheduled, or a resting pointer never loads"
        );
        // As if 140 ms passed without another move: the fetch is attempted (no session here,
        // so it stops after the request point, which is enough to prove the debounce fired).
        s.trickplay_due = Some((item, 16 * 60_000, Instant::now() - Duration::from_millis(1)));
        assert!(s.poll_trickplay());
        assert!(s.trickplay_due.is_none());
        assert!(!s.trickplay_pending());
    }

    #[test]
    fn trickplay_width_follows_the_screen_it_draws_on() {
        let mut s = state();
        assert_eq!(s.in_app_trickplay_min_width(), 480, "desktop preview");
        assert_eq!(s.hover_trickplay_min_width(), 320, "desktop card");
        s.big_screen = true;
        assert_eq!(s.in_app_trickplay_min_width(), 960, "TV scrub preview");
        assert_eq!(s.hover_trickplay_min_width(), 640, "TV card");
    }

    #[test]
    fn decoded_images_are_bounded_and_failed_fetches_can_retry() {
        let mut s = state();
        s.image_cache = Some(ImageCache::new(Arc::new(|| {})));
        for index in 0..(IMAGE_CACHE_LIMIT + 10) {
            let key = format!("image-{index}");
            s.requested_images.insert(key.clone());
            s.apply(Msg::Image {
                key,
                bytes: Ok(vec![0]),
                placeholder: None,
            });
        }
        assert!(s.images.len() <= IMAGE_CACHE_LIMIT);
        s.requested_images.insert("retry-me".into());
        s.apply(Msg::Image {
            key: "retry-me".into(),
            bytes: Err("offline".into()),
            placeholder: None,
        });
        assert!(!s.requested_images.contains("retry-me"));
    }

    #[test]
    fn a_visible_image_survives_the_cache_limit() {
        let mut s = state();
        s.image_cache = Some(ImageCache::new(Arc::new(|| {})));
        s.current_images.insert("keep".into());
        s.requested_images.insert("keep".into());
        s.apply(Msg::Image {
            key: "keep".into(),
            bytes: Ok(vec![0]),
            placeholder: None,
        });
        for index in 0..(IMAGE_CACHE_LIMIT + 10) {
            let key = format!("other-{index}");
            s.requested_images.insert(key.clone());
            s.apply(Msg::Image {
                key,
                bytes: Ok(vec![0]),
                placeholder: None,
            });
        }
        assert!(
            s.images.contains_key("keep"),
            "the screen's image is not evicted by another menu's load"
        );
        assert!(s.images.len() <= IMAGE_CACHE_LIMIT);
    }

    #[test]
    fn a_placeholder_lifts_after_the_short_blur_beat() {
        let mut s = state();
        s.image_cache = Some(ImageCache::new(Arc::new(|| {})));
        s.requested_images.insert("poster".into());
        s.apply(Msg::Image {
            key: "poster".into(),
            bytes: Ok(vec![0]),
            placeholder: Some(vec![
                0;
                (crate::image::PLACEHOLDER_WIDTH * crate::image::PLACEHOLDER_HEIGHT * 4)
                    as usize
            ]),
        });
        assert!(s.placeholders.contains_key("poster"));
        assert_eq!(s.image_alpha("poster"), 0.0);
        std::thread::sleep(Duration::from_millis(130));
        assert!(s.poll());
        assert_eq!(s.image_alpha("poster"), 1.0);
    }

    #[test]
    fn a_revoked_session_returns_to_the_connect_screen_instead_of_a_dead_home() {
        let config = Config {
            server_url: "http://198.51.100.2:8096".into(),
            user_id: "u1".into(),
            user_name: "example-user".into(),
            token: "stale".into(),
            ..Config::default()
        };
        let mut state = State::from_config(config);
        state.home_failed("Your session expired. Sign in again.".into());
        assert!(!state.is_signed_in());
        assert!(state.config.token.is_empty());
        assert!(matches!(state.step, Step::Failed(_)));
        assert_eq!(state.config.server_url, "http://198.51.100.2:8096");
    }

    #[test]
    fn subtitle_preferences_survive_a_restart_and_can_be_saved_on_close() {
        let config = Config {
            subtitle_size: 1.4,
            subtitle_delay_ms: 250,
            subtitle_font: Some(SubtitleFont::Serif),
            subtitle_color: Some(SubtitleColor::Cyan),
            subtitle_outline: Some(SubtitleOutline::Thick),
            subtitle_position: Some(SubtitlePosition::Top),
            subtitle_style: Some(SubtitleStyle::Bold),
            subtitle_opacity: Some(0.9),
            subtitle_background_opacity: Some(0.3),
            ..Config::fresh()
        };
        let mut state = State::from_config(config);
        assert!((state.in_app_subtitles.size - 1.4).abs() < 0.001);
        assert_eq!(state.in_app_subtitles.delay_ms, 250);
        assert_eq!(state.subtitle_font, SubtitleFont::Serif);
        assert_eq!(state.subtitle_color, SubtitleColor::Cyan);
        assert_eq!(state.subtitle_outline, SubtitleOutline::Thick);
        assert_eq!(state.subtitle_position, SubtitlePosition::Top);
        assert_eq!(state.subtitle_style, SubtitleStyle::Bold);
        assert!((state.subtitle_opacity - 0.9).abs() < 0.001);
        assert!((state.subtitle_background_opacity - 0.3).abs() < 0.001);

        state.in_app_subtitles.size = 1.2;
        state.in_app_subtitles.delay_ms = -300;
        state.subtitle_font = SubtitleFont::Mono;
        state.subtitle_opacity = 0.6;
        state.omdb_key = TextEdit::new("abcd1234").secure();
        state.save_preferences();
        assert!((state.config.subtitle_size - 1.2).abs() < 0.001);
        assert_eq!(state.config.subtitle_delay_ms, -300);
        assert_eq!(state.config.subtitle_font, Some(SubtitleFont::Mono));
        assert_eq!(state.config.subtitle_opacity, Some(0.6));
        assert_eq!(state.config.omdb_api_key.as_deref(), Some("abcd1234"));

        // A file written before the preference existed has 0; it must mean the default size.
        let old = State::from_config(Config::fresh());
        assert!((old.in_app_subtitles.size - 1.0).abs() < 0.001);
    }

    #[test]
    fn a_stored_session_opens_signed_in() {
        let config = Config {
            server_url: "http://198.51.100.2:8096".into(),
            user_id: "u1".into(),
            user_name: "example-user".into(),
            server_name: "example".into(),
            token: "tok".into(),
            device_id: "dev".into(),
            ..Config::default()
        };
        let s = State::from_config(config);
        assert!(s.is_signed_in());
    }

    #[test]
    fn an_empty_server_stops_before_any_request() {
        let mut s = state();
        assert!(!s.connect());
        match &s.step {
            Step::Failed(f) => {
                assert_eq!(f.stage, Stage::Server);
                assert_eq!(f.message, "Enter your server's address.");
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn a_server_without_a_user_stops_at_the_credentials_step() {
        let mut s = state();
        s.server = TextEdit::new("192.0.2.10:8096");
        assert!(!s.connect());
        match &s.step {
            Step::Failed(f) => assert_eq!(f.stage, Stage::Credentials),
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn a_valid_form_normalises_the_url_and_goes_to_signing_in() {
        let mut s = state();
        s.server = TextEdit::new("  192.0.2.10:8096/  ");
        s.user = TextEdit::new("luis");
        assert!(s.connect());
        assert_eq!(s.step, Step::SigningIn);
        assert_eq!(s.config.server_url, "http://192.0.2.10:8096");
    }

    #[test]
    fn a_successful_sign_in_is_stored_and_lands_on_ready() {
        let mut s = state();
        s.apply(Msg::Connected(Ok(crate::net::Session {
            server_url: "http://198.51.100.2:8096".into(),
            server_name: "example".into(),
            version: "12.4.0".into(),
            user_id: "u1".into(),
            user_name: "example-user".into(),
            token: "tok".into(),
        })));
        assert!(s.is_signed_in());
        assert_eq!(s.config.token, "tok");
        assert_eq!(s.config.user_name, "example-user");
    }

    #[test]
    fn a_failed_sign_in_keeps_the_typed_server_so_the_user_can_fix_it() {
        let mut s = state();
        s.server = TextEdit::new("198.51.100.9:8096");
        s.user = TextEdit::new("luis");
        s.apply(Msg::Connected(Err(Failure {
            stage: Stage::Server,
            message: "Can't reach the server.".into(),
        })));
        assert!(!s.is_signed_in());
        assert_eq!(s.server.text, "198.51.100.9:8096");
        assert!(matches!(s.step, Step::Failed(_)));
    }

    #[test]
    fn the_home_ambient_uses_the_first_item_that_has_a_backdrop() {
        let mut s = state();
        let mut home = crate::demo::home();
        home.resume[0].backdrop_image_tags = None;
        home.latest[0].items[0].backdrop_image_tags = Some(vec!["ambient".into()]);
        s.home_data = home;
        let key = s.home_backdrop_key().expect("a backdrop is available");
        assert!(key.contains("his-girl-friday"));
        assert!(key.contains("1280"));
    }

    #[test]
    fn signing_out_clears_the_session_but_not_the_server() {
        let mut s = state();
        s.apply(Msg::Connected(Ok(crate::net::Session {
            server_url: "http://198.51.100.2:8096".into(),
            server_name: "example".into(),
            version: "12.4.0".into(),
            user_id: "u1".into(),
            user_name: "example-user".into(),
            token: "tok".into(),
        })));
        s.sign_out();
        assert!(!s.is_signed_in());
        assert!(s.config.token.is_empty());
        assert_eq!(s.config.server_url, "http://198.51.100.2:8096");
    }

    #[test]
    fn shortcuts_can_be_remapped_but_not_duplicated() {
        let mut s = state();
        assert_eq!(s.key_bindings.mute, "m");
        s.begin_rebind(ShortcutAction::Mute);
        assert!(s.capture_shortcut("b"));
        assert_eq!(s.key_bindings.mute, "b");
        s.begin_rebind(ShortcutAction::Fit);
        assert!(!s.capture_shortcut("b"), "fit cannot steal mute's key");
        assert_eq!(s.key_bindings.fit, "f");
        s.reset_shortcuts();
        assert_eq!(s.key_bindings.mute, "m");
        assert_eq!(s.key_bindings.fit, "f");
    }

    #[test]
    fn live_tv_is_remembered_as_a_place_to_restore() {
        let mut s = state();
        s.route = Route::LiveTv;
        s.remember_place();
        assert_eq!(
            s.config
                .last_place
                .as_ref()
                .map(|place| place.kind.as_str()),
            Some("livetv")
        );
    }

    #[test]
    fn text_size_cycles_and_updates_the_global_token_scale() {
        let mut s = state();
        assert_eq!(s.text_scale, 1.0);
        s.cycle_text_scale();
        assert_eq!(s.text_scale, 1.15);
        assert!((crate::theme::text_scale() - 1.15).abs() < f32::EPSILON);
        s.cycle_text_scale();
        s.cycle_text_scale();
        assert_eq!(s.text_scale, 0.85);
        s.cycle_text_scale();
        assert_eq!(s.text_scale, 1.0);
        crate::theme::set_text_scale(1.0);
    }

    #[test]
    fn a_deep_link_waits_for_sign_in_before_it_navigates() {
        let mut s = state();
        let link = crate::deep_link::DeepLink::Item("8f2a1c4e5b6d7f8091a2b3c4d5e6f708".into());
        s.open_deep_link(link.clone());
        assert_eq!(
            s.pending_deep_link,
            Some(link),
            "the link is kept, not dropped"
        );
        assert!(
            s.detail.is_none(),
            "nothing opens before there is a session"
        );
    }

    #[test]
    fn the_collection_picker_targets_the_card_or_the_detail_item() {
        let mut s = state();
        let item = Item {
            id: "movie-1".into(),
            name: "A Film".into(),
            kind: "Movie".into(),
            ..Item::default()
        };
        s.open_collection_picker_for(item.clone());
        assert!(s.collection_picker_open);
        assert_eq!(s.collection_picker_ids, Some(vec!["movie-1".into()]));
        assert_eq!(
            s.collection_picker_item
                .as_ref()
                .map(|item| item.id.as_str()),
            Some("movie-1")
        );
        s.close_collection_picker();
        assert!(!s.collection_picker_open);
        assert!(s.collection_picker_ids.is_none());
    }
}
