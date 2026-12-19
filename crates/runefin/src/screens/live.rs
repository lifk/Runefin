//! Live TV: the tuner's channels and what is on now. Clicking a channel opens it on the server
//! and hands the stream to the same in-app player, which switches to a LIVE OSD.

use jellyfin_api::Item;
use rune::tok;
use rune::{Color, El, SurfaceFit, col, el, icon, row, text};

use crate::state::State;
use crate::theme::FocusVisual;
use crate::theme::SurfaceStyle;
use crate::theme::{self, TvPaint, type_};

pub(super) fn live_tv_screen(s: &State) -> El {
    let t = theme::colors();
    let count = s.live.channels.len();
    // The channel last tuned here, if the tuner still lists it. One click reopens it; the id
    // survives a restart in the config.
    let last_channel = s
        .config
        .last_channel
        .as_deref()
        .and_then(|id| s.live.channels.iter().find(|channel| channel.id == id))
        .cloned();
    let header = row()
        .w_full()
        .items_end()
        .gap(12.0)
        .child(
            col()
                .grow(1.0)
                .gap(4.0)
                .child(
                    text("Live TV")
                        .key("live-title")
                        .font(type_::page())
                        .color(t.text),
                )
                .child(
                    text(if count == 0 {
                        "Channels from your tuner".to_string()
                    } else {
                        format!("{} · what is on now", super::count_label(count, "channel"))
                    })
                    .key("live-subtitle")
                    .font(type_::body())
                    .color(t.text_secondary),
                ),
        )
        .children(last_channel.map(|channel| {
            let label = format!("Last: {}", channel.name);
            button(
                &label,
                "live-last-channel",
                false,
                &t,
                move |s: &mut State| s.play_live_channel(channel.clone()),
            )
        }))
        .child(button(
            // The chip names the window it switches to, and the accent names the current one:
            // the old label was the other value, so "List" was highlighted in Guide mode.
            if s.live.guide_hours >= 24 {
                "24 hours"
            } else {
                "3 hours"
            },
            "live-guide-window",
            s.live.guide_hours >= 24,
            &t,
            |s: &mut State| s.toggle_guide_window(),
        ))
        .child(button(
            "Guide",
            "live-guide-toggle",
            s.live.guide_open,
            &t,
            |s: &mut State| s.toggle_live_guide(),
        ))
        .child(button(
            "Favourites",
            "live-favorites",
            s.live.favorites_only,
            &t,
            |s: &mut State| s.toggle_live_favorites_only(),
        ))
        .child(button(
            "Refresh",
            "live-refresh",
            false,
            &t,
            |s: &mut State| s.load_live_channels(),
        ));

    let body = if s.live.loading && s.live.channels.is_empty() {
        loading(&t)
    } else if let Some(error) = &s.live.error {
        let retry = button("Try again", "live-retry", false, &t, |s: &mut State| {
            s.load_live_channels()
        });
        col()
            .key("live-error")
            .w_full()
            .center()
            .gap(10.0)
            .child(
                text("Can't load channels")
                    .font(type_::section())
                    .color(t.text),
            )
            .child(
                text(error.clone())
                    .key("live-error-message")
                    .font(type_::meta())
                    .color(t.text_secondary),
            )
            .child(retry)
    } else if s.live.channels.is_empty() {
        col()
            .key("live-empty")
            .w_full()
            .center()
            .gap(10.0)
            .child(text("No channels").font(type_::section()).color(t.text))
            .child(
                text("The server has not reported any channels from its tuner.")
                    .font(type_::meta())
                    .color(t.text_secondary),
            )
    } else if s.live.guide_open {
        guide_grid(s, &t)
    } else {
        let mut list = col()
            .key("live-channels")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .gap(10.0)
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            });
        for channel in s
            .live
            .channels
            .iter()
            .filter(|channel| !s.live.favorites_only || s.live.favorites.contains(&channel.id))
        {
            list = list.child(channel_row(s, channel, &t));
        }
        list
    };

    row()
        .key("live-tv-screen")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(super::sidebar(s, &t))
        .child(el().w(1.0).h_full().fill(t.separator))
        .child(
            col()
                .key("live-content")
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .h_full()
                .padding(theme::gutter())
                .gap(20.0)
                .child(header)
                .child(body)
                .children(s.live.guide_open.then(|| live_preview(s, &t)).flatten()),
        )
}

