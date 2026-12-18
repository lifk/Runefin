//! Turning a `PlaybackInfo` answer into the URL and method the player opens, and where a
//! resumed stream starts. Pure decisions, kept beside the player but out of its session code so
//! both the real start and the detail page's prefetch use one rule.

use jellyfin_api::{Client, PlaybackInfoResponse};

use super::*;

/// A Dolby Vision source, by the server's own range label.
pub(super) fn item_is_dolby_vision(item: &Item) -> bool {
    item.media_sources
        .iter()
        .flat_map(|source| source.media_streams.iter())
        .filter(|stream| stream.kind == "Video")
        .filter_map(|stream| stream.video_range.as_deref())
        .any(|range| {
            let range = range.to_ascii_lowercase();
            range.contains("dovi") || range.contains("dolby")
        })
}

/// Why the server is converting: the chosen cap is the most useful fact, then the codec and
/// container the device profile refused. The quality panel shows this verbatim.
pub(super) fn transcode_reason(
    source: &jellyfin_api::PlaybackMediaSource,
    max_bitrate: Option<i64>,
) -> String {
    if let Some(cap) = max_bitrate
        && let Some(bitrate) = source.bitrate
        && bitrate > cap
    {
        return format!(
            "The {} Mbps cap is below this file's {} Mbps.",
            cap / 1_000_000,
            bitrate / 1_000_000
        );
    }
    if let Some(reason) = source
        .transcoding_url
        .as_deref()
        .and_then(server_transcode_reason)
    {
        return reason;
    }
    let codec = source
        .media_streams
        .iter()
        .find(|stream| stream.kind == "Video")
        .and_then(|stream| stream.codec.as_deref());
    let container = source.container.as_deref().unwrap_or("file");
    match codec {
        Some(codec) => format!("The device profile cannot direct-play {codec} in {container}."),
        None => format!("The device profile cannot direct-play this {container} file."),
    }
}

/// The server's own `TranscodeReasons` query value, written into the notice so the quality and
/// pre-playback panels say why the file is converted instead of only naming the codec/container.
fn server_transcode_reason(url: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let value = query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        name.eq_ignore_ascii_case("TranscodeReasons")
            .then_some(value)
    })?;
    let decoded = value.replace("%2C", ",").replace("%2c", ",");
    let mut labels: Vec<String> = Vec::new();
    for code in decoded
        .split(',')
        .map(str::trim)
        .filter(|code| !code.is_empty())
    {
        let label = match code {
            "ContainerNotSupported" => "unsupported container",
            "VideoCodecNotSupported" => "unsupported video codec",
            "AudioCodecNotSupported" => "unsupported audio codec",
            "SubtitleCodecNotSupported" => "image subtitle needs server encoding",
            "VideoRangeTypeNotSupported" => "unsupported HDR/Dolby Vision range",
            "AudioChannelsNotSupported" => "unsupported audio channel layout",
            "ContainerBitrateExceedsLimit" => "file exceeds the bitrate limit",
            "VideoProfileNotSupported" => "unsupported video profile",
            "AudioProfileNotSupported" => "unsupported audio profile",
            "VideoLevelNotSupported" => "unsupported video level",
            "VideoResolutionNotSupported" => "unsupported resolution",
            "VideoBitDepthNotSupported" => "unsupported video bit depth",
            "VideoFramerateNotSupported" => "unsupported frame rate",
            "AudioBitrateNotSupported" => "unsupported audio bitrate",
            "AudioSampleRateNotSupported" => "unsupported audio sample rate",
            "AudioBitDepthNotSupported" => "unsupported audio bit depth",
            _ => code,
        };
        if !labels.iter().any(|existing| existing == label) {
            labels.push(label.to_string());
        }
    }
    (!labels.is_empty()).then(|| format!("Server is transcoding: {}.", labels.join("; ")))
}

/// The offset to add to a transcoded stream's clock so it reads in file time. A stream that
/// starts at the resume point but reports zero needs the resume point added; one that carries
/// the file's own timestamps needs nothing.
pub(super) fn transcode_position_base(raw_ms: i64, expected_ms: i64) -> i64 {
    if raw_ms > 0 && raw_ms + 2_000 < expected_ms {
        expected_ms
    } else {
        0
    }
}

