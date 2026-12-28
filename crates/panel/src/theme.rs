use config::Appearance;
use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Frame, Margin, Shape, Stroke, Ui,
    Visuals,
};
use model::{Probe, Section};
use palette::{Palette, Preset, Rgb, Shade};
use std::cell::RefCell;
use verdict::Severity;

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}

thread_local! {
    static PAL: RefCell<Palette> = RefCell::new(Palette::new(
        Preset::Default,
        Shade::Dark,
        &Default::default(),
    ));
}

fn with<R>(f: impl FnOnce(&Palette) -> R) -> R {
    PAL.with(|p| f(&p.borrow()))
}

pub fn color(c: Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

pub fn bg() -> Color32 {
    with(|p| color(p.bg))
}
pub fn card_fill() -> Color32 {
    with(|p| color(p.card))
}
pub fn card_edge() -> Color32 {
    with(|p| color(p.card_edge))
}
pub fn text() -> Color32 {
    with(|p| color(p.text))
}
pub fn text_weak() -> Color32 {
    with(|p| color(p.text_weak))
}
pub fn ok() -> Color32 {
    with(|p| color(p.ok))
}
pub fn warn() -> Color32 {
    with(|p| color(p.warn))
}
pub fn crit() -> Color32 {
    with(|p| color(p.crit))
}
pub fn upload() -> Color32 {
    with(|p| color(p.upload))
}
pub fn faint() -> Color32 {
    with(|p| color(p.faint))
}
pub fn loss() -> Color32 {
    with(|p| color(p.loss))
}

/// The Theme's Style (spec `tokens/README.md`, Style).
pub fn style() -> palette::Style {
    with(|p| p.style.clone())
}

/// A Style radius in egui's whole points.
pub fn radius() -> CornerRadius {
    CornerRadius::same(with(|p| p.style.corner_radius).round() as u8)
}

/// `color` faded to `alpha`.
pub fn faded(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha * 255.0) as u8)
}

/// The halo the Style's glow draws under a graph line; nothing without a glow.
pub fn line_halo(points: &[egui::Pos2], width: f32, c: Color32) -> Vec<Shape> {
    let glow = style().glow;
    if glow <= 0.0 || points.len() < 2 {
        return Vec::new();
    }
    copies(&LINE_HALO, glow)
        .map(|(offset, opacity)| {
            let moved = points.iter().map(|p| *p + offset).collect();
            Shape::line(moved, Stroke::new(width + glow * 0.25, faded(c, opacity)))
        })
        .collect()
}

/// A painter for the halos of the lines in `clip`, which they may leave.
pub fn halo_painter(ui: &Ui, clip: egui::Rect) -> egui::Painter {
    ui.painter_at(clip.expand(style().glow).intersect(ui.clip_rect()))
}

/// A graph line over its halo. `clip` is the graph's own area.
pub fn line(ui: &Ui, clip: egui::Rect, points: Vec<egui::Pos2>, width: f32, c: Color32) {
    halo_painter(ui, clip).extend(line_halo(&points, width, c));
    ui.painter_at(clip).line(points, Stroke::new(width, c));
}

/// A dot over its halo.
pub fn dot(p: &egui::Painter, center: egui::Pos2, r: f32, c: Color32) {
    let glow = style().glow;
    if glow > 0.0 {
        for (share, opacity) in DOT_HALO {
            p.circle_filled(center, r + glow * share, faded(c, opacity));
        }
    }
    p.circle_filled(center, r, c);
}

/// Copies a halo is made of: distance as a share of the radius, how many around the circle, and
/// each one's opacity. egui has no blur; these sum to a soft falloff. None sits
/// within a pixel of the text at 100% scale, where it would thicken the letters.
const TEXT_HALO: [(f32, u8, f32); 3] = [(0.4, 8, 0.065), (0.7, 10, 0.045), (1.1, 12, 0.03)];
/// A line's, fewer since a graph repeats every point in each: a single wide stroke would cross
/// itself at every peak of a jagged line.
const LINE_HALO: [(f32, u8, f32); 3] = [(0.15, 4, 0.10), (0.45, 6, 0.05), (0.8, 8, 0.025)];
/// A dot's: how far each disc reaches past its edge, and its opacity.
const DOT_HALO: [(f32, f32); 5] = [
    (1.0, 0.06),
    (0.75, 0.08),
    (0.5, 0.11),
    (0.3, 0.15),
    (0.15, 0.2),
];