fn channel_row(s: &State, channel: &jellyfin_api::Item, t: &tok::Theme) -> El {
    let (wash_top, wash_bottom) = theme::palette(&channel.id);
    let image = s
        .image_key(channel)
        .and_then(|key| super::poster_layers(s, &key, SurfaceFit::Fit))
        .unwrap_or_else(|| {
            el().w_full()
                .h_full()
                .t_linear_gradient(std::f32::consts::PI, [(0.0, wash_top), (1.0, wash_bottom)])
                .inset_edge()
                .center()
                .child(
                    text(
                        channel
                            .name
                            .chars()
                            .next()
                            .map_or_else(|| "?".to_string(), |c| c.to_uppercase().to_string()),
                    )
                    .font(type_::section())
                    .color(t.text),
                )
        });
    let number = channel
        .channel_number
        .clone()
        .unwrap_or_else(|| "—".to_string());
    let now_at = now_seconds();
    let current = channel.current_program.as_ref();
    let now = current
        .map(|program| {
            let left = program
                .end_date
                .as_deref()
                .and_then(jellyfin_api::iso_seconds)
                .map(|end| ((end - now_at).max(0) + 59) / 60);
            match left {
                Some(minutes) => format!("Now · {} · {minutes}m left", program.name),
                None => format!("Now · {}", program.name),
            }
        })
        .unwrap_or_else(|| "No guide data".to_string());
    let progress = current.and_then(|program| {
        let start = program
            .start_date
            .as_deref()
            .and_then(jellyfin_api::iso_seconds)?;
        let end = program
            .end_date
            .as_deref()
            .and_then(jellyfin_api::iso_seconds)?;
        (end > start).then_some(((now_at - start) as f32 / (end - start) as f32).clamp(0.0, 1.0))
    });
    let next_program = s.live.next.get(&channel.id).cloned();
    let next = next_program.as_ref().map(|program| {
        let in_minutes = program
            .start_date
            .as_deref()
            .and_then(jellyfin_api::iso_seconds)
            .map(|start| ((start - now_at).max(0) + 59) / 60);
        match in_minutes {
            Some(minutes) if minutes > 0 => {
                format!("Next · {} · in {minutes}m", program.name)
            }
            _ => format!("Next · {}", program.name),
        }
    });
    let reminder_set = next_program
        .as_ref()
        .is_some_and(|program| s.has_live_reminder(&program.id));
    let id = channel.id.clone();
    row()
        .key(format!("live-channel-{}", channel.id))
        .role("button")
        .w_full()
        .h(108.0)
        .padding(12.0)
        .gap(16.0)
        .items_center()
        .radius(12.0)
        .fill(t.card)
        .t_gradient(Color::WHITE.alpha(0.045), Color::TRANSPARENT)
        .inset_edge()
        .outline(1.0, 0.0, t.card_border)
        .t_shadow(1.0, 2.0, Color::BLACK.alpha(0.25))
        .t_shadow(6.0, 18.0, Color::BLACK.alpha(0.16))
        .hover(t.hover)
        .motion(crate::theme::motion::CONTROL)
        .focusable(true)
        .focus_visual(2.0)
        .press_scale(0.99)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut State| {
            if let Some(channel) = s
                .live
                .channels
                .iter()
                .find(|channel| channel.id == id)
                .cloned()
            {
                s.play_live_channel(channel);
            }
        })
        .child(
            el().w(76.0)
                .h(84.0)
                .radius(8.0)
                .t_clip_rounded(8.0)
                .fill(Color::WHITE.alpha(0.05))
                .child(image.radius(8.0)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .child(
                    row()
                        .gap(8.0)
                        .items_center()
                        .child(
                            el().h(22.0)
                                .px(8.0)
                                .radius(6.0)
                                .center()
                                .fill(theme::status::danger().alpha(0.16))
                                .child(
                                    text("● LIVE")
                                        .font(type_::caption())
                                        .color(theme::status::danger()),
                                ),
                        )
                        .child(
                            text(format!("#{number}"))
                                .font(type_::mono_caption())
                                .color(t.text_secondary),
                        ),
                )
                .child(
                    text(channel.name.clone())
                        .font(type_::title())
                        .color(t.text)
                        .truncate(),
                )
                .child(
                    text(now)
                        .key(format!("live-program-{}", channel.id))
                        .font(type_::meta())
                        .color(t.text_secondary)
                        .truncate(),
                )
                .children(progress.map(|progress| {
                    row()
                        .w_full()
                        .h(3.0)
                        .radius(1.5)
                        .fill(t.control_track)
                        .child(
                            el().grow(progress.max(0.001))
                                .h(3.0)
                                .radius(1.5)
                                .fill(crate::theme::accent()),
                        )
                        .child(el().grow((1.0 - progress).max(0.001)).h(3.0))
                }))
                .children(next.map(|next| {
                    text(next)
                        .key(format!("live-next-{}", channel.id))
                        .font(type_::caption())
                        .color(t.text_secondary.alpha(0.72))
                        .truncate()
                })),
        )
        .children(next_program.as_ref().map(|_| {
            let channel_id = channel.id.clone();
            el().key(format!("live-remind-{}", channel.id))
                .role("button")
                .w(30.0)
                .h(30.0)
                .radius(15.0)
                .center()
                .fill(if reminder_set {
                    tok::accent(3, true).alpha(0.22)
                } else {
                    t.bg
                })
                .outline(
                    1.0,
                    0.0,
                    if reminder_set {
                        tok::accent(3, true).alpha(0.65)
                    } else {
                        t.card_border
                    },
                )
                .hover(t.hover)
                .motion(crate::theme::motion::CONTROL)
                .focusable(true)
                .focus_visual(2.0)
                .press_scale(0.94)
                .label(if reminder_set {
                    "Remove reminder"
                } else {
                    "Remind me"
                })
                .help(if reminder_set {
                    "Remove the reminder"
                } else {
                    "Notify me when this program starts"
                })
                .cursor(rune::Cursor::Pointer)
                .child(icon(&theme::icon::BELL, 14.0).color(if reminder_set {
                    tok::accent(3, true)
                } else {
                    t.text_secondary
                }))
                .on_press(move |s: &mut State| s.toggle_next_live_reminder(&channel_id))
        }))
        .child(
            el().key(format!("live-favorite-{}", channel.id))
                .role("button")
                .label(if s.live.favorites.contains(&channel.id) {
                    "Remove favourite channel"
                } else {
                    "Favourite channel"
                })
                .w(30.0)
                .h(30.0)
                .radius(15.0)
                .center()
                .fill(if s.live.favorites.contains(&channel.id) {
                    crate::theme::accent().alpha(0.22)
                } else {
                    t.bg
                })
                .hover(t.hover)
                .motion(crate::theme::motion::CONTROL)
                .focusable(true)
                .focus_visual(2.0)
                .press_scale(0.94)
                .cursor(rune::Cursor::Pointer)
                .child(
                    icon(
                        if s.live.favorites.contains(&channel.id) {
                            &theme::icon::STAR_FILLED
                        } else {
                            &theme::icon::STAR
                        },
                        15.0,
                    )
                    .color(if s.live.favorites.contains(&channel.id) {
                        theme::accent()
                    } else {
                        t.text_secondary
                    }),
                )
                .on_press({
                    let id = channel.id.clone();
                    move |s: &mut State| s.toggle_live_favorite(&id)
                }),
        )
        .child(
            el().h(34.0)
                .px(14.0)
                .radius(8.0)
                .center()
                .fill(crate::theme::accent())
                .t_gradient(Color::WHITE.alpha(0.18), Color::TRANSPARENT)
                .t_shadow(1.0, 2.0, Color::BLACK.alpha(0.30))
                .t_shadow(4.0, 12.0, crate::theme::accent().alpha(0.35))
                .child(text("Watch").font(type_::label()).color(theme::on_accent())),
        )
}

