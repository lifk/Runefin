# Interaction latency: Home → a film and the screens around it, 2026-12-07

Measured in the same warm browser (headless Firefox 161, 1366×900, software WebGL), against the
real Jellyfin 12.4.0 server and account, with the app already on Home and its artwork loaded.
Each number is the time from the input to the first frame whose accessibility text contains the
target screen's marker; the in-page recorder samples every `requestAnimationFrame` (60 Hz), so
the resolution is one frame. Five runs each after the change described below; medians.

## Runefin web

| Interaction | Page visible (median) | Full content (median) | Worst frame |
|---|---|---|---|
| **Home → film detail** (Top Gun: Maverick card) | **29 ms** (26–45) | **211 ms** (193–243) | 17–18 ms |
| **Movies grid → film detail** | **90 ms** (54–114) | **200 ms** (162–315) | 17–18 ms |
| Film detail → Home (Back) | **47 ms** (46–48) | — | 17 ms |
| Home → Libraries hub | **27 ms** (27–32) | — | 17–18 ms |
| Libraries → Movies grid | **160 ms** (126–162) | — | 17–18 ms |
| Film detail → grid (Back) | **47 ms** (47–48) | — | 17 ms |
| Search: query → results | **281 ms** (267–292) | — | 17–18 ms |
| Film detail → player OSD | **179 ms** (148–180) | — | 83–117 ms |

Before this change the same Home → film detail transition painted its first screen content at
**214 ms**, when `/Items/{id}` answered.

- A screen with local data (Back to Home, Back to the grid, the Libraries hub) appears in
  **~27–47 ms**, one to three frames.
- A detail page now appears in **29 ms from Home** and **90 ms from the grid**: the card's item
  seeds the hero (title, year, rating, runtime, genres, watch state, art), and the page paints it
  while `/Items/{id}` is in flight. The grid leg is slower because the virtual grid has more to
  lay out on the way out.
- The rest of the item (overview, cast, chapters, media sources, seasons) lands at
  **~200–211 ms**, when the item request answers. That is still the server's ~78 ms plus the
  page build; the item request is now sent before the page's four side requests, so it no longer
  waits behind them.
- A screen that fetches a list (a library page, a search) still appears in **~160–280 ms** on the
  LAN; the route transition starts within **~30 ms**, so the wait is the API round trip and the
  layout, not input handling.
- Opening the player shows its OSD in **~179 ms**, but that is the launch screen, not the first
  decoded picture (the stream and metadata follow). The player start produces the largest frame
  of any interaction, **83–117 ms**, as the video element and the launch overlay are built.
- No interaction exceeded one 117 ms frame; the rest stayed at the 16.7 ms cadence.

## Cross-check: jellyfin-web

The same Home → **Top Gun: Maverick** detail transition, clicked through the DOM, measured with
the same rAF marker (the film's overview paragraph): **144–160 ms, median 152 ms**. Both are warm
and LAN-bound; the official client still reaches the *full* item faster, likely because its Home
card already carries the item object it renders on the detail page. Runefin now paints the page
itself sooner (**29 ms**) and fills the overview and cast at **211 ms**.

The library-grid leg was not comparable: jellyfin-web keeps the previous route's cards in the
DOM, so a text marker matched stale content. Comparing it would need a route-scoped observer.

## The change these numbers measure

A card already carries most of what the detail hero draws (name, art, year, runtime, genres,
community/critic scores, watch state). `open_detail_from_card` now passes that `Item` into
`DetailState::seeded`, so the page paints the hero from what was pressed instead of a skeleton;
an episode card passes a Series built from the card's series name and poster rather than the
episode's own title. The poster falls back to the card-size image already decoded in the image
cache while the 520-wide copy loads, and the backdrop/logo/rating requests start from the seed.
`/Items/{id}` then fills the overview, people, chapters and media sources; it is requested
before the page's four side requests (Collections, ThemeMedia, SpecialFeatures, Similar).

The same path runs on the desktop app: the native client opens a pressed card's page just as
immediately, with the request filling the rest.

## How it was measured

- A `pointerdown` capture listener records the tap; a rAF loop watches the accessibility mirror
  (`div[role=document]`) for a marker string unique to the destination and records the first
  frame it appears. The recorder is armed only after the tap, so an outgoing screen cannot match.
- Markers: `← Back` / `Add favourite` (the seeded Runefin detail page), `Open this title on
  IMDb` (the full item), `CONTINUE WATCHING` (Home), `8 libraries` (hub), `unwatched` (Movies
  grid), `results` (search), `Pause` (player OSD); the jellyfin-web marker is `thirty years of
  service` from the film's overview.
- Warm profile, HTTP cache enabled; Runefin's wasm/assets in the cache (0 B transfer), Jellyfin's
  service worker removed but its HTTP cache warm. Network: Runefin's page on loopback, API/images
  on the LAN; jellyfin-web all on the LAN server.
- Caveats: the marker is in the accessibility tree, typically one frame before or the same frame
  as the paint; the JF comparison is two clean runs; playback measures the OSD, not the first
  decoded frame.
