# Runefin — implemented features

Inventory of what the app does today, as of **2026-12-19** on `main`. This is the user-facing
list; the contract is [`design.md`](design.md), the evidence against other clients is
[`research/06-parity-audit-2026-11.md`](research/06-parity-audit-2026-11.md), the forward-looking
opportunity brief is [`research/07-feature-opportunities-2026-11.md`](research/07-feature-opportunities-2026-11.md),
and the operational notes are [`engineering.md`](engineering.md). If this file and the code disagree, the code
wins until both are fixed in the same change.

Status words:

- **Done** — shipped, covered by tests and exercised against the live server.
- **Partial** — shipped with a named limitation.
- **Blocked** — the server or the host cannot do it here.
- **Out of scope** — a deliberate product decision (one server, one window, no web view).

The product is a **single-server, single-window Jellyfin client**. It browses the server, plays
video in the same window through GStreamer, and reports playback back to Jellyfin. It is not a
web wrapper and does not embed a second render stack.

---

## 1. Connect and session

| Feature | What it does |
|---|---|
| Server probe | `GET /System/Info/Public`; shows the server name/version, rejects a too-old server, and normalises `host:port` to `http://`. |
| Password sign-in | `POST /Users/AuthenticateByName`; the token, user and server are stored in `~/.config/runefin/config.toml` with mode `0600`. |
| Quick Connect | Initiate, poll, then exchange the secret for a token (the token is only on the third call). |
| LAN discovery | UDP 7359 `who is JellyfinServer?`; replies are listed by name and fill the server field. Broadcast can be blocked by the network; the live probe is diagnostic. |
| Session persistence | Reopens signed in; refuses to render a stale fixture while signed out; sign-out clears the session. |
| Error states | Unreachable server, bad credentials, expired token and Quick Connect failure each have their own message; the connect form keeps what was typed. |

## 2. Shell, navigation and window

- Collapsible sidebar: Home, one entry per server library in server order, Watchlist, Live TV, Playlists,
  **Discover** (only when Seerr is configured), then Search, Remote and Settings; server name and
  connection state; user chip with sign-out.
- A **window title** that follows the screen (library name, film title, "Live TV") and the
  playing episode, so a task switcher and the media widget have something to show.
- One navigation stack of `(route, scroll offset, focused key)` for libraries and detail;
  **Esc** pops and restores both.
- Shared-element morph from a card's poster into the detail page, and back.
- Window content size and positive screen position are remembered on close and requested on the
  next launch; the compositor may ignore placement on Wayland.
- **Fullscreen**: `F11` anywhere, or the player's `Fullscreen` / `Windowed` chip. Borderless
  fullscreen through winit; remembered across hide/show; panels and overlays ignore it.
- **Two interface modes**: Desktop (default) and **Big screen**, chosen in Settings → Interface,
  by `--big-screen`, or by `RUNEFIN_UI=big` for one launch; the file's `ui_mode` is the default.
  Big screen keeps the 1280×720 design height (1.5× at 1080p, 3× at 4K), a 64 pt safe gutter,
  fullscreen on launch and initial focus on each screen's first item. It launches at 16:9 even
  when the desk window was 1280×800, so a compositor that keeps the window cannot letterbox the
  picture. A mode change takes effect at restart and the Settings row says so.
- **Remote reach** is tested: every screen (Home, library, detail, search, Live TV, Settings,
  Seerr explore/browse/requests, Seerr detail, person, remote), overlay (card menu, pre-play,
  pickers, interrupt cards, shortcut sheet, subtitle search, on-screen keyboard, shelf) and player
  layer is walked with the D-pad and every visible control must be reachable from the first focus.
  On a big screen the zones cover the whole page — a detail's collections,
  cast, extras and *More like this* below the episode list; the player's gear sheet and each
  panel. Back from a player panel returns to the gear row that opened it. Settings index chips
  put the selector in the section they jump to, and vertical moves glide the page.
- **Controller navigation** in both modes: D-pad/left stick moves, A activates, B goes back,
  LB/RB change focus group, Start opens the focused card's menu or the player's gear. The pad is
  read natively through `gilrs`; `RUNEFIN_GAMEPAD=0` disables it.
- **In-app on-screen keyboard** for a remote or pad: focusing a text field opens a bottom sheet
  with QWERTY, shift, digits/symbols, space, backspace, Enter, Next and Hide, plus a masked Show
  toggle for passwords. It edits the field directly, so the Steam overlay keyboard is not needed.
  Settings → Interface → On-screen keyboard chooses Auto (big screen), On demand (Menu/Start on a
  field) or Off. The sheet is a D-pad keyboard with row and lane navigation (Up/Down move
  between rows) and every key is named for screen readers.
- Keyboard shortcut sheet (`?`): search, playback, subtitles, live channels, volume, menus,
  fullscreen and navigation. Player actions can be remapped in Settings → Keyboard; a duplicate
  binding is refused.
- **Text size** in Settings scales every type token (85 %, 100 %, 115 %, 130 %) without
  changing poster or card geometry.
- Toast for short confirmations ("Added to the playlist", "Image subtitles ready") with its own
  timer; no modal dialog for a one-line answer.

## 3. Home

- Continue Watching, one card per series, newest first; entries untouched for 60 days are
  hidden and finished items are dropped.