fn loading(t: &tok::Theme) -> El {
    let mut list = col().key("live-loading").w_full().gap(10.0);
    for _ in 0..4 {
        list = list.child(
            row()
                .w_full()
                .h(92.0)
                .padding(14.0)
                .gap(16.0)
                .items_center()
                .radius(12.0)
                .fill(t.card)
                .child(el().w(72.0).h(64.0).radius(8.0).fill(t.control_track))
                .child(
                    col()
                        .grow(1.0)
                        .gap(8.0)
                        .child(super::skeleton_bar(220.0, t))
                        .child(super::skeleton_bar(150.0, t)),
                ),
        );
    }
    list
}

fn button(
    label: &str,
    key: &'static str,
    selected: bool,
    t: &tok::Theme,
    on: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .h(32.0)
        .px(12.0)
        .radius(8.0)
        .center()
        .fill(if selected {
            crate::theme::accent().alpha(0.20)
        } else {
            t.card
        })
        .outline(
            1.0,
            0.0,
            if selected {
                crate::theme::accent().alpha(0.65)
            } else {
                t.card_border
            },
        )
        .hover(t.hover)
        .motion(crate::theme::motion::CONTROL)
        .focusable(true)
        .focus_visual(2.0)
        .press_scale(0.97)
        .child(text(label).font(type_::label()).color(t.text))
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut State| on(s))
}

