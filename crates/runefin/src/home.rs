//! What the home screen shows, built from the server's own lists.
//!
//! `/UserItems/Resume` returns one row per *episode*, so a series watched across several days
//! appears several times. The design asks for one card per series, ordered by the server's own
//! recency, and hides entries untouched for 60 days. That merge and the date arithmetic live
//! here, away from the screen, so both are testable without a server.

use std::collections::HashSet;

use jellyfin_api::{Client, ImageKind, Item, LibraryView};

/// Resume entries older than this are hidden client-side (D2).
const STALE_DAYS: i64 = 60;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct HomeData {
    pub libraries: Vec<LibraryView>,
    pub resume: Vec<Item>,
    /// One next episode per series, from `/Shows/NextUp`.
    pub next_up: Vec<Item>,
    /// Episodes and films the server expects next, by air date.
    #[serde(default)]
    pub upcoming: Vec<Item>,
    /// Live channels with a current program.
    pub on_now: Vec<Item>,
    /// Box sets, so collections are reachable without opening their library first.
    pub collections: Vec<Item>,
    /// Played films and episodes, newest first, deduplicated by series and never duplicating a
    /// Continue Watching card.
    pub recently_played: Vec<Item>,
    pub latest: Vec<LatestRail>,
}

impl HomeData {
    pub fn is_empty(&self) -> bool {
        self.resume.is_empty()
            && self.next_up.is_empty()
            && self.upcoming.is_empty()
            && self.on_now.is_empty()
            && self.collections.is_empty()
            && self.recently_played.is_empty()
            && self.latest.iter().all(|rail| rail.items.is_empty())
    }
}

/// One "Recently added in <library>" rail.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LatestRail {
    pub library: String,
    pub library_id: String,
    pub items: Vec<Item>,
}

/// Continue Watching alone. It is what the first paint needs, and it doesn't depend on the
/// library list, so the screen can show it while the Recently Added rails are still in flight.
/// The series merge and the 60-day cut are the same rules a full load applies.
pub fn load_watching(client: &Client, now_days: i64) -> Result<Vec<Item>, String> {
    let t = crate::bench::timer();
    let items = client.resume(24).map_err(|e| e.user_message())?;
    crate::bench::lap("resume", t);
    Ok(merge_resume(items.items, now_days))
}

/// The library list and one Recently Added rail per video library. One library's query failing
/// is not worth hiding the rest: that rail is skipped and the others stay.
pub fn load_rails(client: &Client, pins: &[String]) -> Result<HomeRails, String> {
    let t = crate::bench::timer();
    let libraries = client.libraries().map_err(|e| e.user_message())?;
    crate::bench::lap("libraries", t);
    let video: Vec<&LibraryView> = libraries
        .iter()
        .filter(|library| is_video_library(library))
        .collect();
    // One global `Latest` is the default. Pinned libraries replace it, never sit beside it.
    let latest = if pins.is_empty() {
        client
            .latest(None, 12)
            .ok()
            .filter(|items| !items.is_empty())
            .map(|items| LatestRail {
                library: "All libraries".into(),
                library_id: String::new(),
                items,
            })
            .into_iter()
            .collect()
    } else {
        let selected: Vec<&LibraryView> = pins
            .iter()
            .filter_map(|id| video.iter().copied().find(|library| &library.id == id))
            .take(4)
            .collect();
        #[cfg(not(target_arch = "wasm32"))]
        let out = std::thread::scope(|scope| {
            let latest_jobs: Vec<_> = selected
                .iter()
                .map(|library| {
                    scope.spawn(move || {
                        let t = crate::bench::timer();
                        let answer = client
                            .latest(Some(&library.id), 12)
                            .ok()
                            .filter(|items| !items.is_empty())
                            .map(|items| LatestRail {
                                library: library.name.clone(),
                                library_id: library.id.clone(),
                                items,
                            });
                        crate::bench::lap("latest", t);
                        answer
                    })
                })
                .collect();
            latest_jobs
                .into_iter()
                .filter_map(|job| job.join().expect("latest worker"))
                .collect::<Vec<LatestRail>>()
        });
        #[cfg(target_arch = "wasm32")]
        let out = selected
            .iter()
            .filter_map(|library| {
                client
                    .latest(Some(&library.id), 12)
                    .ok()
                    .filter(|items| !items.is_empty())
                    .map(|items| LatestRail {
                        library: library.name.clone(),
                        library_id: library.id.clone(),
                        items,
                    })
            })
            .collect::<Vec<LatestRail>>();
        out
    };
    crate::bench::lap("rails", t);
    Ok(HomeRails { libraries, latest })
}