- **Continue Watching paints first**: `/UserItems/Resume` is its own request, so the screen
  holds real content ~150 ms after a cold launch instead of waiting for the library list and one
  Recently Added query per library (~300 ms more). The remaining rails append as they arrive.
- **Next Up** streamed beside the first paint, so a slow answer never delays Home.
- One **Recently Added** rail for every video library, then **Recently Played**. A **Coming up**
  rail follows Next Up: the server's air-date lookahead (`/Shows/Upcoming`), one card per series,
  labelled `Airs 4 Dec · S2E06`. That rail is deduplicated by series and never repeats a
  Continue Watching card. Home has no rail cap; it scrolls.
- **See all** on Continue Watching, Next Up and Recently Played opens a full grid; a Continue
  Watching card has a hover **Remove** action with Undo.
- Collections rail so box sets are reachable without opening a library.
- **Compact Home hero** (Settings → Interface, off by default): one 180 pt card above Continue
  Watching with the first visible entry's own backdrop, `S2E04 · Overtime · 12 min left`, and
  Resume / Details. It takes the first focus while it is on, Up from any rail reaches it, and it
  skips hidden or empty entries rather than borrowing another title's art.
- Full-bleed ambient backdrop, item logo when the server has one, otherwise the title.
- Poster art is fetched for **every card in a rail** when Home loads, not just the first
  screenful; rails never uncover empty boxes until a click.
- **Instant Home**: the rails the reader last saw are kept on disk
  (`~/.cache/runefin/home-<user>.json`, a day at most) and painted with the first frame, then
  replaced by the server's answer. On this server the first home request takes 350–580 ms, so the
  cached paint is what a launch shows instead of a skeleton; sign-out deletes it.
- Skeleton, empty, error and loading states with matching final geometry.
- Every text label that sits on artwork carries a soft shadow, so a bright backdrop never
  swallows the words.

## 4. Libraries

- Virtualized grid or list; only the visible rows are built, so a 20 000-item library stays
  under the frame budget.
- 100 items per fetch, one page prefetched; the wheel/trackpad scrolls vertically and reopening
  a library restores the previous offset.
- Sort by Name, Added or Rating on the toolbar, with ascending/descending direction; the Filters
  sheet adds Played, Release date, Runtime, Play count and Random.
- Filters: All / Unwatched / Favourites; a Genre menu; an A–Z letter rail when sorted by name.
- The Filters sheet adds year, minimum rating, audio/subtitle language, has-subtitles, 4K,
  missing, unaired, **studio**, **tag**, and **Continuing/Ended** for series; the button counts
  the active ones. It is a bounded panel with its own Done control and two chip rows, so the last
  control is never cut by the grid. An empty library hides Select and Grid/List.
- Every active filter is a removable chip above the grid, with **Clear all**.
- Optional **hover preview** (Settings → Interface, off by default): after 1.1 s on a poster,
  its silent trickplay frames cycle with a `PREVIEW` timestamp. No audio and no player; a title
  without trickplay simply does not preview.
- Header summary from exact server counts: `60 items · 11 unwatched · 2 missing · 4 d 23 h`
  (runtime only when every item is loaded).
- **Attention** chip and panel when the library has missing or unaired items, with both counts;
  one click applies that filter (also in the Filters sheet).
- **↑ Top** pill past 720 points of scroll, and a sticky letter band that names the first
  visible row while a name-sorted grid or list scrolls.
- On a TV, moving between sections glides the page to the new row instead of jumping.
- Grid/list toggle; card shows poster, watched badge and resume progress, capability badges
  (4K/HDR/CC/5.1/Atmos/VERS/NEW) and an `EXTRA` badge when the item has special features
  (`SpecialFeatureCount`).
- Quick play puck on hover; it does **not** navigate. Right-click or **Menu / ⇧F10** opens the
  item menu (watch state, favourite, resume removal, add to playlist/collection, Play on…).
- Playlist editing: remove entries, move them up/down, or drag a poster to move it by whole rows.
- Collections open as a library; a box-set detail page lists its members and can sort them by
  server order, name, year or runtime. Items can be added to an existing collection from a card,
  the detail page or the bulk bar.
- Server-side shuffle and Play all for a library, season, collection or TV shuffle.
- Empty, loading and error states.

## 5. Search

- **Ctrl+K** searches the whole server; **Ctrl+F** searches the open library and shows its scope
  as a removable chip.
- 150 ms debounce, minimum two characters, every keystroke cancels the in-flight request.
- Results grouped Movies · Shows · Episodes · People, six each; **See all** expands a group into
  a grid in place and **Show less** collapses it.
- Idle suggestions/recents, empty and error states.
- A person result opens their filmography.

## 6. Detail, person and collections

- Full-bleed backdrop with a two-axis scrim; server `Logo` wordmark or the title, with the
  readable-text shadow.
- One metadata line, then IMDb / TMDb / Rotten Tomatoes scores (see §10).
- Technical line from `MediaSources` with a **Details** disclosure (codec, resolution, range,
  container, size).
- Primary action (**Play** / **Resume 42:13**), **Start over**, **Trailer**, **Favorite**,
  **Watched**, **Playlist**, **Collection**.
- Overview clamped/expandable.
- Series: season chips, episode rows, Play season / Shuffle, next-up episode with
  its own resume action.