/// Where each copy in `halo` goes, with its opacity.
fn copies(halo: &[(f32, u8, f32)], radius: f32) -> impl Iterator<Item = (egui::Vec2, f32)> {
    halo.iter().flat_map(move |&(share, count, opacity)| {
        (0..count).map(move |i| {
            let angle = std::f32::consts::TAU * f32::from(i) / f32::from(count);
            (egui::Vec2::angled(angle) * radius * share, opacity)
        })
    })
}

/// Draws the Style's text glow behind every text `ui`'s layer holds so far, each in its own colors.
/// Text on the accent stays plain: its halo would be a dark smudge on the fill.
pub fn glow_text(ui: &Ui) {
    let radius = style().text_glow;
    if radius <= 0.0 {
        return;
    }
    let plain = with(|p| color(p.accent_text));
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(ui.layer_id());
        for i in 0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(i), |s| {
                glow_shape(&mut s.shape, radius, plain);
            });
        }
    });
}

fn glow_shape(shape: &mut Shape, radius: f32, plain: Color32) {
    match shape {
        Shape::Vec(shapes) => {
            for s in shapes {
                glow_shape(s, radius, plain);
            }
        }
        Shape::Text(text) if !text.galley.is_empty() && text_color(text) != plain => {
            // Small letters stand closer together, so a full halo would fill the gaps between them.
            let strength = (text.galley.rows[0].height() / 18.0).min(1.0);
            let mut out: Vec<Shape> = copies(&TEXT_HALO, radius)
                .map(|(offset, opacity)| {
                    let mut copy = text.clone();
                    copy.pos += offset;
                    copy.opacity_factor *= opacity * strength;
                    Shape::Text(copy)
                })
                .collect();
            out.push(Shape::Text(text.clone()));
            *shape = Shape::Vec(out);
        }
        _ => {}
    }
}

/// The color a text starts in.
fn text_color(text: &egui::epaint::TextShape) -> Color32 {
    text.override_text_color.unwrap_or_else(|| {
        match text.galley.job.sections.first().map(|s| s.format.color) {
            Some(c) if c != Color32::PLACEHOLDER => c,
            _ => text.fallback_color,
        }
    })
}

/// Same colors as the Meters so a Tray Icon and its Panel card read as one thing.
pub fn accent(s: Section) -> Color32 {
    with(|p| color(p.section(s)))
}

pub fn series(i: usize) -> Color32 {
    with(|p| color(p.series(i)))
}

/// The user's color for `probe`, else the `i`th series color.
pub fn probe(probe: &Probe, i: usize) -> Color32 {
    with(|p| color(p.probe(&probe.to_string(), i)))
}

pub fn level(s: Section, v: f32) -> Color32 {
    if v >= palette::METER_CRIT {
        crit()
    } else if v >= palette::METER_WARN {
        warn()
    } else {
        accent(s)
    }
}

pub fn severity_color(s: Severity) -> Color32 {
    match s {
        Severity::Ok => ok(),
        Severity::Warn => warn(),
        Severity::Crit => crit(),
    }
}

pub fn window_frame() -> Frame {
    Frame::new().fill(bg()).inner_margin(Margin::same(14))
}

pub fn card(ui: &mut Ui, s: Section, body: impl FnOnce(&mut Ui)) -> egui::Rect {
    card_edged(ui, s, None, body)
}

/// A card whose left edge shows `edge`, as the latency card shows the Verdict's severity
/// (spec `tokens/README.md`, The latency graph).
pub fn card_edged(
    ui: &mut Ui,
    s: Section,
    edge: Option<Color32>,
    body: impl FnOnce(&mut Ui),
) -> egui::Rect {
    let st = style();
    Frame::new()
        .fill(card_fill())
        .stroke(Stroke::new(st.border_width, card_edge()))
        .corner_radius(radius())
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        })
        .response
        .rect
        .pipe(|r| -> egui::Rect {
            let p = ui.painter();
            let y = r.top() + 0.5;
            p.line_segment(
                [
                    egui::pos2(r.left() + 12.0, y),
                    egui::pos2(r.left() + 40.0, y),
                ],
                Stroke::new(2.0, accent(s)),
            );
            if let Some(c) = edge {
                let inset = st.corner_radius.min(r.height() / 2.0);
                p.line_segment(
                    [
                        egui::pos2(r.left() + 1.5, r.top() + inset),
                        egui::pos2(r.left() + 1.5, r.bottom() - inset),
                    ],
                    Stroke::new(3.0, c),
                );
            }
            r
        })
}