/// The libraries and their rails, without Continue Watching, so the two can land separately.
#[derive(Debug, Clone, Default)]
pub struct HomeRails {
    pub libraries: Vec<LibraryView>,
    pub latest: Vec<LatestRail>,
}

/// Box sets for the home rail, loaded beside the rest so a large library's box-set walk never
/// gates the first paint. A failure is a missing rail, not a broken Home.
pub fn load_collections(client: &Client) -> Vec<Item> {
    client.collections(12).unwrap_or_default()
}

/// The one-episode-per-series rail, loaded beside the rest so its slower query never gates the
/// first paint. A failure is a missing rail, not a broken Home.
pub fn load_next_up(client: &Client) -> Vec<Item> {
    client.next_up_all(12).unwrap_or_default()
}

/// What the server expects next, by air date. Deduplicated by series: two announced episodes of
/// one show are one card, and the rail is about "when is the next thing", not a calendar dump.
pub fn load_upcoming(client: &Client) -> Vec<Item> {
    let items = client.upcoming(24).unwrap_or_default();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let key = item.series_id.as_deref().unwrap_or(item.id.as_str());
        if seen.insert(key.to_string()) {
            out.push(item);
        }
        if out.len() == 12 {
            break;
        }
    }
    out
}

/// Live channels that have a current program. A tuner-less server returns nothing.
pub fn load_on_now(client: &Client) -> Vec<Item> {
    client
        .live_channels(8)
        .unwrap_or_default()
        .into_iter()
        .filter(|channel| channel.current_program.is_some())
        .collect()
}

/// Recently played films and episodes, newest first. Loaded beside the first paint; a failure is
/// a missing rail, not a broken Home.
pub fn load_recently_played(client: &Client) -> Vec<Item> {
    client
        .items(&jellyfin_api::ItemQuery {
            include_types: vec!["Movie", "Episode"],
            recursive: true,
            played_only: true,
            sort_by: Some(jellyfin_api::SortBy::DatePlayed),
            descending: true,
            limit: 24,
            ..jellyfin_api::ItemQuery::default()
        })
        .map(|page| page.items)
        .unwrap_or_default()
}

/// Keep one card per series, newest first, and never repeat a Continue Watching entry. The
/// server returns every played episode, so this is the same merge rule as `merge_resume`.
pub fn merge_recently_played(items: Vec<Item>, resume: &[Item]) -> Vec<Item> {
    let resume_series: HashSet<&str> = resume
        .iter()
        .map(|item| item.series_id.as_deref().unwrap_or(item.id.as_str()))
        .collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let key = item.series_id.as_deref().unwrap_or(item.id.as_str());
        if resume_series.contains(key) || !seen.insert(key.to_string()) {
            continue;
        }
        out.push(item);
        if out.len() == 12 {
            break;
        }
    }
    out
}

/// One card per series, newest first, stale entries dropped, unfinished only.
pub fn merge_resume(items: Vec<Item>, now_days: i64) -> Vec<Item> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if item.user_data.as_ref().is_some_and(|u| !u.is_resumable()) {
            continue;
        }
        if let Some(days) = last_played_days(&item)
            && now_days.saturating_sub(days) > STALE_DAYS
        {
            continue;
        }
        let key = item.series_id.clone().unwrap_or_else(|| item.id.clone());
        if seen.insert(key) {
            out.push(item);
        }
    }
    out
}

/// The poster to show for a card: the series poster for an episode, the item's own otherwise.
/// The image a card should draw: the series poster for an episode, then the item's own
/// Primary, Thumb or Backdrop. Many films and collections have no Primary at all (a logo and a
/// 16:9 thumb or backdrop are common), and a Primary-only rule left those cards as a letter
/// forever. The kind travels with the id and tag so the cache key the view looks up and the
/// URL the worker fetches name the same image.
pub fn poster_source(item: &Item) -> Option<(&str, &str, ImageKind)> {
    if let (Some(series), Some(tag)) = (&item.series_id, &item.series_primary_image_tag) {
        return Some((series, tag, ImageKind::Primary));
    }
    for kind in [ImageKind::Primary, ImageKind::Thumb, ImageKind::Backdrop] {
        if let Some(tag) = item.image_tag(kind) {
            return Some((item.id.as_str(), tag, kind));
        }
    }
    None
}