- Extras rail grouped by server `ExtraType` (behind the scenes, deleted scenes, interviews, …); an extra plays in-app without reporting and outside the queue.
- Cast and crew rail with portraits; a cast card opens the person page. On TV the focused
  portrait takes a circular ring, not a wash over the name and role.
- **More like this**: the server's `/Items/{id}/Similar` rail, loaded beside the page so a slow
  recommendation answer never delays the hero.
- Playlist picker and a **New playlist** prompt that starts with the current item.
- Availability aware: a missing stream disables playback with a reason.
- Back restores the card, the library offset and the detail page's own nested state.
- Person page: portrait, name, credit count, **Known for** (only when there are more than five
  library titles) and **More in your library**, so an actor is a browse path without seeing the
  same five cards twice.

## 7. Playlists

- Sidebar section listing the server's playlists, in server order.
- Ordered grid with its own endpoint; Play all / Shuffle from the playlist page.
- Create a playlist with the current item; add an item from a card menu or a detail page.
- Drag a poster or use the up/down controls to reorder; remove entries.
- Live create/add/move/read/remove/delete was exercised against the server.

## 8. In-app player

The player is a GStreamer pipeline in the same window, not an embedded browser and not a
separate window. `scripts/check.sh` builds it; the player's contract is
[`design-player.md`](design-player.md).

### Video path

- **Zero-copy DMA-BUF** on Linux: a custom `BaseSink` imports the decoder's `P010`/`NV12`/`BGRA`
  frames into Rune's Vulkan device. Tested at 4K HEVC HDR10 on AMD RADV/VCN: 256 ms to first
  frame, 24 fps, 232 MB RSS.
- **HDR output (scRGB)** when the surface offers `Rgba16Float` + `ExtendedSrgbLinear`: the whole
  frame composites in linear light, UI white sits at the compositor's 203 cd/m² reference (scRGB
  ×203/80), and PQ keeps its absolute luminance up to 10,000 cd/m²; HLG uses the BT.2100 OOTF at
  a 1,000 cd/m² nominal peak. The compositor owns tone mapping and gamut; the app sends no
  static HDR10 metadata. **Settings → Playback → HDR output: Auto / Off**, switched at runtime,
  with the actual result shown under the row. A surface without an extended-range colour space
  stays SDR.
- **HDR tone mapping** when the surface is SDR: PQ/HLG Reinhard into the 8-bit window, calibrated
  so reference white lands at 0.8 and 1,000/4,000-nit highlights at 0.976/0.994.
- **CPU NV12 fallback** when VA-API or DMA-BUF negotiation fails; it copies frames through
  system memory and plays SDR reliably.
- **mpv fallback** if the in-app pipeline cannot produce a frame; the same start/progress/stop
  reporting runs.
- **Tizen native TV** uses the shared screens and player API with AVPlay: the TV hardware-decodes
  and presents 4K HEVC/HDR while Rune draws the transparent OSD over the video plane; see §16.
- Direct play of the containers GStreamer supports (MKV/MP4/AVI, HEVC/H.264/AV1, 10-bit).
  Playback reporting is three calls with the right payloads: start, progress, stop (the stop
  payload carries the final position and no pause/seek fields).

### Timeline and OSD

- Minimal OSD that fades after idle and returns on pointer move or key: Back and Fullscreen in
  the top bar, three centred controls (back, play/pause, forward) and one timeline row with the
  clock, queue position, volume, mute and a settings sheet. Every other control is a row in that
  sheet, showing its current value; `Esc` closes a panel, then the sheet, then stops.
- Segment bands for intro/recap/credits/preview, with a time-range label, click-to-seek,
  **Ask / Always / Never** skipping and Undo. Ask shows a small bottom-right skip pill five
  seconds early, labelled by the segment kind (intro, credits, recap, preview);
  Always waits for the segment to start. Timeline with chapter ticks; hover shows a **240×135 trickplay preview** in a 300 pt panel
  with the chapter name and timestamp. Without server trickplay the same panel shows the time
  and says “No preview for this video” rather than a fake still.
- Resume starts 0/5/10/15 s before the server position (setting), and the worker confirms the
  seek before the session begins (a direct play seeks and waits; a transcode URL without
  `StartTimeTicks` is seeked too; a failed seek starts at zero truthfully). A local checkpoint under
  `~/.cache/runefin/positions.json` covers a crash; when it is newer than the server's, the app
  offers "This device / Server" instead of silently choosing.
- **Skip intro / credits from the server**: a play start asks `/MediaSegments/{itemId}`; an Intro
  segment offers "Skip intro" five seconds early (Ask) or skips itself (Always), and the `S` key
  takes it. The data comes from a server-side segment provider (the Intro Skipper plugin — not in
  the official catalogue, added through its own plugin repository); with none installed the list
  is empty and nothing is offered.
- **Still watching?** pauses a long run after N episodes or minutes with a quiet Continue/Stop
  card and a 60 s countdown; a **Sleep timer** offers 10/20/30/45/60 minutes or end of episode and
  fades the last 20 s.
- Multiple media sources appear as a **Version** row on detail; the chosen source is used for
  playback and remembered for the session.
- **Watchlist** in the sidebar: the server favourite flag as one cross-library page, written by
  the same card/detail toggle.