/// Segoe UI Variable when present (Windows 11), egui's bundled font otherwise.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    for path in [
        r"C:\Windows\Fonts\SegUIVar.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("system".into(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "system".into());
            break;
        }
    }
    // egui's bundled fonts lack the ↓↑ arrows the NET header and sort marks use; put a symbol
    // font last so any glyph the primary font misses still draws.
    for path in [
        r"C:\Windows\Fonts\seguisym.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("symbols".into(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .push("symbols".into());
            break;
        }
    }
    // Hacker's monospace: Cascadia Mono or Consolas, narrower than egui's bundled Hack.
    for path in [
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("system-mono".into(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "system-mono".into());
            break;
        }
    }
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 4.0);
    });
    apply(ctx, &Appearance::default());
}

fn preview_id() -> egui::Id {
    egui::Id::unique("blinkengraphs-theme-preview")
}

/// Draws the next frame in `p`'s `shade` instead of the chosen Theme; Settings calls this each
/// frame a Theme in its list is hovered, so a Light Theme shows light even in a dark Panel.
pub fn preview(ctx: &egui::Context, p: Preset, shade: Shade) {
    ctx.data_mut(|d| d.insert_temp(preview_id(), (p, shade)));
    ctx.request_repaint();
}

/// The Theme being previewed, which lasts one frame.
pub fn take_preview(ctx: &egui::Context) -> Option<(Preset, Shade)> {
    ctx.data_mut(|d| d.remove_temp::<(Preset, Shade)>(preview_id()))
}

/// Rebuilds colors and visuals when the Appearance or Windows' app theme changes.
pub fn apply(ctx: &egui::Context, a: &Appearance) {
    let system = system_shade(ctx);
    apply_palette(ctx, a.palette(system), a.shade(system));
}

/// Draws `preview` in place of the chosen Theme, but in the chosen Theme's font, text size
/// and border width. Those move the Settings list; if they changed, the hovered row would
/// slide out from under the pointer, end the preview, slide back, and repeat.
pub fn apply_preview(ctx: &egui::Context, chosen: &Appearance, preview: &Appearance) {
    let system = system_shade(ctx);
    let kept = chosen.palette(system).style;
    let mut pal = preview.palette(system);
    pal.style.monospace = kept.monospace;
    pal.style.border_width = kept.border_width;
    apply_palette(ctx, pal, preview.shade(system));
}

fn system_shade(ctx: &egui::Context) -> Shade {
    match ctx.system_theme() {
        Some(egui::Theme::Light) => Shade::Light,
        _ => Shade::Dark,
    }
}

fn apply_palette(ctx: &egui::Context, pal: Palette, shade: Shade) {
    let id = egui::Id::unique("blinkengraphs-palette");
    PAL.with(|p| *p.borrow_mut() = pal.clone());
    if ctx.data(|d| d.get_temp::<Palette>(id)).as_ref() == Some(&pal) {
        return;
    }
    ctx.data_mut(|d| d.insert_temp(id, pal.clone()));
    let light = shade == Shade::Light;
    let mut v = if light {
        Visuals::light()
    } else {
        Visuals::dark()
    };
    v.panel_fill = color(pal.bg);
    v.window_fill = color(pal.bg);
    v.extreme_bg_color = color(pal.field);
    v.faint_bg_color = color(pal.faint);
    // Not override_text_color: it would also cover the selected tab's `accent-text`.
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.fg_stroke.color = color(pal.text);
    }
    // The selected tab and range (spec `surface.accent`).
    v.selection.bg_fill = color(pal.accent);
    v.selection.stroke = Stroke::new(1.0, color(pal.accent_text));
    let r = CornerRadius::same(pal.style.corner_radius.min(8.0).round() as u8);
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
        &mut v.widgets.noninteractive,
    ] {
        w.corner_radius = r;
    }
    v.widgets.inactive.weak_bg_fill = if pal.themed() {
        color(palette::mix(pal.bg, pal.text, 0.1))
    } else if light {
        Color32::from_rgb(0xe4, 0xe7, 0xec)
    } else {
        Color32::from_rgb(0x22, 0x28, 0x33)
    };
    let theme = if light {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    ctx.set_visuals_of(theme, v);
    ctx.set_theme(theme);
    let family = if pal.style.monospace {
        FontFamily::Monospace
    } else {
        FontFamily::Proportional
    };
    let base = egui::Style::default().text_styles;
    let scale = text_size(1.0);
    ctx.all_styles_mut(|s| {
        for (style, font) in s.text_styles.iter_mut() {
            if *style != egui::TextStyle::Monospace {
                font.family = family.clone();
                font.size = base.get(style).map_or(font.size, |b| b.size * scale);
            }
        }
    });
}

/// A text size in the current Theme's font. Monospace glyphs run about a fifth wider than
/// Segoe UI's, so a monospace Theme draws smaller to keep the Panel's lines on one line.
pub fn text_size(size: f32) -> f32 {
    if style().monospace { size * 0.85 } else { size }
}