/// The item's own still: Primary, Thumb, then Backdrop. Unlike [`poster_source`] it never
/// borrows the series poster, so an episode row shows the episode's own frame.
pub fn own_image_source(item: &Item) -> Option<(&str, &str, ImageKind)> {
    for kind in [ImageKind::Primary, ImageKind::Thumb, ImageKind::Backdrop] {
        if let Some(tag) = item.image_tag(kind) {
            return Some((item.id.as_str(), tag, kind));
        }
    }
    None
}

/// True when the server added the item in the last 30 days. The date is the server's own
/// `DateCreated`; no local guess from a file timestamp.
pub fn is_new(item: &Item) -> bool {
    let Some(created) = item.date_created.as_deref().and_then(days_from_iso_date) else {
        return false;
    };
    let now = rune::time::SystemTime::now()
        .duration_since(rune::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
        / 86_400;
    now.saturating_sub(created) <= 30
}

/// The line under a Continue Watching card: `S2E04 · 18 min left`, or the year for a film with
/// no runtime left.
pub fn resume_subtitle(item: &Item) -> String {
    let left = remaining(item).map(|minutes| format!("{minutes} min left"));
    match (item.episode_label(), left) {
        (Some(episode), Some(left)) => format!("{episode} · {left}"),
        (Some(episode), None) => episode,
        (None, Some(left)) => left,
        (None, None) => subtitle(item),
    }
}

/// Minutes left in the item, rounded up, when the server gives both a runtime and a position.
pub fn remaining(item: &Item) -> Option<i64> {
    let runtime = item.runtime_ms()?;
    let position = item.user_data.as_ref()?.position_ms()?;
    let left = runtime.saturating_sub(position);
    (left > 0).then(|| (left + 59_999) / 60_000)
}

/// The line under a card's title: `S2E04 · Overtime`, or the year for a film.
pub fn subtitle(item: &Item) -> String {
    // An unaired episode's most useful fact is when it airs, not its number.
    if let Some(date) = item.premiere_date.as_deref()
        && let Some(days) = days_from_iso_date(date)
        && days > now_days()
    {
        let day = pretty_date(date);
        return match item.episode_label() {
            Some(episode) => format!("Airs {day} · {episode}"),
            None => format!("Airs {day}"),
        };
    }
    if let Some(episode) = item.episode_label() {
        return format!("{episode} · {}", item.name);
    }
    item.production_year
        .map(|year| year.to_string())
        .unwrap_or_default()
}

/// `2026-11-20` -> `20 Nov`. The server's dates are ISO; the app adds no calendar crate.
pub fn pretty_date(date: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let Some(rest) = date.get(..10) else {
        return date.to_string();
    };
    let mut parts = rest.split('-');
    let (Some(_year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return rest.to_string();
    };
    let month = month
        .parse::<usize>()
        .ok()
        .and_then(|month| MONTHS.get(month.saturating_sub(1)))
        .copied()
        .unwrap_or("");
    format!("{} {month}", day.trim_start_matches('0'))
}

/// `0.0..=1.0` watched share for the progress bar; the server sends the percentage for resume
/// rows and we fall back to position / runtime when it does not.
pub fn progress(item: &Item) -> f32 {
    let Some(user) = &item.user_data else {
        return 0.0;
    };
    let percent = user
        .played_percentage
        .or_else(|| {
            let position = user.position_ms()? as f64;
            let runtime = item.runtime_ms()? as f64;
            (runtime > 0.0).then_some(position / runtime * 100.0)
        })
        .unwrap_or(0.0);
    (percent / 100.0).clamp(0.0, 1.0) as f32
}

/// Whether an item is finished. A series counts as watched when the server says nothing in it
/// is unplayed; an episode or film when it is marked played. This is what the check badge on a
/// card means, and it is the same rule Jellyfin's own clients use.
pub fn is_watched(item: &Item) -> bool {
    let Some(user) = &item.user_data else {
        return false;
    };
    user.played || (item.kind == "Series" && user.unplayed_item_count == Some(0))
}

/// Today as days since the Unix epoch, the unit the stale check compares in.
pub fn now_days() -> i64 {
    rune::time::SystemTime::now()
        .duration_since(rune::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64 / 86_400)
        .unwrap_or(0)
}

fn is_video_library(library: &LibraryView) -> bool {
    !matches!(
        library.collection_type.as_deref(),
        Some("music") | Some("livetv") | Some("playlists")
    )
}

fn last_played_days(item: &Item) -> Option<i64> {
    let date = item.user_data.as_ref()?.last_played_date.as_deref()?;
    days_from_iso_date(date)
}

/// The date part of Jellyfin's ISO 8601 `LastPlayedDate`, as days since the epoch. The server
/// sends UTC; time-of-day precision does not change a 60-day decision.
pub(crate) fn days_from_iso_date(date: &str) -> Option<i64> {
    let mut parts = date.get(..10)?.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's civil-date conversion; no calendar crate and no local-time ambiguity.
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

pub fn focused_hero_item<'a>(
    home: &'a HomeData,
    focused_key: Option<&str>,
    hidden: &std::collections::HashSet<String>,
) -> Option<&'a Item> {
    if let Some(key) = focused_key {
        if let Some(id) = key.strip_prefix("rail-continue-watching-")
            && let Some(item) = home
                .resume
                .iter()
                .find(|i| i.id == id && !hidden.contains(&i.id))
        {
            return Some(item);
        }
        if let Some(id) = key.strip_prefix("rail-next-up-")
            && let Some(item) = home.next_up.iter().find(|i| i.id == id)
        {
            return Some(item);
        }
        if let Some(id) = key.strip_prefix("rail-recent-played-")
            && let Some(item) = home.recently_played.iter().find(|i| i.id == id)
        {
            return Some(item);
        }
        if let Some(rest) = key.strip_prefix("rail-recent-")
            && let Some((_, id)) = rest.split_once('-')
            && let Some(item) = home
                .latest
                .iter()
                .flat_map(|r| r.items.iter())
                .find(|i| i.id == id)
        {
            return Some(item);
        }
    }
    home.resume.iter().find(|item| !hidden.contains(&item.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jellyfin_api::UserData;

    fn item(id: &str, series: Option<&str>, last_played: Option<&str>) -> Item {
        Item {
            id: id.into(),
            name: id.into(),
            series_id: series.map(Into::into),
            user_data: Some(UserData {
                playback_position_ticks: 10_000 * 60_000,
                last_played_date: last_played.map(Into::into),
                ..UserData::default()
            }),
            ..Item::default()
        }
    }

    const NOW: i64 = 20_000;

    #[test]
    fn watched_covers_a_played_item_and_a_series_with_nothing_left() {
        let mut played = item("e1", None, None);
        played.user_data = Some(UserData {
            played: true,
            ..UserData::default()
        });
        assert!(is_watched(&played));

        let mut finished_series = item("s1", None, None);
        finished_series.kind = "Series".into();
        finished_series.user_data = Some(UserData {
            unplayed_item_count: Some(0),
            ..UserData::default()
        });
        assert!(is_watched(&finished_series));

        let mut running = item("s2", None, None);
        running.kind = "Series".into();
        running.user_data = Some(UserData {
            unplayed_item_count: Some(3),
            ..UserData::default()
        });
        assert!(!is_watched(&running));
        assert!(!is_watched(&item("e2", None, None)));
    }

    #[test]
    fn a_series_watched_across_episodes_gets_one_card_newest_first() {
        let merged = merge_resume(
            vec![
                item("e3", Some("show"), Some("2026-11-01T20:00:00Z")),
                item("e2", Some("show"), Some("2026-10-30T20:00:00Z")),
                item("film", None, Some("2026-10-20T20:00:00Z")),
            ],
            NOW,
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "e3");
        assert_eq!(merged[1].id, "film");
    }

    #[test]
    fn a_resume_entry_untouched_for_more_than_sixty_days_is_hidden() {
        let stale = days_from_iso_date("2026-08-01").expect("a valid ISO date");
        let now = stale + STALE_DAYS + 1;
        assert!(merge_resume(vec![item("old", None, Some("2026-08-01"))], now).is_empty());
        assert_eq!(
            merge_resume(
                vec![item("edge", None, Some("2026-08-01"))],
                stale + STALE_DAYS
            )
            .len(),
            1
        );
    }

    #[test]
    fn an_unfinished_item_without_a_date_is_kept() {
        let merged = merge_resume(vec![item("new", None, None)], NOW);
        assert_eq!(merged.len(), 1);
    }

    #[test]
    fn a_finished_item_never_reaches_continue_watching() {
        let mut finished = item("done", None, Some("2026-11-01T20:00:00Z"));
        finished.user_data = Some(UserData {
            playback_position_ticks: 1,
            played: true,
            ..UserData::default()
        });
        assert!(merge_resume(vec![finished], NOW).is_empty());
    }

    #[test]
    fn recently_played_dedupes_by_series_and_excludes_continue_watching() {
        let mut resume_item = item("cw-e1", Some("show-a"), None);
        resume_item.series_id = Some("show-a".into());
        let latest = item("e2", Some("show-a"), None);
        let second = item("e3", Some("show-b"), None);
        let older = item("e4", Some("show-b"), None);
        let merged = merge_recently_played(
            vec![latest, second, older, item("film", None, None)],
            &[resume_item],
        );
        assert_eq!(
            merged
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["e3", "film"]
        );
    }

    #[test]
    fn a_resume_card_says_how_much_is_left() {
        let mut i = item("ep", None, None);
        i.run_time_ticks = Some(10_000 * 30 * 60_000);
        i.user_data
            .as_mut()
            .expect("the fixture has user data")
            .playback_position_ticks = 10_000 * 12 * 60_000;
        i.parent_index_number = Some(2);
        i.index_number = Some(4);
        assert_eq!(remaining(&i), Some(18));
        assert_eq!(resume_subtitle(&i), "S2E04 · 18 min left");
    }

    #[test]
    fn the_iso_date_parser_handles_the_epoch_and_leap_years() {
        assert_eq!(days_from_iso_date("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(days_from_iso_date("2024-02-29T12:00:00Z"), Some(19_782));
        assert_eq!(days_from_iso_date("not a date"), None);
    }

    #[test]
    fn episodes_prefer_the_series_poster_and_movies_fall_back_to_their_stills() {
        let mut episode = item("e1", Some("show"), None);
        episode.series_primary_image_tag = Some("series-tag".into());
        assert_eq!(
            poster_source(&episode),
            Some(("show", "series-tag", ImageKind::Primary))
        );

        let mut film = Item {
            id: "film".into(),
            image_tags: Some([("Primary".to_string(), "film-tag".to_string())].into()),
            ..Item::default()
        };
        assert_eq!(
            poster_source(&film),
            Some(("film", "film-tag", ImageKind::Primary))
        );
        // A film with no Primary still has a usable Thumb, then a Backdrop. The card draws it
        // instead of the letter placeholder; before this a Primary-only rule left it blank.
        film.image_tags = Some([("Thumb".to_string(), "thumb-tag".to_string())].into());
        assert_eq!(
            poster_source(&film),
            Some(("film", "thumb-tag", ImageKind::Thumb))
        );
        film.image_tags = None;
        film.backdrop_image_tags = Some(vec!["back-tag".into()]);
        assert_eq!(
            poster_source(&film),
            Some(("film", "back-tag", ImageKind::Backdrop))
        );
        film.backdrop_image_tags = None;
        assert_eq!(poster_source(&film), None);
    }

    #[test]
    fn progress_prefers_the_server_percentage_and_falls_back_to_position() {
        let mut i = item("ep", None, None);
        i.run_time_ticks = Some(10_000 * 120_000);
        i.user_data
            .as_mut()
            .expect("the fixture has user data")
            .played_percentage = Some(42.0);
        assert!((progress(&i) - 0.42).abs() < 1e-5);
        i.user_data
            .as_mut()
            .expect("the fixture has user data")
            .played_percentage = None;
        assert!((progress(&i) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn an_upcoming_date_reads_as_a_day_and_month() {
        assert_eq!(pretty_date("2026-12-04T00:00:00.0000000Z"), "4 Dec");
        assert_eq!(pretty_date("2026-01-09"), "9 Jan");
        // A malformed date is passed through rather than turned into an empty line.
        assert_eq!(pretty_date("soon"), "soon");
    }
}
