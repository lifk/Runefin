//! Runefin's design tokens. Rune's `tok` remains the colour engine; this module owns the
//! app-level type, spacing, radius and surface choices so screens do not drift.

use rune::tok::{self, Theme};
use rune::{Color, El, Pixels, Shadow, el, text};

pub mod type_ {
    use rune::TextStyle;

    use super::text_scale;

    /// A route title: Library, Detail or Settings.
    pub const PAGE: TextStyle = TextStyle::new(36.0, 700.0).lh(40.0);
    /// A section title inside a page.
    pub const SECTION: TextStyle = TextStyle::new(20.0, 650.0).lh(26.0);
    /// A rail head: one step below a page section.
    pub const ROW: TextStyle = TextStyle::new(19.0, 640.0).lh(24.0);
    /// A card title or a compact panel title.
    pub const TITLE: TextStyle = TextStyle::new(18.0, 600.0).lh(24.0);
    /// One-line card title.
    pub const CARD_TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0);
    /// The default reading size.
    pub const BODY: TextStyle = TextStyle::new(15.0, 450.0).lh(22.0);
    /// One metadata line.
    pub const META: TextStyle = TextStyle::new(12.0, 450.0).lh(16.0);
    /// Button and control labels.
    pub const LABEL: TextStyle = TextStyle::new(13.0, 600.0).lh(18.0);
    /// Captions, badges and timecodes.
    pub const CAPTION: TextStyle = TextStyle::new(11.0, 500.0).lh(14.0);
    /// Episode and item descriptions.
    pub const OVERVIEW: TextStyle = TextStyle::new(15.0, 400.0).lh(23.0);

    /// The big screen raises only the small tokens: a 12 pt caption at 1080p is 18 px, below
    /// the ~24 px couch minimum; page and section titles are already large. The grid and
    /// poster geometry stay at 720 points.
    fn big(base: TextStyle, size: f32) -> TextStyle {
        if !super::is_big_screen() {
            return base;
        }
        TextStyle {
            size,
            line_height: if base.line_height > 0.0 {
                base.line_height * size / base.size
            } else {
                0.0
            },
            ..base
        }
    }

    /// Apply the reader's text-size preference to a base style. Line height scales with the
    /// size so leading keeps its ratio; zero stays zero (Rune's own 1.25 × size).
    pub fn scaled(base: TextStyle) -> TextStyle {
        let scale = text_scale();
        if (scale - 1.0).abs() < f32::EPSILON {
            return base;
        }
        TextStyle {
            size: base.size * scale,
            line_height: if base.line_height > 0.0 {
                base.line_height * scale
            } else {
                0.0
            },
            ..base
        }
    }

    pub fn page() -> TextStyle {
        scaled(PAGE)
    }
    pub fn section() -> TextStyle {
        scaled(SECTION)
    }
    pub fn row() -> TextStyle {
        scaled(ROW)
    }
    pub fn title() -> TextStyle {
        scaled(TITLE)
    }
    pub fn card_title() -> TextStyle {
        scaled(big(CARD_TITLE, 16.0))
    }
    pub fn body() -> TextStyle {
        scaled(BODY)
    }
    pub fn meta() -> TextStyle {
        scaled(big(META, 15.0))
    }
    pub fn label() -> TextStyle {
        scaled(big(LABEL, 15.0))
    }
    pub fn caption() -> TextStyle {
        scaled(big(CAPTION, 14.0))
    }
    pub fn mono_caption() -> TextStyle {
        scaled(big(CAPTION, 14.0))
    }
    pub fn overview() -> TextStyle {
        scaled(OVERVIEW)
    }
    /// The small uppercase line above a hero title.
    pub fn kicker() -> TextStyle {
        scaled(big(
            TextStyle::new(10.5, 650.0).lh(14.0).tracking(1.6),
            12.0,
        ))
    }
}

/// The motion ladder from `docs/design.md`. Rune's `SNAPPY` is 500 ms with bounce 0.15 —
/// three times the design's hover time — so every call site reads these instead.
pub mod motion {
    use rune::{Spring, SpringPair};

    /// Card hover in and out (the same spring both ways; 160 ms).
    pub const HOVER: Spring = Spring::new(0.16, 0.0);
    /// A control's wash, border and focus state (180 ms).
    pub const CONTROL: Spring = Spring::new(0.18, 0.0);
    /// Entering and leaving the rail: width, labels and scrim (200 / 180 ms).
    pub const RAIL: Spring = Spring::new(0.20, 0.0);
    /// A page entering (180 ms) and leaving (140 ms).
    pub const PAGE_IN: Spring = Spring::new(0.18, 0.0);
    pub const PAGE_OUT: Spring = Spring::new(0.14, 0.0);
    pub const PAGE: SpringPair = SpringPair::new(PAGE_IN, PAGE_OUT);
    /// The card-to-hero flight: the one permitted overshoot (260 ms).
    pub const DETAIL: Spring = Spring::new(0.26, 0.05);
    /// The OSD and its dim (120 ms).
    pub const OSD: Spring = Spring::new(0.12, 0.0);
    /// Sheets, menus and the keyboard (160 / 130 ms).
    pub const SHEET: Spring = Spring::new(0.16, 0.0);
    pub const SHEET_OUT: Spring = Spring::new(0.13, 0.0);
    pub const SHEET_PAIR: SpringPair = SpringPair::new(SHEET, SHEET_OUT);
    /// Toasts and undo (160 / 120 ms).
    pub const TOAST: Spring = Spring::new(0.16, 0.0);
    pub const TOAST_OUT: Spring = Spring::new(0.12, 0.0);
    pub const TOAST_PAIR: SpringPair = SpringPair::new(TOAST, TOAST_OUT);
    /// Input-caused reflow, not data (200 ms).
    pub const LAYOUT: Spring = Spring::new(0.20, 0.0);
    /// Progress and download percent (280 ms), never a bounce.
    pub const PROGRESS: Spring = Spring::new(0.28, 0.0);
}

/// The wordmark and the app mark, decoded once from the committed PNGs. Decoding is the same
/// `image` crate the placeholder pipeline uses, so the app adds no second decoder. A broken
/// asset draws nothing rather than panicking at startup.
fn embedded(bytes: &[u8]) -> Pixels {
    let pixels = Pixels::new();
    if let Ok(image) = ::image::load_from_memory(bytes) {
        let rgba = image.to_rgba8();
        let (width, height) = rgba.dimensions();
        pixels.set(width, height, rgba.into_raw());
    }
    pixels
}