/// 15-minute slices over three hours. Program blocks carry one grow unit per slice, so every
/// row and the time header line up without measuring a single pixel.
const SLICES: usize = 12;
const CHANNEL_LABEL_W: f32 = 168.0;

fn now_seconds() -> i64 {
    rune::time::SystemTime::now()
        .duration_since(rune::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn guide_grid(s: &State, t: &tok::Theme) -> El {
    let now = now_seconds();
    let window = s.live.guide_hours.max(1) * 3_600;
    let slice_seconds = window / SLICES as i64;
    let marker = |index: usize| {
        if index == 0 {
            "Now".to_string()
        } else {
            let minutes = index as i64 * slice_seconds / 60;
            format!("+{minutes}m")
        }
    };
    let header = row()
        .key("live-guide-times")
        .w_full()
        .items_center()
        .child(el().w(CHANNEL_LABEL_W))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                // The same gap the timeline rows use: without it the ruler and the blocks
                // drift apart by a gap per slice, which is visible at +45 m.
                .gap(2.0)
                .children((0..SLICES).map(|index| {
                    el().grow(2.0).child(
                        text(marker(index))
                            .font(type_::mono_caption())
                            .color(t.text_secondary),
                    )
                })),
        );
    let theme = *t;
    let count = s
        .live
        .channels
        .iter()
        .filter(|channel| !s.live.favorites_only || s.live.favorites.contains(&channel.id))
        .count();
    let grid = col()
        .key("live-guide")
        .w_full()
        .child(header.pb(8.0))
        .child(
            col()
                .key("live-guide-rows")
                .w_full()
                .growth(rune::GrowthSpec::default())
                .virtual_rows(
                    count,
                    66.0,
                    move |s: &State, index| {
                        s.live
                            .channels
                            .iter()
                            .filter(|channel| {
                                !s.live.favorites_only || s.live.favorites.contains(&channel.id)
                            })
                            .nth(index)
                            .map_or_else(
                                || format!("live-guide-row-{index}"),
                                |channel| format!("live-guide-row-{}", channel.id),
                            )
                            .into()
                    },
                    move |s: &State, index| {
                        s.live
                            .channels
                            .iter()
                            .filter(|channel| {
                                !s.live.favorites_only || s.live.favorites.contains(&channel.id)
                            })
                            .nth(index)
                            .map_or_else(el, |channel| {
                                guide_row(s, channel, now, slice_seconds, &theme).pb(8.0)
                            })
                    },
                ),
        );
    col()
        .key("live-guide-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .t_scroll_edge_fade(18.0)
        .child(grid)
}

fn live_preview(s: &State, t: &tok::Theme) -> Option<El> {
    let focused = s.focused_key.as_deref();
    let row_channel = focused.and_then(|key| key.strip_prefix("live-guide-row-"));
    let block = focused
        .and_then(|key| key.strip_prefix("live-guide-"))
        .filter(|rest| !rest.starts_with("row-"))
        .and_then(|rest| rest.split_once('-'));
    let channel = block
        .and_then(|(id, _)| s.live.channels.iter().find(|channel| channel.id == id))
        .or_else(|| {
            row_channel.and_then(|id| s.live.channels.iter().find(|channel| channel.id == id))
        })
        .or_else(|| s.live.channels.first())?;
    let focused_program = block.and_then(|(id, program)| {
        s.live
            .guide
            .get(id)
            .and_then(|programs| programs.iter().find(|item| item.id == program))
    });
    let (program_name, start_date, end_date) = if let Some(program) = focused_program {
        (
            program.name.clone(),
            program.start_date.clone(),
            program.end_date.clone(),
        )
    } else if let Some(program) = &channel.current_program {
        (
            program.name.clone(),
            program.start_date.clone(),
            program.end_date.clone(),
        )
    } else if let Some(program) = s
        .live
        .guide
        .get(&channel.id)
        .and_then(|programs| programs.first())
    {
        (
            program.name.clone(),
            program.start_date.clone(),
            program.end_date.clone(),
        )
    } else {
        ("No programme information".to_string(), None, None)
    };
    let (wash_top, wash_bottom) = theme::palette(&channel.id);
    let image = s
        .image_key(channel)
        .and_then(|key| super::poster_layers(s, &key, SurfaceFit::Fit))
        .unwrap_or_else(|| {
            el().w_full()
                .h_full()
                .t_linear_gradient(std::f32::consts::PI, [(0.0, wash_top), (1.0, wash_bottom)])
                .inset_edge()
                .center()
                .child(
                    text(
                        channel
                            .name
                            .chars()
                            .next()
                            .map_or_else(|| "?".to_string(), |c| c.to_uppercase().to_string()),
                    )
                    .font(type_::section())
                    .color(t.text),
                )
        });
    let preview_now = now_seconds();
    let preview_live = start_date
        .as_deref()
        .and_then(jellyfin_api::iso_seconds)
        .is_some_and(|start| start <= preview_now)
        && end_date
            .as_deref()
            .and_then(jellyfin_api::iso_seconds)
            .is_some_and(|end| preview_now < end);
    let play = channel.clone();
    Some(
        row()
            .key("live-preview")
            .w_full()
            .h(112.0)
            .radius(10.0)
            .t_clip_rounded(10.0)
            .fill(t.card)
            .surface_sheen()
            .inset_edge()
            .outline(1.0, 0.0, t.card_border)
            .padding(10.0)
            .gap(14.0)
            .items_center()
            .child(
                el().w(164.0)
                    .h(92.0)
                    .radius(7.0)
                    .t_clip_rounded(7.0)
                    .fill(t.bg)
                    .child(image.radius(7.0)),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(
                        row()
                            .gap(8.0)
                            .items_center()
                            .child(if preview_live {
                                theme::status::pill("● LIVE", theme::status::danger())
                            } else {
                                theme::status::pill("UP NEXT", theme::status::info())
                            })
                            .child(
                                text(format!(
                                    "{} · {}",
                                    channel.name,
                                    channel.channel_number.clone().unwrap_or_else(|| "—".into())
                                ))
                                .font(type_::caption())
                                .color(t.text_secondary),
                            ),
                    )
                    .child(
                        text(program_name)
                            .font(type_::section())
                            .color(t.text)
                            .max_lines(1),
                    )
                    .children(
                        start_date
                            .as_deref()
                            .and_then(jellyfin_api::iso_seconds)
                            .zip(end_date.as_deref().and_then(jellyfin_api::iso_seconds))
                            .map(|(start, end)| {
                                text(format!("{} – {}", clock(start), clock(end)))
                                    .font(type_::meta())
                                    .color(t.text_secondary)
                            }),
                    ),
            )
            .child(
                el().key("live-preview-watch")
                    .role("button")
                    .label("Watch")
                    .h(36.0)
                    .px(16.0)
                    .radius(8.0)
                    .center()
                    .fill(t.text)
                    .hover(t.hover)
                    .motion(crate::theme::motion::CONTROL)
                    .focusable(true)
                    .focus_on_light()
                    .press_scale(0.97)
                    .cursor(rune::Cursor::Pointer)
                    .child(text("Watch").font(type_::label()).color(t.bg))
                    .on_press(move |s: &mut State| s.play_live_channel(play.clone())),
            ),
    )
}

fn clock(seconds: i64) -> String {
    let minutes = (seconds / 60).rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

struct Span<'a> {
    program: Option<&'a Item>,
    slices: u32,
}

fn spans<'a>(programs: &'a [Item], now: i64, slice_seconds: i64) -> Vec<Span<'a>> {
    let mut spans: Vec<Span<'a>> = Vec::new();
    for index in 0..SLICES {
        let middle = now + index as i64 * slice_seconds + slice_seconds / 2;
        let program = programs.iter().find(|program| {
            let (Some(start), Some(end)) = (
                program
                    .start_date
                    .as_deref()
                    .and_then(jellyfin_api::iso_seconds),
                program
                    .end_date
                    .as_deref()
                    .and_then(jellyfin_api::iso_seconds),
            ) else {
                return false;
            };
            start <= middle && middle < end
        });
        let same = spans.last().is_some_and(|last| {
            last.program.map(|p| p.id.as_str()) == program.map(|p| p.id.as_str())
        });
        if same {
            if let Some(last) = spans.last_mut() {
                last.slices += 1;
            }
        } else {
            spans.push(Span { program, slices: 1 });
        }
    }
    spans
}