/// Whether the server's transcoding URL already carries the requested start. Jellyfin writes
/// `StartTimeTicks`; a URL without it transcodes from the file's beginning, so the picture
/// must be seeked after the first frame or the resume clock would be a lie.
pub(super) fn url_starts_at(url: &str, start_ms: i64) -> bool {
    if start_ms <= 0 {
        return true;
    }
    let lower = url.to_ascii_lowercase();
    let Some(at) = lower
        .find("starttimeticks=")
        .or_else(|| lower.find("startticks="))
    else {
        return false;
    };
    let value = url[at..]
        .split_once('=')
        .map(|(_, value)| value)
        .unwrap_or_default()
        .split('&')
        .next()
        .unwrap_or_default();
    value.parse::<i64>().is_ok_and(|ticks| {
        (ticks - start_ms.saturating_mul(jellyfin_api::TICKS_PER_MS)).abs()
            <= 2_000 * jellyfin_api::TICKS_PER_MS
    })
}

/// The session's length, for clamping a second sync window to the file.
pub(super) fn session_duration_ms(state: &State) -> i64 {
    state
        .in_app
        .as_ref()
        .and_then(|session| session.duration_ms)
        .unwrap_or(0)
}

/// Where the pipeline should start: the resume point, unless the negotiated source already
/// begins there (a transcode URL that carries `StartTimeTicks`).
pub(super) fn resume_target(method: &'static str, url: &str, start_ms: i64) -> Option<i64> {
    let needs_seek = start_ms > 0 && (method != "Transcode" || !url_starts_at(url, start_ms));
    needs_seek.then_some(start_ms)
}

/// The start worker's answer as the session wants it: the position the first picture shows, and
/// the reason it is not the resume point when it could not be reached.
pub(super) fn resume_notice(
    started_ms: Option<i64>,
    resume_at: Option<i64>,
    notice: Option<String>,
) -> (Option<i64>, Option<String>) {
    match (started_ms, resume_at) {
        (Some(started), _) => (Some(started), notice),
        (None, Some(target)) => (
            Some(0),
            Some(format!(
                "Could not resume at {}; starting from the beginning.",
                crate::detail::format_time(target)
            )),
        ),
        (None, None) => (None, notice),
    }
}

/// Pick the URL and the method the server offered. Direct play wins unless the reader capped
/// the bitrate below the file's own or the server says the profile cannot play it.
pub(super) fn choose_playback(
    client: &Client,
    response: Option<&PlaybackInfoResponse>,
    source_id: Option<&str>,
    max_bitrate: Option<i64>,
    fallback: &str,
) -> (String, &'static str, Option<String>, Option<String>) {
    let Some(response) = response else {
        return (
            fallback.to_string(),
            "DirectPlay",
            None,
            Some("PlaybackInfo failed; playing the file directly.".into()),
        );
    };
    let source = source_id
        .and_then(|id| response.media_sources.iter().find(|source| source.id == id))
        .or_else(|| response.media_sources.first());
    let Some(source) = source else {
        return (
            fallback.to_string(),
            "DirectPlay",
            None,
            Some("PlaybackInfo returned no source; playing the file directly.".into()),
        );
    };
    let play_session = response
        .play_session_id
        .clone()
        .or_else(|| source.play_session_id.clone());
    let capped = max_bitrate.is_some_and(|cap| source.bitrate.is_some_and(|bitrate| bitrate > cap));
    if source.supports_direct_play && !capped {
        return (fallback.to_string(), "DirectPlay", play_session, None);
    }
    if !source.supports_direct_play
        && source.supports_direct_stream
        && let Some(url) = &source.direct_stream_url
    {
        return (
            client.authed_url(url),
            "DirectStream",
            play_session,
            Some("The server is copying the video and converting its audio or subtitles.".into()),
        );
    }
    if source.supports_transcoding
        && let Some(url) = &source.transcoding_url
    {
        return (
            client.authed_url(url),
            "Transcode",
            play_session,
            Some(transcode_reason(source, max_bitrate)),
        );
    }
    (
        fallback.to_string(),
        "DirectPlay",
        None,
        Some("The server offered no playable URL; playing the file directly.".into()),
    )
}