pub fn logo() -> &'static Pixels {
    static LOGO: std::sync::OnceLock<Pixels> = std::sync::OnceLock::new();
    LOGO.get_or_init(|| embedded(include_bytes!("../../../Assets/Logo_with_name.png")))
}

pub fn app_icon() -> &'static Pixels {
    static ICON: std::sync::OnceLock<Pixels> = std::sync::OnceLock::new();
    ICON.get_or_init(|| embedded(include_bytes!("../../../Assets/Icon.png")))
}

static TEXT_SCALE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(1.0f32.to_bits());

pub fn set_text_scale(scale: f32) {
    TEXT_SCALE.store(
        scale.clamp(0.85, 1.35).to_bits(),
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub fn text_scale() -> f32 {
    f32::from_bits(TEXT_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

pub const CARD_W: f32 = 172.0;
pub const CARD_H: f32 = 258.0;
pub const CARD_GAP: f32 = 14.0;
pub const RAIL_GAP: f32 = 40.0;
pub const GUTTER: f32 = 48.0;
/// The resting rail. Every screen reserves this width; the rail itself is an overlay.
pub const SIDEBAR_W: f32 = 76.0;
pub const RAIL_OPEN_W: f32 = 284.0;

/// The accent's state blue, kept for the glows and washes that are not text.
pub const FOCUS: Color = Color {
    r: 0.0409,
    g: 0.5089,
    b: 0.9387,
    a: 1.0,
};

/// Flatten the HTML that Jellyfin and TMDb overviews carry into one plain line. Rune draws
/// text, not markup, so `<br>` was visible in the overview and `&amp;` stayed encoded.
pub fn plain_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut in_tag = false;
    for ch in value.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A 2 pt ring is 3 px at 1080p; on TV (`big_screen`) a 3 pt ring stays unmistakably readable
/// from couch distance. A near-white ring is the only one that survives both a dark poster and
/// the dark theme; on the light theme it flips to near-black.
pub fn focus_width() -> f32 {
    if is_big_screen() { 3.0 } else { 2.0 }
}

/// The focus ring colour: full white on TV dark mode, near-white on desktop dark, near-black on
/// the light theme. All clear the 3:1 non-text minimum against the surfaces they sit on.
pub fn ring() -> Color {
    if is_light() {
        Color::BLACK.alpha(0.82)
    } else if is_big_screen() {
        Color::WHITE
    } else {
        Color::WHITE.alpha(0.92)
    }
}

/// Ink for a label on an accent fill. The state blue is mid-lightness: white measures 3.14:1 on
/// it and the near-black background 5.2:1. The better redesign — a light primary with dark ink —
/// is tracked in docs/research/19-professional-polish-gap-2026-11.md.
pub fn on_accent() -> Color {
    if is_light() {
        colors().text
    } else {
        colors().bg
    }
}

/// The focus treatment on a control. The ring is a neutral near-white (or near-black) on both
/// modes; big screen adds the pointer's wash under it so a card answers the D-pad from a couch
/// distance without turning into a selection box.
pub trait FocusVisual {
    fn focus_visual(self, radius: f32) -> El;
    /// A control whose fill is already near-white: an inner dark edge instead of a white one.
    fn focus_on_light(self) -> El;
}

impl FocusVisual for El {
    fn focus_visual(self, radius: f32) -> El {
        if is_big_screen() {
            // Inside the border box: a full-bleed poster or a rail card is clipped by its
            // scroll viewport, and a ring drawn outside was cut in half by the neighbour.
            self.focus_ring(focus_width(), -focus_width(), ring())
        } else {
            self.focus_ring(focus_width(), radius, ring())
        }
    }

    fn focus_on_light(self) -> El {
        if is_big_screen() {
            // Match the app-wide white TV focus language: a crisp pure-white outer halo separated
            // by a clean 3 pt dark gap around the light CTA so focus is unmistakable without
            // introducing a clashing accent border.
            self.focus_ring(3.0, 3.0, Color::WHITE)
        } else {
            self.focus_ring(focus_width(), 2.0, colors().bg.alpha(0.92))
        }
    }
}

/// The lit-card details that keep a flat fill from reading as a printed rectangle.
pub trait SurfaceStyle {
    /// A 3.5 % white sheen from the top edge, under the content.
    fn surface_sheen(self) -> El;
    /// A 1 px inset white top edge, the contact light on a raised card.
    fn inset_edge(self) -> El;
}

impl SurfaceStyle for El {
    fn surface_sheen(self) -> El {
        self.t_gradient(Color::WHITE.alpha(0.035), Color::TRANSPARENT)
    }

    fn inset_edge(self) -> El {
        self.t_box_shadow(Shadow {
            y: 1.0,
            blur: 0.0,
            spread: 0.0,
            color: Color::WHITE.alpha(0.05),
            inset: true,
            ..Shadow::default()
        })
    }
}

/// Expensive paint effects. On Tizen's GLES stack box shadows and multi-stop gradients are
/// fill-rate bound, so the TV target keeps the flat fill, border and tint but skips the extra
/// layers; desktop and web keep the exact Rune effects.
pub trait TvPaint: Sized {
    fn t_shadow(self, y: f32, blur: f32, color: Color) -> El;
    fn t_box_shadow(self, shadow: Shadow) -> El;
    fn t_gradient(self, top: Color, bottom: Color) -> El;
    fn t_linear_gradient(self, angle: f32, stops: impl AsRef<[(f32, Color)]>) -> El;
    fn t_radial_gradient(
        self,
        center: [f32; 2],
        radius: impl Into<rune::RadialRadius>,
        stops: impl AsRef<[(f32, Color)]>,
    ) -> El;
    fn t_scrim(self, angle: f32, stops: impl AsRef<[(f32, Color)]>) -> El;
    fn t_soft_scrim(self, angle: f32, stops: impl AsRef<[(f32, Color)]>) -> El;
    fn t_scroll_edge_fade(self, width: f32) -> El;
    fn t_clip_rounded(self, radius: f32) -> El;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum GradAxis {
    TopToBottom,
    BottomToTop,
    LeftToRight,
    RightToLeft,
}

fn grad_axis(angle: f32) -> GradAxis {
    let tau = std::f32::consts::TAU;
    let norm = ((angle % tau) + tau) % tau;
    let q = std::f32::consts::FRAC_PI_4;
    if (norm - std::f32::consts::FRAC_PI_2).abs() <= q {
        GradAxis::LeftToRight
    } else if (norm - std::f32::consts::PI).abs() <= q {
        GradAxis::TopToBottom
    } else if (norm - 3.0 * std::f32::consts::FRAC_PI_2).abs() <= q {
        GradAxis::RightToLeft
    } else {
        GradAxis::BottomToTop
    }
}

fn linear_to_srgb_u8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn sample_stops(stops: &[(f32, Color)], t: f32) -> [u8; 4] {
    let first = stops[0];
    if t <= first.0 {
        return [
            linear_to_srgb_u8(first.1.r),
            linear_to_srgb_u8(first.1.g),
            linear_to_srgb_u8(first.1.b),
            (first.1.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        ];
    }
    for win in stops.windows(2) {
        let (p0, c0) = win[0];
        let (p1, c1) = win[1];
        if t <= p1 {
            let span = (p1 - p0).max(1e-5);
            let u = ((t - p0) / span).clamp(0.0, 1.0);
            let r = c0.r + (c1.r - c0.r) * u;
            let g = c0.g + (c1.g - c0.g) * u;
            let b = c0.b + (c1.b - c0.b) * u;
            let a = c0.a + (c1.a - c0.a) * u;
            return [
                linear_to_srgb_u8(r),
                linear_to_srgb_u8(g),
                linear_to_srgb_u8(b),
                (a.clamp(0.0, 1.0) * 255.0).round() as u8,
            ];
        }
    }
    let last = stops[stops.len() - 1];
    [
        linear_to_srgb_u8(last.1.r),
        linear_to_srgb_u8(last.1.g),
        linear_to_srgb_u8(last.1.b),
        (last.1.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn cached_gradient_pixels(angle: f32, stops: &[(f32, Color)]) -> &'static Pixels {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    type Key = (GradAxis, Vec<(u16, [u16; 4])>);
    static CACHE: OnceLock<Mutex<HashMap<Key, &'static Pixels>>> = OnceLock::new();

    let axis = grad_axis(angle);
    let q = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
    let key: Key = (
        axis,
        stops
            .iter()
            .map(|(p, c)| (q(*p), [q(c.r), q(c.g), q(c.b), q(c.a)]))
            .collect(),
    );
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pixels) = guard.get(&key) {
        return pixels;
    }
    const LEN: usize = 64;
    let mut rgba = Vec::with_capacity(LEN * 4);
    for i in 0..LEN {
        let u = i as f32 / (LEN - 1) as f32;
        let t = match axis {
            GradAxis::TopToBottom | GradAxis::LeftToRight => u,
            GradAxis::BottomToTop | GradAxis::RightToLeft => 1.0 - u,
        };
        rgba.extend_from_slice(&sample_stops(stops, t));
    }
    let (w, h) = match axis {
        GradAxis::TopToBottom | GradAxis::BottomToTop => (1, LEN as u32),
        GradAxis::LeftToRight | GradAxis::RightToLeft => (LEN as u32, 1),
    };
    let pixels = Pixels::new();
    pixels.set(w, h, rgba);
    let leaked: &'static Pixels = Box::leak(Box::new(pixels));
    guard.insert(key, leaked);
    leaked
}

impl TvPaint for El {
    fn t_shadow(self, y: f32, blur: f32, color: Color) -> El {
        if cfg!(feature = "tizen") {
            let _ = (y, blur, color);
            self
        } else {
            self.shadow(y, blur, color)
        }
    }

    fn t_box_shadow(self, shadow: Shadow) -> El {
        if cfg!(feature = "tizen") {
            let _ = shadow;
            self
        } else {
            self.box_shadow(shadow)
        }
    }

    fn t_gradient(self, top: Color, bottom: Color) -> El {
        if cfg!(feature = "tizen") {
            let _ = (top, bottom);
            self
        } else {
            self.gradient(top, bottom)
        }
    }

    fn t_linear_gradient(self, angle: f32, stops: impl AsRef<[(f32, Color)]>) -> El {
        if cfg!(feature = "tizen") {
            let _ = angle;
            let stops = stops.as_ref();
            if let Some((_, first)) = stops.first()
                && first.a >= 0.999
            {
                return self.fill(*first);
            }
            return self;
        }
        self.linear_gradient(angle, stops)
    }

    fn t_radial_gradient(
        self,
        center: [f32; 2],
        radius: impl Into<rune::RadialRadius>,
        stops: impl AsRef<[(f32, Color)]>,
    ) -> El {
        if cfg!(feature = "tizen") {
            let _ = (center, radius, stops);
            self
        } else {
            self.radial_gradient(center, radius, stops)
        }
    }

    fn t_scrim(self, angle: f32, stops: impl AsRef<[(f32, Color)]>) -> El {
        if cfg!(feature = "tizen") {
            let stops = stops.as_ref();
            if stops.len() >= 2 {
                // Stretch (not Fill/cover!): a 1x64 or 64x1 gradient texture must span the
                // full element along its gradient axis without aspect-ratio cropping.
                return self.pixels_fit(
                    cached_gradient_pixels(angle, stops),
                    rune::SurfaceFit::Stretch,
                );
            }
            if let Some((_, strongest)) = stops.iter().max_by(|a, b| a.1.a.total_cmp(&b.1.a)) {
                let mut flat = *strongest;
                flat.a *= 0.62;
                return self.fill(flat);
            }
            return self;
        }
        self.linear_gradient(angle, stops)
    }

    fn t_soft_scrim(self, angle: f32, stops: impl AsRef<[(f32, Color)]>) -> El {
        if cfg!(feature = "tizen") {
            return self.t_scrim(angle, stops);
        }
        self.linear_gradient(angle, stops)
    }

    fn t_scroll_edge_fade(self, width: f32) -> El {
        if cfg!(feature = "tizen") {
            // Scroll edge fade allocates an offscreen FBO pass per scrolled rail on Mali-G51;
            // skip it on Tizen to preserve the strict 1-pass frame invariant.
            return self;
        }
        self.scroll_edge_fade(width)
    }

    fn t_clip_rounded(self, radius: f32) -> El {
        if cfg!(feature = "tizen") {
            // Rounded images and boxes draw their own rounded corners in the 1-pass shader on
            // Tizen; `clip_rounded` allocates an offscreen FBO pass per element on Mali-G51.
            return self;
        }
        self.clip_rounded(radius)
    }
}

/// The focus halo, drawn at the window root so a rail's scroll clip cannot cut it. Four
/// blurred bars form a frame outside the focused poster; the centre stays clear, so the card's
/// artwork is never washed out.
/// The focus ring for the card that holds focus, painted as a sibling of the whole screen.
/// Drawn inside the rail it was clipped: the row has exactly the card's 2 pt less room than the
/// ring. A border on this screen-level box sits just outside the card and cannot be cut by the
/// rail's viewport.
pub fn focus_glow(rect: [f32; 4]) -> El {
    let (x, y, w, h) = (rect[0], rect[1], rect[2], rect[3]);
    let mut glow = el()
        .key("focus-glow")
        .absolute(x - 2.0, y - 2.0)
        .w(w + 4.0)
        .h(h + 4.0)
        .radius(12.0)
        .border(focus_width(), ring())
        .motion(motion::HOVER)
        .no_focus_ring();
    if !is_light() {
        glow = glow.t_box_shadow(Shadow {
            y: 0.0,
            blur: 18.0,
            spread: 0.0,
            color: ring().alpha(0.18),
            inset: false,
            ..Shadow::default()
        });
    }
    glow
}

/// Give a big-screen control the pointer's neutral wash while it holds keyboard focus. Return
/// activation comes from `Cx::press_on_return` (set by the view), not from a highlight colour.
pub fn tv_focus(el: El) -> El {
    if is_big_screen() {
        // The pointer's neutral wash plus the same ring the desktop draws: the wash alone was
        // a 5 % lift, indistinguishable at couch distance.
        el.focus_fill(colors().hover)
            .focus_ring(focus_width(), 8.0, ring())
    } else {
        el
    }
}

static HIGH_CONTRAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_high_contrast(on: bool) {
    HIGH_CONTRAST.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_high_contrast() -> bool {
    HIGH_CONTRAST.load(std::sync::atomic::Ordering::Relaxed)
}

static BIG_SCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The 10-foot presentation flag. The layout itself is scaled by Rune's design height; this
/// only changes the safe margin and lets screens drop pointer-only affordances.
pub fn set_big_screen(on: bool) {
    BIG_SCREEN.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_big_screen() -> bool {
    BIG_SCREEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// The page gutter. A TV keeps 5 % of the width clear for overscan; the desk layout uses 40 pt.
pub fn gutter() -> f32 {
    if is_big_screen() { 48.0 } else { GUTTER }
}

static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_light(light: bool) {
    LIGHT.store(light, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_light() -> bool {
    LIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Text that sits over artwork: one offset copy of the glyphs behind the fill reads as a
/// shadow without the hard rectangle a box shadow draws around a text element. Rune has no
/// glyph-shadow primitive, so the shadow is the same run, blurred, black and slightly lower.
pub fn readable_text(value: impl Into<String>, style: rune::TextStyle, color: Color) -> El {
    shadowed(value.into(), style, color, None)
}

/// The same shadow for a clamped paragraph, used by the detail overview.
pub fn readable_lines(
    value: impl Into<String>,
    style: rune::TextStyle,
    color: Color,
    lines: usize,
) -> El {
    shadowed(value.into(), style, color, Some(lines))
}

fn shadowed(value: String, style: rune::TextStyle, color: Color, lines: Option<usize>) -> El {
    // On a light surface the text is dark, so the dark halo that separates white text
    // from a poster turns into a smudge. Use a light halo there, and keep the black one
    // for the dark theme's white text.
    let shadow_color = if is_light() {
        Color::WHITE.alpha(0.70)
    } else {
        Color::BLACK.alpha(0.80)
    };
    shadowed_with(value, style, color, lines, shadow_color)
}

fn shadowed_with(
    value: String,
    style: rune::TextStyle,
    color: Color,
    lines: Option<usize>,
    shadow_color: Color,
) -> El {
    let mut shadow = text(value.clone()).font(style).color(shadow_color);
    let mut main = text(value).font(style).color(color);
    let mut layer = el().items_start();
    if let Some(lines) = lines {
        shadow = shadow.max_lines(lines).w_full();
        main = main.max_lines(lines).w_full();
        layer = layer.w_full();
    }
    if cfg!(feature = "tizen") {
        // A blur pass per shadowed label is costly on the Tizen TV's GLES stack; a flat offset
        // copy keeps the contrast without another layer. Place the shadow text itself so the
        // wrapper around it is one fewer node to lay out and paint.
        let shadow = if lines.is_some() {
            shadow.w_full()
        } else {
            shadow
        };
        return layer.child(shadow.absolute(0.0, 1.5)).child(main);
    }
    let shadow_layer = el().absolute(0.0, 1.5).w_full().child(shadow).blur(2.0);
    layer.child(shadow_layer).child(main)
}

/// A deterministic two-stop wash for an item without artwork. The seed is the item id, so a
/// card keeps the same colour between frames, and the stops stay low-chroma so white text and
/// the letter mark remain readable.
pub fn palette(seed: &str) -> (Color, Color) {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    seed.hash(&mut hasher);
    let hue = (hasher.finish() % 360) as f32;
    if is_light() {
        (
            rune::color::oklch(0.92, 0.045, hue),
            rune::color::oklch(0.82, 0.04, (hue + 38.0) % 360.0),
        )
    } else {
        (
            rune::color::oklch(0.30, 0.06, hue),
            rune::color::oklch(0.18, 0.045, (hue + 38.0) % 360.0),
        )
    }
}

/// A design token from a CSS-style colour. `hex` returns linear light, which is what Rune's
/// blend path expects; an unreadable token falls back to the surface colour rather than
/// panicking at startup.
fn token_ink(value: &str, fallback: Color) -> Color {
    rune::color::hex(value).unwrap_or(fallback)
}

/// The Nocturne accent: focus edges, progress and one action. Never a surface.
pub fn accent() -> Color {
    if is_light() {
        token_ink("#0284C7", Color::BLACK)
    } else {
        token_ink("#38BDF8", Color::WHITE)
    }
}

pub fn colors() -> Theme {
    let mut theme = tok::theme(!is_light());
    // Graphite, with no accent mixed into a surface. Artwork supplies the colour.
    theme.bg = if is_light() {
        token_ink("#F4F6F8", theme.bg)
    } else {
        token_ink("#0A0C0F", theme.bg)
    };
    theme.card = if is_light() {
        token_ink("#FFFFFF", theme.card)
    } else {
        token_ink("#12161B", theme.card)
    };
    theme.card_border = if is_light() {
        Color::BLACK.alpha(0.10)
    } else {
        Color::WHITE.alpha(0.08)
    };
    theme.separator = theme.card_border;
    theme.text = if is_light() {
        token_ink("#12161B", theme.text)
    } else {
        token_ink("#F4F6F8", theme.text)
    };
    // #98A2AC measures about 5.5:1 on the graphite surface; it is the app's most-used text.
    theme.text_secondary = if is_light() {
        token_ink("#5F6A74", theme.text_secondary)
    } else {
        token_ink("#98A2AC", theme.text_secondary)
    };
    theme.hover = Color::WHITE.alpha(0.10);
    theme.press = Color::WHITE.alpha(0.16);
    if is_light() {
        theme.hover = Color::BLACK.alpha(0.06);
        theme.press = Color::BLACK.alpha(0.10);
    }
    if is_high_contrast() {
        theme.bg = theme.bg.mix(Color::BLACK, 0.55);
        theme.card = theme.card.mix(Color::BLACK, 0.45);
        theme.text = if is_light() {
            Color::BLACK
        } else {
            Color::WHITE
        };
        theme.text_secondary = if is_light() {
            Color::BLACK.alpha(0.82)
        } else {
            Color::WHITE.alpha(0.88)
        };
        theme.card_border = if is_light() {
            Color::BLACK.alpha(0.28)
        } else {
            Color::WHITE.alpha(0.32)
        };
        theme.separator = theme.card_border.alpha(0.62);
        theme.hover = if is_light() {
            Color::BLACK.alpha(0.12)
        } else {
            Color::WHITE.alpha(0.16)
        };
        theme.press = theme.hover.alpha(0.24);
    }
    theme
}

/// Elevation and material for surfaces that float over artwork.
/// Card widths for menus, pickers and sheets. Each one names what the width is for instead of
/// leaving a bare number at the call site, so the app's few intentional sizes stay in one place.
pub mod dialog {
    /// A context menu anchored to a card.
    pub const MENU: f32 = 300.0;
    /// A list picker with one column of rows.
    pub const PICKER: f32 = 360.0;
    /// A picker with a title and a wider row.
    pub const PICKER_WIDE: f32 = 380.0;
    /// A small form: a name, a source, a subtitle result.
    pub const FORM: f32 = 400.0;
    /// A confirmation or a sheet with a few choices.
    pub const SHEET: f32 = 420.0;
    /// A confirmation with a longer body.
    pub const CONFIRM: f32 = 430.0;
    /// The pre-play source and track sheet.
    pub const PREPLAY: f32 = 460.0;
    /// The shortcut sheet.
    pub const SHORTCUTS: f32 = 560.0;
    /// The shortcut sheet on the big screen.
    pub const SHORTCUTS_BIG: f32 = 680.0;
}

pub mod elevation {
    use rune::{Color, El, Shadow};

    use super::TvPaint;

    use super::Theme;

    /// Contact, mid and ambient layers, plus a 1 px inset top edge: a panel keeps an edge on a
    /// bright frame without a black halo. These are the CSS-shaped shadows `El::box_shadow`
    /// stacks (negative spread on the wide layers, as in modern elevation tokens).
    pub fn floating_layers() -> [Shadow; 4] {
        [
            Shadow {
                y: 1.0,
                blur: 2.5,
                spread: 0.0,
                color: Color::BLACK.alpha(0.35),
                ..Shadow::default()
            },
            Shadow {
                y: 6.0,
                blur: 12.0,
                spread: -2.0,
                color: Color::BLACK.alpha(0.38),
                ..Shadow::default()
            },
            Shadow {
                y: 16.0,
                blur: 48.0,
                spread: -6.0,
                color: Color::BLACK.alpha(0.45),
                ..Shadow::default()
            },
            Shadow {
                y: 1.0,
                blur: 0.0,
                spread: 0.0,
                color: Color::WHITE.alpha(0.06),
                inset: true,
                ..Shadow::default()
            },
        ]
    }

    /// [`floating_layers`] on an element. The first four shadows spring, so a panel that
    /// resizes keeps its depth while it moves.
    pub fn floating(mut el: El) -> El {
        for shadow in floating_layers() {
            el = el.t_box_shadow(shadow);
        }
        el
    }

    /// A panel over video: frost what is behind it, tint the frost, then a hairline and
    /// elevation. `El::backdrop_blur` blurs the frame already drawn; four elements may blur in
    /// one frame, so frost the open panel and the control bar, not every menu.
    pub fn frosted(el: El, t: &Theme) -> El {
        let fill = if cfg!(feature = "tizen") {
            // Tizen has no backdrop blur: a translucent fill would let the page underneath read
            // through as a readable second layer, so panels use the solid card surface.
            t.card
        } else {
            t.card.alpha(0.52)
        };
        let mut el = if cfg!(feature = "tizen") {
            el
        } else {
            el.backdrop_blur(16.0)
        };
        el = el
            .fill(fill)
            // A sheen from the top edge reads as glass even when the frame behind is dark;
            // without it the tint on a night scene looks like an opaque panel.
            .t_gradient(Color::WHITE.alpha(0.06), Color::TRANSPARENT)
            .outline(1.0, 0.0, Color::WHITE.alpha(0.12));
        floating(el)
    }

    /// A compact frosted glass pill for hero/detail overlays (1–2 per screen max).
    pub fn frosted_pill(el: El, t: &Theme) -> El {
        let base = if cfg!(feature = "tizen") {
            t.card.alpha(0.92)
        } else if super::is_light() {
            t.card.alpha(0.82)
        } else {
            Color::WHITE.alpha(0.11)
        };
        let border = if super::is_light() {
            Color::BLACK.alpha(0.12)
        } else {
            Color::WHITE.alpha(0.18)
        };
        let el = if cfg!(feature = "tizen") {
            el
        } else {
            el.backdrop_blur(12.0)
        };
        el.fill(base)
            .t_gradient(Color::WHITE.alpha(0.05), Color::TRANSPARENT)
            .outline(1.0, 0.0, border)
    }
}

/// Human-readable label for a Jellyfin library `collectionType`.
pub fn collection_type_label(kind: Option<&str>) -> &'static str {
    match kind {
        Some("movies") => "Movies",
        Some("tvshows") => "TV Shows",
        Some("boxsets") => "Collections",
        Some("livetv") => "Live TV",
        Some("playlists") => "Playlists",
        Some("music") => "Music",
        Some("homevideos") => "Home Videos",
        _ => "Library",
    }
}

/// Normalise URL-encoded device names returned by Jellyfin `/Sessions` (e.g. `HONOR+Magic+V5`).
pub fn clean_device_name(raw: &str) -> String {
    raw.replace("%20", " ")
        .replace('+', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// An uppercase tracked kicker pill with an accent dot, for hero billboards.
pub fn kicker_pill(label: &str, t: &Theme) -> El {
    rune::row()
        .h(22.0)
        .px(9.0)
        .radius(11.0)
        .gap(6.0)
        .center_y()
        .fill(Color::BLACK.alpha(0.42))
        .outline(1.0, 0.0, Color::WHITE.alpha(0.14))
        .child(el().w(6.0).h(6.0).radius(3.0).fill(accent()))
        .child(
            text(label.to_uppercase())
                .font(type_::kicker())
                .color(t.text),
        )
}

/// A rounded accent progress bar over a translucent track.
pub fn progress_bar(width: f32, height: f32, watched: f32) -> El {
    let r = height * 0.5;
    let mut track = rune::row()
        .w(width)
        .h(height)
        .radius(r)
        .fill(Color::WHITE.alpha(0.18));
    if !cfg!(feature = "tizen") {
        track = track.clip_rounded(r);
    }
    track.child(
        el().w((width * watched).clamp(height.min(width), width))
            .h(height)
            .radius(r)
            .fill(accent())
            .motion(motion::PROGRESS),
    )
}

/// Active left-edge accent bar for the selected navigation rail item.
pub fn rail_indicator(expanded: bool) -> El {
    el().absolute(0.0, if expanded { 10.0 } else { 12.0 })
        .w(3.0)
        .h(20.0)
        .radius(1.5)
        .fill(accent())
}

/// Media-specific icon for a Jellyfin library by `collectionType` and name.
pub fn library_icon(kind: Option<&str>, name: &str) -> &'static rune::Icon {
    match kind {
        Some("movies") => &icon::FILM,
        Some("tvshows") => &icon::TV,
        Some("boxsets") => &icon::LAYERS,
        Some("livetv") => &icon::ANTENNA,
        Some("playlists") => &icon::LIST,
        _ if name.to_ascii_lowercase().contains("record") => &icon::RECORD,
        _ => &icon::LIBRARY,
    }
}

/// A unified segmented-control capsule for sort/view toggles.
pub fn segmented_group(children: impl IntoIterator<Item = El>, t: &Theme) -> El {
    rune::row()
        .radius(10.0)
        .padding(3.0)
        .gap(2.0)
        .center_y()
        .fill(t.card)
        .outline(1.0, 0.0, t.card_border)
        .children(children)
}

/// Shared styling for segmented and toolbar pill buttons.
pub fn pill_button_el(key: &str, label: &str, selected: bool, grouped: bool, t: &Theme) -> El {
    el().key(key)
        .role("button")
        .h(if grouped { 26.0 } else { 30.0 })
        .px(10.0)
        .radius(if grouped { 7.0 } else { 8.0 })
        .center()
        .fill(if selected {
            accent()
        } else if grouped {
            Color::TRANSPARENT
        } else {
            Color::WHITE.alpha(0.05)
        })
        .hover(t.hover)
        .motion(motion::CONTROL)
        .focusable(true)
        .focus_visual(2.0)
        .press_scale(0.96)
        .cursor(rune::Cursor::Pointer)
        .child(
            text(label.to_owned())
                .font(type_::label())
                .color(if selected {
                    t.bg
                } else if grouped {
                    t.text_secondary
                } else {
                    t.text
                }),
        )
}

/// Primary hero play/resume label with vector play icon.
pub fn hero_play_button(key: &str, label: &str, t: &Theme) -> El {
    el().key(key)
        .role("button")
        .label(label.to_owned())
        .h(38.0)
        .px(18.0)
        .radius(8.0)
        .center()
        .fill(if is_big_screen() {
            t.text.alpha(0.88)
        } else {
            t.text
        })
        .t_shadow(0.0, 6.0, Color::BLACK.alpha(0.35))
        .hover(t.hover)
        .motion(motion::CONTROL)
        .focusable(true)
        .focus_on_light()
        .press_scale(0.97)
        .cursor(rune::Cursor::Pointer)
        .child(
            rune::row()
                .gap(6.0)
                .center_y()
                .child(rune::icon(&icon::PLAY, 13.0).color(t.bg))
                .child(text(label.to_owned()).font(type_::label()).color(t.bg)),
        )
}

/// State is not accent: availability and request statuses get their own inks, so a blue chip
/// always means "selected" or "actionable".
pub mod status {
    use rune::color::oklch;
    use rune::{Color, El, el, row, text};

    use super::{is_light, type_};

    pub fn success() -> Color {
        tone(0.78, 0.12, 152.0, 0.52)
    }
    pub fn warning() -> Color {
        tone(0.84, 0.11, 78.0, 0.56)
    }
    pub fn danger() -> Color {
        tone(0.76, 0.16, 25.0, 0.55)
    }
    pub fn info() -> Color {
        tone(0.80, 0.07, 245.0, 0.50)
    }
    pub fn neutral() -> Color {
        super::colors().text_secondary
    }

    fn tone(dark_l: f32, chroma: f32, hue: f32, light_l: f32) -> Color {
        oklch(if is_light() { light_l } else { dark_l }, chroma, hue)
    }

    /// A state label inline in a row: a tinted fill with the tone at full strength.
    pub fn pill(label: &str, tone: Color) -> El {
        el().h(20.0)
            .px(7.0)
            .radius(6.0)
            .center()
            .fill(tone.alpha(0.16))
            .child(text(label.to_owned()).font(type_::caption()).color(tone))
    }

    /// The same state over artwork: an opaque chip with a tone dot, so a bright poster cannot
    /// wash the label out.
    pub fn overlay(label: &str, tone: Color) -> El {
        row()
            .h(22.0)
            .px(8.0)
            .gap(5.0)
            .radius(6.0)
            .center_y()
            .fill(Color::BLACK.alpha(0.62))
            .child(el().size(6.0, 6.0).radius(3.0).fill(tone))
            .child(
                text(label.to_owned())
                    .font(type_::caption())
                    .color(Color::WHITE),
            )
    }
}

pub mod icon {
    use rune::Icon;

    pub static HOME: Icon = Icon {
        name: "runefin-home",
        view: 20.0,
        body: r#"<path d="M3 9.5L10 3l7 6.5V17h-5v-4H8v4H3z" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linejoin="round"/>"#,
    };
    pub static SEARCH: Icon = Icon {
        name: "runefin-search",
        view: 20.0,
        body: r#"<circle cx="8.5" cy="8.5" r="5" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M12.2 12.2L17 17" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    };
    pub static REMOTE: Icon = Icon {
        name: "runefin-remote",
        view: 20.0,
        body: r#"<rect x="4" y="2.5" width="12" height="15" rx="3" stroke="currentColor" stroke-width="1.6" fill="none"/><circle cx="10" cy="7" r="1.6" fill="currentColor"/><path d="M7 12h6M7 15h6" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    };
    /// A gamepad outline for the controller controls sheet.
    pub static GAMEPAD: Icon = Icon {
        name: "runefin-gamepad",
        view: 20.0,
        body: r#"<path d="M6.2 6h7.6a4 4 0 0 1 3.8 2.8l.9 3.2a2.3 2.3 0 0 1-4 2l-1.3-1.5H6.8L5.5 14a2.3 2.3 0 0 1-4-2l.9-3.2A4 4 0 0 1 6.2 6z" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linejoin="round"/><path d="M6.5 8.6v2.2M5.4 9.7h2.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><circle cx="13.6" cy="9.1" r=".9" fill="currentColor"/><circle cx="14.8" cy="10.7" r=".9" fill="currentColor"/>"#,
    };
    pub static SETTINGS: Icon = Icon {
        name: "runefin-settings",
        view: 20.0,
        body: r#"<path d="M8.6 2.2h2.8l.5 2a6 6 0 0 1 1.5.6l1.8-1 2 2-1 1.8c.26.47.46.97.6 1.5l2 .5v2.8l-2 .5a6 6 0 0 1-.6 1.5l1 1.8-2 2-1.8-1a6 6 0 0 1-1.5.6l-.5 2H8.6l-.5-2a6 6 0 0 1-1.5-.6l-1.8 1-2-2 1-1.8a6 6 0 0 1-.6-1.5l-2-.5V8.6l2-.5c.14-.53.34-1.03.6-1.5l-1-1.8 2-2 1.8 1c.47-.26.97-.46 1.5-.6z" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linejoin="round"/><circle cx="10" cy="10" r="2.6" stroke="currentColor" stroke-width="1.5" fill="none"/>"#,
    };
    pub static PLAY: Icon = Icon {
        name: "runefin-play",
        view: 20.0,
        body: r#"<path d="M6 4.5l10 5.5-10 5.5z" fill="currentColor"/>"#,
    };
    pub static PAUSE: Icon = Icon {
        name: "runefin-pause",
        view: 20.0,
        body: r#"<rect x="5" y="4" width="3.5" height="12" rx="1" fill="currentColor"/><rect x="11.5" y="4" width="3.5" height="12" rx="1" fill="currentColor"/>"#,
    };
    pub static SEEK_BACK: Icon = Icon {
        name: "runefin-seek-back",
        view: 20.0,
        body: r#"<path d="M10 5L4 10l6 5z" fill="currentColor"/><path d="M16 5l-6 5 6 5z" fill="currentColor"/>"#,
    };
    pub static SEEK_FORWARD: Icon = Icon {
        name: "runefin-seek-forward",
        view: 20.0,
        body: r#"<path d="M10 5l6 5-6 5z" fill="currentColor"/><path d="M4 5l6 5-6 5z" fill="currentColor"/>"#,
    };
    /// Episode stepping: a bar against the edge, then a triangle. Not the double chevron of a
    /// ten-second seek, which is a different action.
    pub static SKIP_PREV: Icon = Icon {
        name: "runefin-skip-prev",
        view: 20.0,
        body: r#"<rect x="4" y="5" width="2.4" height="10" rx="0.8" fill="currentColor"/><path d="M16 5l-7 5 7 5z" fill="currentColor"/>"#,
    };
    pub static SKIP_NEXT: Icon = Icon {
        name: "runefin-skip-next",
        view: 20.0,
        body: r#"<path d="M4 5l7 5-7 5z" fill="currentColor"/><rect x="13.6" y="5" width="2.4" height="10" rx="0.8" fill="currentColor"/>"#,
    };
    pub static VOLUME_HIGH: Icon = Icon {
        name: "runefin-volume-high",
        view: 20.0,
        body: r#"<path d="M3 8h3l4-3v10l-4-3H3z" fill="currentColor"/><path d="M13 7.5a3.5 3.5 0 0 1 0 5M15 5.5a6 6 0 0 1 0 9" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linecap="round"/>"#,
    };
    /// Closed-caption / subtitle speech box.
    pub static SUBTITLES: Icon = Icon {
        name: "runefin-subtitles",
        view: 20.0,
        body: r#"<rect x="2.5" y="4.5" width="15" height="11" rx="2" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M5.5 11.5h3.5M11 11.5h3.5M5.5 8.5h2M9.5 8.5h5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    };
    /// Four corners opening outward; fullscreen.
    pub static EXPAND: Icon = Icon {
        name: "runefin-expand",
        view: 20.0,
        body: r#"<path d="M8 4H4v4M12 4h4v4M8 16H4v-4M16 16h-4v-4" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    /// Four corners closing inward; windowed.
    pub static COLLAPSE: Icon = Icon {
        name: "runefin-collapse",
        view: 20.0,
        body: r#"<path d="M4 8h4V4M16 8h-4V4M4 12h4v4M16 12h-4v4" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    pub static MUTE: Icon = Icon {
        name: "runefin-mute",
        view: 20.0,
        body: r#"<path d="M3 8h3l4-3v10l-4-3H3z" fill="currentColor"/><path d="M13 8l4 4M17 8l-4 4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#,
    };
    /// Settings for the picture, not the app: three sliders. The sidebar's gear stays the app's
    /// settings; a player needs a different shape at a glance.
    pub static TUNE: Icon = Icon {
        name: "runefin-tune",
        view: 20.0,
        body: r#"<path d="M3 6h8M15 6h2M3 14h3M10 14h7" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/><circle cx="13" cy="6" r="1.8" stroke="currentColor" stroke-width="1.6" fill="none"/><circle cx="8" cy="14" r="1.8" stroke="currentColor" stroke-width="1.6" fill="none"/>"#,
    };
    pub static STOP: Icon = Icon {
        name: "runefin-stop",
        view: 20.0,
        body: r#"<rect x="5" y="5" width="10" height="10" rx="1.5" fill="currentColor"/>"#,
    };
    pub static CHEVRON_RIGHT: Icon = Icon {
        name: "runefin-chevron-right",
        view: 20.0,
        body: r#"<path d="M7.5 5l5 5-5 5" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    pub static HEART: Icon = Icon {
        name: "runefin-heart",
        view: 20.0,
        body: r#"<path d="M10 16.5S3.5 12.7 3.5 7.9A3.4 3.4 0 0 1 10 6a3.4 3.4 0 0 1 6.5 1.9c0 4.8-6.5 8.6-6.5 8.6z" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linejoin="round"/>"#,
    };
    pub static FILM: Icon = Icon {
        name: "runefin-film",
        view: 20.0,
        body: r#"<rect x="2.5" y="3.5" width="15" height="13" rx="2" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M6 3.5v13M14 3.5v13" stroke="currentColor" stroke-width="1.6"/>"#,
    };
    pub static TV: Icon = Icon {
        name: "runefin-tv",
        view: 20.0,
        body: r#"<rect x="2.5" y="4" width="15" height="10" rx="2" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M7 17h6M10 14v3" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    };
    pub static LAYERS: Icon = Icon {
        name: "runefin-layers",
        view: 20.0,
        body: r#"<path d="M10 3l7 4-7 4-7-4z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" fill="none"/><path d="M3 11l7 4 7-4M3 15l7 4 7-4" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" fill="none"/>"#,
    };
    pub static ANTENNA: Icon = Icon {
        name: "runefin-antenna",
        view: 20.0,
        body: r#"<circle cx="10" cy="9" r="1.5" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M10 10.5V17M7 13.5h6M5.5 6.5a7 7 0 0 1 9 0M3 4a10.5 10.5 0 0 1 14 0" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" fill="none"/>"#,
    };
    pub static LIST: Icon = Icon {
        name: "runefin-list",
        view: 20.0,
        body: r#"<circle cx="3.5" cy="5.5" r="1" fill="currentColor"/><circle cx="3.5" cy="10" r="1" fill="currentColor"/><circle cx="3.5" cy="14.5" r="1" fill="currentColor"/><path d="M7 5.5h10M7 10h10M7 14.5h7" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
    };
    pub static RECORD: Icon = Icon {
        name: "runefin-record",
        view: 20.0,
        body: r#"<circle cx="10" cy="10" r="6" stroke="currentColor" stroke-width="1.6" fill="none"/><circle cx="10" cy="10" r="2" fill="currentColor"/>"#,
    };
    /// An arrow into a tray: the Downloads page.
    pub static DOWNLOAD: Icon = Icon {
        name: "runefin-download",
        view: 20.0,
        body: r#"<path d="M10 2.8v9.4M6.4 8.8L10 12.4l3.6-3.6" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/><path d="M3.4 13.2v2.6a1.6 1.6 0 0 0 1.6 1.6h10a1.6 1.6 0 0 0 1.6-1.6v-2.6" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/>"#,
    };
    pub static LIBRARY: Icon = Icon {
        name: "runefin-library",
        view: 20.0,
        body: r#"<path d="M3 5.5h5l1.5 2H17v9H3z" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linejoin="round"/>"#,
    };
    pub static COMPASS: Icon = Icon {
        name: "runefin-compass",
        view: 20.0,
        body: r#"<circle cx="10" cy="10" r="7" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M13 7l-1.8 4.2L7 13l1.8-4.2z" stroke="currentColor" stroke-width="1.4" fill="none" stroke-linejoin="round"/>"#,
    };
    pub static BELL: Icon = Icon {
        name: "runefin-bell",
        view: 20.0,
        body: r#"<path d="M10 3.6a4 4 0 0 1 4 4v2.3l1.5 2.6H4.5L6 9.9V7.6a4 4 0 0 1 4-4zM8.4 15a1.6 1.6 0 0 0 3.2 0" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linejoin="round"/>"#,
    };
    pub static ARROW_LEFT: Icon = Icon {
        name: "runefin-arrow-left",
        view: 20.0,
        body: r#"<path d="M15.5 10H5M9.5 5.5L5 10l4.5 4.5" stroke="currentColor" stroke-width="1.7" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    pub static CHECK: Icon = Icon {
        name: "runefin-check",
        view: 20.0,
        body: r#"<path d="M4.5 10.5l3.8 3.8L15.8 6" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    pub static RESTART: Icon = Icon {
        name: "runefin-restart",
        view: 20.0,
        body: r#"<path d="M4.5 9.5a5.8 5.8 0 1 1 1.4 4.2" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round"/><path d="M4.5 5.5v4h4" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    pub static STAR: Icon = Icon {
        name: "runefin-star",
        view: 20.0,
        body: r#"<path d="M10 3.2l2.1 4.3 4.7.7-3.4 3.3.8 4.7-4.2-2.2-4.2 2.2.8-4.7-3.4-3.3 4.7-.7z" stroke="currentColor" stroke-width="1.5" fill="none" stroke-linejoin="round"/>"#,
    };
    pub static STAR_FILLED: Icon = Icon {
        name: "runefin-star-filled",
        view: 20.0,
        body: r#"<path d="M10 3.2l2.1 4.3 4.7.7-3.4 3.3.8 4.7-4.2-2.2-4.2 2.2.8-4.7-3.4-3.3 4.7-.7z" fill="currentColor"/>"#,
    };
    pub static HEART_FILLED: Icon = Icon {
        name: "runefin-heart-filled",
        view: 20.0,
        body: r#"<path d="M10 16.5S3.5 12.7 3.5 7.9A3.4 3.4 0 0 1 10 6a3.4 3.4 0 0 1 6.5 1.9c0 4.8-6.5 8.6-6.5 8.6z" fill="currentColor"/>"#,
    };
    pub static CHEVRON_DOWN: Icon = Icon {
        name: "runefin-chevron-down",
        view: 20.0,
        body: r#"<path d="M5.5 7.5l4.5 5 4.5-5" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
    };
    pub static SLIDERS: Icon = Icon {
        name: "runefin-sliders",
        view: 20.0,
        body: r#"<path d="M3.5 6h13M3.5 14h13" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/><circle cx="7.5" cy="6" r="2" fill="currentColor"/><circle cx="12.5" cy="14" r="2" fill="currentColor"/>"#,
    };
}

#[cfg(test)]
mod tests {
    use super::plain_text;

    #[test]
    fn overviews_lose_their_markup_and_entities() {
        assert_eq!(plain_text("a<br>b &amp; c"), "a b & c");
        assert_eq!(plain_text("<p>One</p><p>Two</p>"), "One Two");
        assert_eq!(plain_text("  spaced\n\tlines  "), "spaced lines");
        assert_eq!(plain_text("Tom &amp; Jerry&#39;s"), "Tom & Jerry's");
    }

    use super::*;

    #[test]
    fn the_text_size_preference_scales_size_and_leading_together() {
        set_text_scale(1.0);
        let base = type_::body();
        set_text_scale(1.15);
        let large = type_::body();
        assert!((large.size - base.size * 1.15).abs() < 0.01);
        assert!((large.line_height - base.line_height * 1.15).abs() < 0.01);
        assert_eq!(type_::card_title().size, type_::CARD_TITLE.size * 1.15);
        set_text_scale(1.0);
        assert_eq!(type_::label().size, type_::LABEL.size);
    }
}