- Search **hints** from `/Search/Hints` under the field: people, genres and studios the result
  rails do not show as rows; a chip fills the query.
- Playlist **Undo** for an added item, a removed entry and a move; the page updates before the
  server answers.
- **Like / Dislike** on the detail page and card menu (`UserItems/{id}/Rating`).
- Library **Filters** sheet: both facets, Name/Added/Rating/Played/Release/Runtime/Plays/Random,
  direction, genre chips, year, minimum rating, audio/subtitle language, “has subtitles” and
  “4K only”;
  **Select** for multi-select with Mark watched; **4K/HDR/CC/5.1/Atmos/VERS/NEW** text badges
  from the streams and `DateCreated`.
- **Playback negotiation**: `POST /Items/{id}/PlaybackInfo` with a device profile; direct play is
  the default, a bitrate cap or unsupported stream uses DirectStream/Transcode, and reports carry
  the method and server `PlaySessionId`. The native profile allows 4K HEVC/HDR and Dolby Vision
  files with an HDR10/SDR/HLG base layer, VC-1 and PCM, up to 1 Gbps, and leaves image subtitles
  to local extraction; plain `DOVI` without a compatible base layer still transcodes. The Why?
  line reports the server's `TranscodeReasons`. Live-verified on the home server: direct play
  stays direct, a 2 Mbps cap returns HLS, and the app decodes and seeks the transcode.
- **Quality menu** in the player's settings sheet (Auto, Original, 20/12/8/4/2 Mbps) with an explicit method label
  and a Why? line; changing it renegotiates at the current position. The chosen quality persists
  per item and as the last global choice.
- **Pre-playback** names the decision and reason, and lets the quality be changed before play.
- **Frame step** with `,` / `.`, **A–B loop** with a coloured range on the timeline, and a
  **Go to** time panel accepting `mm:ss` or `h:mm:ss`, both reached from the settings sheet.
- **Frame screenshot is not exposed yet**: the DMA-BUF sink keeps frames on the GPU and has no
  CPU readback; capturing one needs a tee/readback branch in the player, not a UI action.
- Library **type-ahead** search (debounced), the header count now says how many filters are
  active, and empty-state copy still explains the active filter.
- **Light theme and high contrast**, a system tray icon with play/pause/next/stop, and a compact
  Home hero option.
- **Guide window** switches between 3 hours and a full day; channel favourites filter both.
- **Copy link** on the item menu, and **MPRIS shuffle/loop** properties now have real
  setters (loop maps to the A–B range).
- **Live channel favourites** filter the list and the guide; the set persists in the config.
- **One window per app**: a second launch hands its place to the running one and brings it forward
  (Rune's own instance claim, a socket in the runtime folder), so clicking the icon again never
  starts a second player. Headless renders never claim, so two snapshots can run at once.
- **Crash-safe navigation**: the last library or detail page is remembered in the config and
  reopened after the first Home load with a short “Returned to where you left off.” toast.
- **Local watch history and stats**: one JSONL line per finished or stopped session with at
  least 30 s played, including partial plays, under
  `~/.cache/runefin/history.jsonl`; Settings shows sessions, minutes and the last five, with a
  clear action and a Letterboxd CSV export. No server call and no database.
- **Saved views**: name the current sort/filters and re-apply them later; local config.
- **Bulk playlist adds**: a multi-select can go straight into the playlist picker.
- **Collection management**: create a collection from a multi-select, add items to an existing
  collection from a card, detail page or bulk bar, remove a member, and sort a collection by
  server order, name, year or runtime without rewriting the server's order.
- **Playlist reorder**: Edit on a playlist page exposes a drag handle on each poster as well as
  the up/down controls; a drop moves the entry by whole rows.
- **Covers are blocked on the home server**: Jellyfin's
  `POST /Items/{id}/Images/Primary` answers 500 for JPEG, PNG, raw and multipart uploads on this
  server, so collection/playlist cover actions are not exposed. No upload path ships until the
  server accepts one.
- Narrow windows get two library columns instead of clipping a third, the detail hero stacks its
  poster above the text, and the filter sheet scrolls instead of running past the window.
- **Images fetch in parallel** (four workers, high before low), library columns follow the window
  width up to twelve, and capability badges cap at three plus a `+N` count.
- **Richer list view**: year, rating, runtime, date added, play count, file size and 4K/HDR/CC
  facts on one row; a resume bar appears only when the item has one.
- **Detail metadata** adds original title, release date, series status, studio, tags and the
  server's tagline when it sends them; episode rows show their air date, and the season header can mark the whole
  season watched.
- **Recently Added** for every video library, and **Part of …** collection links on detail.
- **Not interested / Why this?** on a Home card hides it locally (persisted, with Undo) or names
  the rail's actual reason.
- **Queue 2.0**: Play next, Add to queue, reorder up/down, remove, and **Save as playlist** from the queue panel.
- Resting timeline is a 4 pt rule; under the pointer it doubles to 8 pt, brightens the unplayed
  track and grows a white knob. Drag to scrub; the preview follows the pointer.
- **Hold the seek target** after a flushing seek until the player's clock reaches it (or four
  seconds), so the bar no longer snaps back to the old second.