/// The programme keys the guide draws in this window, in block order. The block builder and
/// the focus zones both read this, so a focus key always names a block that exists on screen.
pub(super) fn guide_program_keys(s: &State, channel: &Item) -> Vec<String> {
    let now = now_seconds();
    let window = s.live.guide_hours.max(1) * 3_600;
    let slice_seconds = window / SLICES as i64;
    let programs = s
        .live
        .guide
        .get(&channel.id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    spans(programs, now, slice_seconds)
        .into_iter()
        .filter_map(|span| {
            span.program
                .map(|program| format!("live-guide-{}-{}", channel.id, program.id))
        })
        .collect()
}

fn guide_row(s: &State, channel: &Item, now: i64, slice_seconds: i64, t: &tok::Theme) -> El {
    let programs = s
        .live
        .guide
        .get(&channel.id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let number = channel
        .channel_number
        .clone()
        .unwrap_or_else(|| "—".to_string());
    let id = channel.id.clone();
    let mut timeline = row().grow(1.0).min_w(0.0).h(58.0).gap(2.0);
    let guide_spans = spans(programs, now, slice_seconds);
    // A programme is the focus target. A channel with no guide data has nothing to step
    // through; its label stays a pointer affordance, not a big white focus box.
    if guide_spans.is_empty() {
        timeline = timeline.child(
            el().grow(SLICES as f32)
                .min_w(0.0)
                .h(58.0)
                .radius(6.0)
                .fill(Color::WHITE.alpha(0.025))
                .center()
                .child(
                    text(if s.live.loading {
                        "Loading guide…"
                    } else {
                        "No guide data"
                    })
                    .font(type_::caption())
                    .color(t.text_secondary.alpha(0.6)),
                ),
        );
    }
    for span in guide_spans {
        let weight = span.slices as f32;
        let block = match span.program {
            Some(program) => {
                let start_s = program
                    .start_date
                    .as_deref()
                    .and_then(jellyfin_api::iso_seconds);
                let end_s = program
                    .end_date
                    .as_deref()
                    .and_then(jellyfin_api::iso_seconds);
                let current =
                    start_s.is_some_and(|start| start <= now) && end_s.is_some_and(|end| now < end);
                let progress = current
                    .then(|| start_s.zip(end_s))
                    .flatten()
                    .and_then(|(s, e)| {
                        (e > s).then_some(((now - s) as f32 / (e - s) as f32).clamp(0.0, 1.0))
                    });
                let time_range = (span.slices >= 2)
                    .then(|| start_s.zip(end_s))
                    .flatten()
                    .map(|(s, e)| format!("{} – {}", clock(s), clock(e)));
                let block_key = format!("live-guide-{}-{}", channel.id, program.id);
                let program_name = program.name.clone();
                let play = channel.clone();
                el().key(block_key)
                    .role("button")
                    .label(format!("{} on {}", program_name, channel.name))
                    .grow(weight)
                    .min_w(0.0)
                    .h(58.0)
                    .px(10.0)
                    .radius(6.0)
                    .t_clip_rounded(6.0)
                    .fill(if current {
                        crate::theme::accent().alpha(0.20)
                    } else {
                        t.card
                    })
                    .outline(
                        1.0,
                        0.0,
                        if current {
                            crate::theme::accent().alpha(0.55)
                        } else {
                            t.card_border
                        },
                    )
                    .hover(t.hover)
                    .motion(crate::theme::motion::CONTROL)
                    .focusable(true)
                    .focus_visual(2.0)
                    .press_scale(0.995)
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |s: &mut State| s.play_live_channel(play.clone()))
                    .children(current.then(|| {
                        el().absolute(0.0, 6.0)
                            .w(2.5)
                            .h(46.0)
                            .radius(1.5)
                            .fill(crate::theme::accent())
                    }))
                    .children(progress.map(|p| {
                        el().absolute(0.0, 55.5)
                            .w_full()
                            .h(2.5)
                            .fill(Color::WHITE.alpha(0.10))
                            .child(el().w_frac(p.max(0.02)).h(2.5).fill(crate::theme::accent()))
                    }))
                    .child(
                        col()
                            .w_full()
                            .h_full()
                            .justify_center()
                            .gap(2.0)
                            .child(
                                text(program_name)
                                    .font(type_::caption())
                                    .color(t.text)
                                    .max_lines(if time_range.is_some() { 1 } else { 2 })
                                    .truncate(),
                            )
                            .children(time_range.map(|range| {
                                text(range)
                                    .font(type_::caption())
                                    .color(t.text_secondary.alpha(0.78))
                                    .truncate()
                            })),
                    )
            }
            None => el()
                .grow(weight)
                .min_w(0.0)
                .h(58.0)
                .radius(6.0)
                .fill(Color::WHITE.alpha(0.025)),
        };
        timeline = timeline.child(block);
    }
    row()
        .key(format!("live-guide-row-{}", channel.id))
        .role("button")
        .w_full()
        .gap(12.0)
        .items_center()
        .hover(t.hover)
        .motion(crate::theme::motion::CONTROL)
        .focusable(false)
        .press_scale(0.995)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut State| {
            if let Some(channel) = s
                .live
                .channels
                .iter()
                .find(|channel| channel.id == id)
                .cloned()
            {
                s.play_live_channel(channel);
            }
        })
        .child(
            col()
                .w(CHANNEL_LABEL_W)
                .radius(6.0)
                .gap(2.0)
                .child(
                    text(format!("#{number}"))
                        .font(type_::mono_caption())
                        .color(t.text_secondary),
                )
                .child(
                    text(channel.name.clone())
                        .font(type_::label())
                        .color(t.text)
                        .truncate(),
                ),
        )
        .child(timeline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn future_program_does_not_stretch_to_now_when_current_missing() {
        let now = 1_700_000_000i64;
        let slice_seconds = 15 * 60;
        let future = Item {
            id: "future-1".into(),
            name: "F1 Classic Races".into(),
            start_date: Some(jellyfin_api::iso_from_seconds(now + 105 * 60)),
            end_date: Some(jellyfin_api::iso_from_seconds(now + 200 * 60)),
            ..Item::default()
        };
        let items = [future];
        let result = spans(&items, now, slice_seconds);
        assert_eq!(result.len(), 2);
        assert!(result[0].program.is_none());
        assert_eq!(result[0].slices, 7);
        assert_eq!(result[1].program.map(|p| p.id.as_str()), Some("future-1"));
        assert_eq!(result[1].slices, 5);
    }
}
