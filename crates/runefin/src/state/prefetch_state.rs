//! The detail page's playback head start: a 4K film is transcoded for the TV's browser and the
//! server needs seconds for its first fragment, so the negotiation and a hidden preload run
//! while the reader is still on the page. The real player then opens the same transcode.
//!
//! Part of `State`'s impl, kept out of the player module.

use rune::time::Instant;
use std::time::Duration;

use jellyfin_api::{Client, PlaybackInfoRequest};

use super::in_app_state::requested_audio_channels;
use super::playback_choice::choose_playback;
use super::*;

/// A playback negotiation done while the detail page is open. A 4K HEVC item is transcoded to
/// H.264 for the TV's browser, and the server's ffmpeg needs seconds before the first frame; a
/// hidden preload starts that work while the reader is still reading. Its URL is then used for
/// the real player, so the same transcode session is attached instead of a second one.
#[derive(Clone)]
pub struct PrefetchedPlayback {
    pub item_id: String,
    pub start_ms: i64,
    pub url: String,
    pub method: &'static str,
    pub play_session_id: Option<String>,
    pub at: Instant,
}

#[cfg(target_arch = "wasm32")]
fn create_prefetch_video(url: &str) {
    use wasm_bindgen::JsCast;
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    if let Some(old) = document.get_element_by_id("runefin-prefetch") {
        old.remove();
    }
    let Ok(element) = document.create_element("video") else {
        return;
    };
    let Ok(video) = element.dyn_into::<web_sys::HtmlVideoElement>() else {
        return;
    };
    video.set_id("runefin-prefetch");
    video.set_muted(true);
    video.set_preload("auto");
    video.set_attribute("playsinline", "").ok();
    video.set_attribute("crossorigin", "anonymous").ok();
    video.set_attribute(
        "style",
        "position:fixed;left:0;top:0;width:2px;height:2px;opacity:0.01;pointer-events:none;z-index:-1",
    )
    .ok();
    video.set_src(url);
    if let Some(body) = document.body() {
        body.append_child(&video).ok();
    }
    // Muted autoplay is allowed. Stop at the first playable fragment: the server's transcode
    // has produced its first seconds, and a paused element no longer competes with the UI (or
    // with the real player) for the TV's decoder.
    let stop = video.clone();
    let pause = wasm_bindgen::closure::Closure::<dyn FnMut()>::once_into_js(move || {
        let _ = stop.pause();
    });
    video
        .add_event_listener_with_callback("canplay", pause.unchecked_ref())
        .ok();
    let _ = video.play();
}

pub(crate) fn forget_prefetch_video() {
    #[cfg(target_arch = "wasm32")]
    if let Some(document) = web_sys::window().and_then(|window| window.document())
        && let Some(video) = document.get_element_by_id("runefin-prefetch")
    {
        video.remove();
    }
}

impl State {
    /// Negotiate the primary action's stream while the detail page is open. Only a page without
    /// JSPI needs this: the request itself would block there, so it runs after the page paints.
    pub(super) fn prefetch_playback_for_detail(&mut self) {
        let Some(item) = self
            .detail
            .as_ref()
            .and_then(|detail| detail.play_target().cloned())
        else {
            return;
        };
        self.prefetch_playback_for(item);
    }

    /// The detail page's own card can start the negotiations before its item request lands: the
    /// card already carries the resume point, and that request is another frozen round trip.
    pub(super) fn prefetch_playback_for(&mut self, item: Item) {
        if !crate::state::LEAN_FETCH {
            return;
        }
        if !self.prefetch_wanted(&item) {
            return;
        }
        // The page can apply twice (its own answer, then a watch-state refresh); a second
        // negotiation would start a second transcode beside the first.
        if self.play_prefetch.is_pending() {
            return;
        }
        if self.prefetched_playback.as_ref().is_some_and(|prefetched| {
            prefetched.item_id == item.id && prefetched.at.elapsed() < Duration::from_secs(60)
        }) {
            return;
        }
        if !is_playable(&item) {
            return;
        }
        let Some(client) = self.client() else {
            return;
        };
        let Some(user_id) = client.user_id().map(str::to_string) else {
            return;
        };
        let reported = item
            .user_data
            .as_ref()
            .and_then(|user| user.position_ms())
            .unwrap_or(0);
        let rewound = if reported > 0 {
            (self.resume_rewind_seconds * 1_000).min(reported)
        } else {
            0
        };
        let start_ms = reported - rewound;
        let fallback = client.direct_stream_url(&item.id).unwrap_or_default();
        let request = PlaybackInfoRequest {
            user_id,
            start_time_ticks: start_ms.saturating_mul(jellyfin_api::TICKS_PER_MS),
            max_streaming_bitrate: Some(8_000_000),
            media_source_id: None,
            audio_stream_index: None,
            subtitle_stream_index: None,
            max_audio_channels: requested_audio_channels(
                self.audio_passthrough,
                self.downmix_stereo,
            ),
            enable_direct_play: true,
            enable_direct_stream: true,
            enable_transcoding: true,
            allow_video_stream_copy: true,
            allow_audio_stream_copy: true,
            device_profile: Client::web_device_profile(),
        };
        self.play_prefetch.request(item.id.clone(), move |item_id| {
            let response = client.playback_info(&item_id, &request).ok();
            let (url, method, play_session_id, _) =
                choose_playback(&client, response.as_ref(), None, Some(8_000_000), &fallback);
            Ok(PrefetchedPlayback {
                item_id,
                start_ms,
                url,
                method,
                play_session_id,
                at: Instant::now(),
            })
        });
    }

    /// Whether this page is the one that should warm the server: an item with a Play action,
    /// on a page whose transport cannot wait on a promise.
    fn prefetch_wanted(&self, item: &Item) -> bool {
        // Without watch state the resume point is unknown, and a prefetch from zero would be
        // thrown away when the page's own item answers with the real position.
        item.user_data.is_some() && item.primary_media_source().is_some()
    }

    pub(super) fn apply_play_prefetch(&mut self, result: Result<PrefetchedPlayback, Failure>) {
        if let Ok(prefetched) = result {
            // Only a transcode needs the head start (the server needs seconds for its first
            // fragment). A direct stream opens at once, and preloading it would download the
            // file's first megabytes for nothing.
            #[cfg(target_arch = "wasm32")]
            if prefetched.method == "Transcode" {
                create_prefetch_video(&crate::player::browser_url(
                    &prefetched.url,
                    prefetched.start_ms,
                ));
            }
            self.prefetched_playback = Some(prefetched);
        }
    }

    pub(super) fn forget_prefetch(&mut self) {
        self.play_prefetch.cancel();
        self.prefetched_playback = None;
        forget_prefetch_video();
    }
}