- **Fast TV scrubbing**: rapid seeks coalesce to the latest target over a 70 ms window, serialize
  on AVPlay's seek-completed callback, and pause/resume around a playing seek, so a scrub burst
  no longer queues a full AVPlay seek per key or trips the seek-failed error (on the S90C a
  playing seek dropped from ~745–933 ms to ~234 ms).
- Chapter list with server stills, names, start times and the current chapter marked; clicking
  a row seeks and keeps the list open.
- Skip intro / credits / recap when the server publishes segments.
- Play/pause, ±10 s, volume, mute, pitch-corrected playback speed (0.5×–2×), Fit/Fill,
  previous/next episode.
- **End-of-episode card** in the last 30 seconds: the episode shrinks to a corner over a
  dimmed next still, with runtime, overview, a countdown pill beside Play now, a shrinking
  accent rail and Watch credits / Dismiss; the card takes focus. Auto-roll at EOS unless
  dismissed. A run's queue is shown by a
  `3 of 12` chip that opens the queue panel.
- Buffering percentage; it wakes above the OSD and never flashes on a healthy start.
- Diagnostics overlay: sink path, codec/resolution/range, active audio/subtitle, speed, position,
  frame count, cache/queue counts, server and last error.
- Idle/sleep inhibitor while playing; volume is remembered.
- Mini player while browsing: poster, title, elapsed/remaining, play/pause, stop and reopen.
- **MPRIS2** (see §12).

### Audio and text

- Audio track menu from `MediaSources`, selected by playbin's own `current-audio`; a preferred
  language applies once, manual choices are never overridden.
- **HDMI audio passthrough** (Settings → Playback, off by default): AC3/EAC3/DTS/TrueHD stay
  compressed for a receiver instead of being decoded to PCM. The app's filter chain (downmix,
  delay, sound modes) is bypassed by design and volume is controlled by the receiver; a
  passthrough start that cannot open the output is retried once as decoded audio. The server's
  video transcode profile offers 5.1 (six channels) for decoded playback too.
- Text subtitles: SRT, VTT and ASS, with inline bold/italic/colour, `<font color>`, VTT colour
  classes, `{\anN}` alignment and `\pos`.
- Full appearance: Sans/Serif/Mono, six colours, Off/Thin/Thick outline (glyph runs, not a
  rectangle), Normal/Bold/Italic, Bottom/Middle/Top, text opacity and plate opacity.
- Delay (±100 ms) and size (±10%); default keys `c` cycles tracks, `[`/`]` delay, `-`/`=` size
  (`c` can be remapped in Settings → Keyboard).
- **Loudness normalisation** (Settings → Playback, off by default): each film is measured once
  from three windows of its own audio and played at a common level, on top of the reader's volume.
  The gain is cached per item and clamped to ±12 dB; a film with an unusually quiet mix plays as
  loud as the clamp allows.
- **PGS and VobSub** bitmap subtitles extracted with ffmpeg into the subtitle cache and decoded
  with `libbitsub-core`; **DVB** is transcoded by ffmpeg to DVD subtitle packets and read by
  the same parser. All are normal selectable rows.
- Online subtitle search and download into the player, then selection.
- **Sync to audio**: the panel's row listens to four minutes of the film's own sound (a private
  audio-only pipeline on the direct stream), finds where the dialogue sits in the speech band and
  moves the cues to match, then sets the delay and says what it applied. It tries a second window
  when the first is unclear, and reports "No clear match" rather than guess when two windows
  disagree or neither has enough speech; bitmap tracks and live TV are not offered it.
- Server-hosted trailers play in-app; YouTube trailers download once through optional `yt-dlp`
  into `~/.cache/runefin/trailers` and play in-app with reporting disabled. Without `yt-dlp`
  the action opens the browser.

## 9. Live TV

- Channel list (`/LiveTv/Channels`) with the current program and the next one when the guide
  has it. A **Last: <channel>** chip reopens the channel tuned last on this device; the id is
  kept in the config across restarts.
- Guide mode: 15-minute slices over three hours, one row per channel, Now/+30m markers, the
  current program tinted; clicking a row tunes it.
- `/LiveStreams/Open` and `/LiveStreams/Close` on every path; the tuner is closed before the
  next channel opens.
- In the player: LIVE marker, program name, no seek/remaining, `PgUp`/`PgDn` and the OSD's
  `⏮ CH`/`CH ⏭` zapping, wrapping at the ends.
- Recordings: the `/LiveTv/Recordings` endpoint is not called yet, so the client does not list
  them; the guide and channel list are the Live TV surfaces.
- **Program reminders**: the bell beside a channel's next program stores a local reminder and
  shows an in-app toast when it starts; Settings can add a desktop notification through
  `notify-send`. No server timer is involved.
- **Recording timers are blocked** by this Xtream provider (HTTP 500 on `/LiveTv/Timers`).

## 10. Scores and metadata

- TMDb is Jellyfin's `CommunityRating`; Rotten Tomatoes is `CriticRating`. Both come with the
  item.
- IMDb is not in Jellyfin's schema: the first page with an IMDb id downloads IMDb's public
  `title.ratings.tsv.gz` once, builds a 10 MB local index under `~/.cache/runefin` and answers
  with a binary search. It is reused for 30 days. An optional OMDb key in Settings is the
  fallback when that download fails.
- Missing scores leave a compact link/empty badge rather than a zero.

## 11. Accessibility

- Every window and overlay is published to the desktop's accessibility API (AT-SPI on Linux,
  through Rune's `accessibility` feature): roles, names, values, focus, checked/expanded states and
  scroll viewports, built from the elements the app already draws.
- Icon-only controls carry a label ("Expand sidebar", "Video", "Close player settings"). The
  timeline reports as a slider with "12:34 of 48:00" and a numeric range, and so does the volume
  slider; the end-of-episode card is announced once through a polite live region.
- Reduced motion, text size 85–130 %, high contrast, remappable keys, audio-description and SDH
  badges, and text-only capability badges are the non-screen-reader half of the story. On the big
  screen, settings switches (56×32), selects and steppers scale with the gear sheet; see
  `docs/accessibility.md`.

## 12. Desktop integration

- **Fullscreen** from `F11` or the OSD chip (§2).
- **Quit anywhere**: a Settings → Account row, a tray **Quit**, and SIGTERM/SIGINT (Steam's
  "Exit game", a logoff, Ctrl+C) all run the same shutdown: preferences saved, playback stopped
  and reported, the idle inhibitor released. A second launch brings the running window forward.
- **One-command Steam tile** (`scripts/steam-install.py`): on a SteamOS host it installs the
  Flatpak if needed, writes the LD_PRELOAD-safe wrapper and host launcher, adds one **Runefin**
  entry to the running Steam client, reads the appid back and installs portrait/header/hero/logo
  art. `--dry-run`, `--no-install`, `--no-steam` and `--uninstall` are supported. It is host-side
  because Flatpak has no post-install hook and cannot write Steam's shortcut database.
- **Optional Decky QAM companion** (`--decky`): if Decky Loader is already installed, the
  installer copies a small plugin that adds Open/Show, MPRIS transport, Quit to Steam and an
  **Add to Media collection** action to the Quick Access Menu. It has no root flag, no route
  patches, and is not a dependency; it never installs Decky and makes no HDR claim. Experimental;
  see `packaging/decky/runefin/README.md`.
- **A stable app id** (`io.github.lifk.Runefin`) for the launcher, the window icon and the media
  widget. The Flatpak grants the tray's StatusNotifierWatcher name and logind on the system bus,
  so the tray and the idle inhibitor actually work inside the sandbox; where `systemd-inhibit` is
  missing, an `org.freedesktop.login1.Inhibit` call through D-Bus takes its place.
- **Tray icon**: play/pause, next, previous, stop, **Show Runefin** and **Quit**; clicking the
  icon raises the window.
- **`runefin://` links**: `item/<id>` opens an item and `play/<id>` starts it (or opens its page
  when it is a series or folder). The scheme is registered by the exported desktop entry, a
  second launch is handed to the running instance, and a link that arrives before sign-in waits
  instead of being dropped. A link while a film plays is refused with a visible message.
- **MPRIS2** on the session bus: identity, PlaybackStatus, title/series/album, length,
  position, volume, rate, seek, next/previous, and the root `Fullscreen`, `Quit` and `Raise`
  actions. The desktop-entry id matches the installed `io.github.lifk.Runefin.desktop`.
  Commands from the desktop are queued and applied on the UI thread; the art URL is the cached
  poster's `file://` path, never a token-bearing server URL.
- The service runs only with a session bus; headless renders and a bare TTY simply have no
  MPRIS. MPRIS changes are read on demand rather than pushed as `PropertiesChanged`.
- Keyboard-first and mouse-first both work: one focus ring, roving focus, Tab between regions,
  Esc back, spatial arrows in grids.
- **Flatpak for SteamOS**: the package installs without root, exports Desktop and Big Screen
  entries, exposes `/dev/input` for the native pad, and uses the Freedesktop 26.08 GStreamer/
  VA-API stack. On a Steam Machine the config lives at
  `~/.var/app/io.github.lifk.Runefin/config/runefin/config.toml`.
- **Three SteamOS modes**: `steam-install.py --three-modes` adds one user-level dispatcher and
  one SDDM drop-in. **Desktop** is stock Plasma with no Runefin; **Gaming** is stock Steam; **Media**
  is KWin with Runefin fullscreen and no Plasma. From Media, Settings → **SteamOS modes** switches
  to Desktop or Gaming; the desktop entries and the Steam tile switch back. `runefin-mode status`,
  `repair` and `restore` are the support commands. The Media supervisor restarts after a crash and
  falls back to Desktop after three failures, so a bad session is never a black screen.

## 13. Configuration and storage

- `~/.config/runefin/config.toml` (0600): server, token, user, device id, subtitle/audio
  preferences, text size, player shortcuts, desktop-notification opt-in, live reminders,
  optional Seerr URL/key/user id, volume, window geometry.
- `~/.cache/runefin/images`: poster/backdrop cache, keyed by the server's immutable image tag.
- `~/.cache/runefin/subtitles`: extracted PGS/VobSub/DVB tracks.
- `~/.cache/runefin/trailers`: downloaded YouTube trailers.
- `~/.cache/runefin/imdb-ratings.bin`: IMDb index.
- Settings: Playback, Subtitles & audio and Keyboard cards, plus metadata, storage, history and
  account. Includes settings search, reset, export, text size (85–130 %), remappable player
  shortcuts, desktop-notification opt-in, OMDb fallback key, clear poster cache, remote control
  shortcut and sign-out. A **Requests (Seerr)** card holds the optional companion's address,
  masked admin key, user id, Test and Clear; S0 probes the connection only.
- Audio delay (±100 ms, 25 ms steps, applied with `identity ts-offset`); pitch-corrected speed;
  optional downmix; Dialogue boost and Night mode (`audiodynamic`).
- Theme songs play beside detail; a muted theme video can sit behind the hero. Both are off by
  default, stop on navigation or playback, and reduced motion refuses the video.
- Pre-playback sheet names version, container, codecs, HDR, subtitle count, size and the
  direct-play decision; the Version row and chevron choose a source before it starts.
- A newer local checkpoint after a crash offers "This device / Server" instead of silently
  choosing; "Continue on…" sends the current position to another session and stops locally only
  after the server accepts.

## 14. Requests and discovery (Seerr)

The optional Seerr/Jellyseerr companion is a second service, not a second media server. Settings
holds the address, the masked admin key and an optional user id; **Test** proves `/status` and
`/auth/me`.

- Sidebar **Discover** appears only when a URL and key are configured.
- **Discover** has two modes. **Explore** shows trending, films and series rows; **Browse** is a
  filtered grid: films or series, a genre, a studio (films) or network (series), a decade, and
  Popular / Top rated / Newest, with **Load more**. Genres come from `/genres/{movie,tv}`; the
  studio and network chips are a curated TMDB-id list. Search with the standard debounce sits
  above both, and a card opens the Seerr detail.
- **Request**: a film one click; a series season picker (All or individual; specials hidden when
  the server disables them). Duplicate, quota and permission answers come from Seerr's own
  message.
- **Requests**: **Active** (pending + processing + partial) by default, with an **All** chip.
  Titles and posters come from a cached `/movie` or `/tv` summary because `/request` has neither.
  Progress is byte-accurate when Radarr/Sonarr sync is on; a completed pack is counted once by
  `downloadId`; without queue rows the row says `Waiting for a download`.
- A request whose title is on the server opens the Jellyfin detail even when Seerr still calls it
  Processing: the app resolves the Jellyfin id by TMDB id (title search + `ProviderIds.Tmdb`) when
  Seerr has not linked it, so a partially downloaded series has a watch button. A partial series
  also offers **Request missing seasons**. A Jellyfin series offers the same from its TMDb id.
- The Seerr detail adds genres, a tagline and a **Cast** rail. A face opens the person page.
- **The main search covers both catalogues**: the same query also goes to Seerr, and an **On
  Seerr** section follows the library results with availability chips; a card opens the Seerr
  detail. A scoped `Ctrl+F` search still sends the unscoped query to Seerr, because the scope is a
  Jellyfin library.
- **Person pages join both catalogues.** The library titles come from the server's `personIds`
  credits; the same person's TMDB credits come from Seerr, minus anything already on the server,
  newest first. The header carries the biography, birthday and place of birth. A person opened
  from a Seerr cast is matched to the server's person by TMDB id (name search, then
  `ProviderIds.Tmdb`), so the library section appears there too.
- Polling is 5 s and only while the Requests tab is visible; leaving stops it. No background
  poll, no web view, and no async runtime on the Seerr path (the MPRIS service has its own small tokio runtime).

## 15. Limits and deliberate non-features

| Limit | Why |
|---|---|
| **HDR10 static metadata** | HDR output is scRGB (`Rgba16Float + ExtendedSrgbLinear`): the app sends absolute linear light and the compositor tone maps and gamut maps it. wgpu 30 sets no `MaxCLL`/`MaxFALL` or mastering-display metadata, so a TV that only badges PQ-tagged streams may show no HDR badge even though the panel receives extended-range light. PQ/BT.2020 output with metadata is a later present-pass milestone. HDR in SteamOS Gaming Mode is not available to a non-Steam Wayland client at all; use Desktop Mode. |
| **Audio passthrough** | Compressed AC3/EAC3/DTS/TrueHD reaches the output only when the sink and receiver accept it (HDMI). It bypasses the app's DSP and volume; a receiver that refuses it falls back to decoded audio. |
| **NVIDIA zero-copy** | The DMA-BUF path is tuned and tested on AMD RADV/VCN. NVIDIA would need `nvidia-vaapi-driver` or an NVDEC branch; without it the player falls back to CPU (SDR) and HDR can look wrong. |
| **DVB live proof** | No DVB track exists on this server. The path was validated with a DVB MPEG-TS generated from an on-server DVD track (720×480 bitmap). |
| **MPRIS signals** | Properties and commands work; no `PropertiesChanged` push, so a client that caches without polling refreshes when it next asks. |
| **Recording timers** | The Xtream provider answers HTTP 500. |
| **Image covers** | Jellyfin's `POST /Items/{id}/Images/Primary` answers 500 for JPEG, PNG, raw and multipart uploads on the home server. Collection/playlist cover actions are not exposed until it accepts an upload. |
| **Frame screenshot** | The DMA-BUF sink keeps the decoded frame on the GPU and exposes no CPU readback. A screenshot needs a tee/readback branch in the player, so there is no UI action yet. |
| **Trakt scrobbling** | Needs an account and OAuth credentials; the local watch history and Letterboxd CSV export work without them. |
| **Desktop notifications** | Only live program reminders use `notify-send`. Next-episode, download and error notifications are not implemented. |
| **Music, photos, books** | Music, photo, book and audiobook libraries are skipped in the sidebar rather than opened into a grid that cannot play them; the product is video. |
| **SyncPlay** | Needs a WebSocket client; the design excludes that dependency. |
| **Downloads/offline** | The Settings-chosen storage path, download queue/budget, resumable originals, capped progressive MP4s and off-server playback ship. Automatic keep-what-you-watch, next-3-episodes, offline browsing of Home/Library/Detail and report flushing are not built yet. |
| **Seerr companion** | Optional. Without a URL/key the app is unchanged. Progress needs **Sync Enabled** on Seerr's Radarr/Sonarr entries; 4K requests, Seerr administration, issues and deletion are out of scope. |
| **Multi-server aggregation** | Product is one server, one window. |

---

## 16. Tizen native TV target

- **Native target (2026-12-18/19):** an ElmSharp .NET shell hosts the shared Runefin UI as a Rust
  `cdylib` through Rune's embedded Wayland host and a direct first-party EGL/GLES backend. First
  device is the armv7 S90C (Tizen 9, Mali-G51); aarch64 is the second build. The Tizen 9 `.wgt`
  browser build remains the fallback for older TVs.
- **Playback:** AVPlay owns the TV video plane below the transparent Rune OSD. The native device
  profile direct-plays 4K HEVC/HDR and Dolby Vision files with HDR10/SDR/HLG base layers (plain
  `DOVI` still transcodes), declares image subtitles `External`, allows up to 1 Gbps, adds
  VC-1/PCM/MOV/M2TS/MPEG-TS and `mov_text`/VTT, and surfaces server `TranscodeReasons` in the
  Why? line. Verified matrix: 409 DirectPlay / 5 Transcode across 414 sampled films.
- **TV UI:** Tizen-focused screens use Reduce Transparency, solid panels/pills/nav/toast, flat
  scrims/text shadows, inset 2 pt focus edges on rounded posters, matching rounded missing-art
  placeholders/progress pills and inset cast rings, with a hidden-OSD D-pad fall-through for
  immediate scrub. Warm detail D-pad frames measure median 13.73 ms / p95 14.57 ms / max 26.78 ms
  on the final pin; P7 polish runs measure 13.33–14.55 ms median.
- **Limits:** image-subtitle extraction for PGS/VobSub on Tizen still needs AVPlay/on-device
  support; desktop-only mpv handoff/MPRIS/gamepad/media seams are not implemented on Tizen.
  Remaining TV frame spikes (cold launch, first OSD reveal, surface reattach, residual detail
  first-reveal p95) and the no-screenshot verification method are listed in
  `docs/design-tizen-native.md` §11 and `docs/research/41-tizen-native-learnings-2026-12-19.md`.

---

## Controls

| Key | Action |
|---|---|
| `?` | Shortcut sheet |
| `Ctrl+K` / `Ctrl+F` | Search the server / search this library |
| `Esc` | Back, close a panel, stop playback |
| `Space` | Play/pause |
| `←` / `→` | Seek 10 s |
| `↑` / `↓` | Volume |
| `M` | Mute (remappable) |
| `C` | Cycle subtitle tracks (remappable) |
| `S` | Skip intro/credits (remappable) |
| `[` / `]` | Subtitle delay |
| `-` / `=` | Subtitle size |
| `>` / `<` | Playback speed |
| `N` / `P` | Next/previous episode (remappable) |
| `PgUp` / `PgDn` | Live channel up/down |
| `F` | Fit/fill (remappable) |
| `F11` | Fullscreen (remappable) |
| `Menu` / `⇧F10` | Poster item menu |

Controller (standard gamepad): D-pad/left stick = arrows; A = Space; B/Select = Esc;
LB/RB = Shift+Tab/Tab; Start = Menu. Text entry uses Runefin's in-app keyboard on a big screen;
the Steam overlay keyboard and the desktop keyboard remain fallbacks. Quick Connect still avoids
typing entirely. HDMI-CEC TV remotes arrive as keyboard input on SteamOS 3.8.1+ (`cecd`) and OK, Back
and the D-pad keep its defaults. `packaging/flatpak/cecd.toml` maps only the Menu buttons;
transport keys are not mapped yet, so a remote's Play/Stop/FF/Rewind do nothing.

## Verification

```sh
cargo test -p jellyfin-api        # 55 API tests, no network
cargo test -p seerr-api           # 25 Seerr API tests, no network
cargo test -p runefin             # 524 app tests (27 ignored), headless
cargo test -p runefin-tizen       # 4 Tizen host/player state tests
scripts/check.sh                  # guardrails, fmt, clippy, all suites, release build
scripts/snapshots.sh              # the committed views, in place
JELLYFIN_URL=... JELLYFIN_USER_ID=... JELLYFIN_TOKEN=... \
  cargo test -p jellyfin-api --test live -- --ignored --nocapture
target/release/runefin            # the signed-in app
```

Personal live captures (`--live --snap`) are for debugging and are never committed; the
committed captures are the hermetic set in [`snapshots/`](snapshots/README.md).
