//! The update offer, on the Overview and in Settings → Updates (ADR 0044, 0050). A step's
//! label and bar take the space the button and its message had, so nothing below them moves.

use crate::{View, ago, settings::Asked, theme};
use egui::{Align, Layout, RichText, Ui, vec2};
use update::{Bar, Stage, Step};

/// The Overview's offer: folded to its button until What's new opens the change log. Nothing
/// while there is no newer release.
pub(crate) fn notice(ui: &mut Ui, view: &View, open: &mut bool, asked: &mut Asked) {
    if let Some(offer) = view.update {
        offer_box(ui, view.update_step, offer, Some(open), asked);
        ui.add_space(8.0);
    }
}

/// Settings → Updates: the running version, Check for updates and where the last check stands,
/// then the offer with its change log.
pub(crate) fn section(ui: &mut Ui, view: &View, asked: &mut Asked) {
    let step = view.update_step;
    ui.horizontal(|ui| {
        ui.label(version());
        if !view.updates_managed {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(!step.busy(), egui::Button::new("Check for updates"))
                    .on_hover_text("Ask GitHub for the newest release")
                    .clicked()
                {
                    asked.check_update = true;
                }
            });
        }
    });
    if !view.updates_managed {
        status(ui, view);
    }
    if let Some(offer) = view.update {
        offer_box(ui, step, offer, None, asked);
    }
    ui.add_space(6.0);
}

/// One line that is always there: checking, why a check failed, or when the last one was.
fn status(ui: &mut Ui, view: &View) {
    let row = ui.text_style_height(&egui::TextStyle::Body);
    fixed_row(ui, row, |ui| match view.update_step {
        Step::Failed { during, error } if *during == Stage::Check || view.update.is_none() => {
            let title = failed(*during);
            line(
                ui,
                RichText::new(format!("{title}: {error}")).color(theme::crit()),
            );
        }
        Step::Checking => {
            ui.add(egui::Spinner::new().size(row));
            line(ui, RichText::new("Checking for updates…").weak());
        }
        s => {
            let when = match view.update_checked {
                0 => String::new(),
                at => format!("Last checked {}.", ago(view.now.saturating_sub(at) as f64)),
            };
            let text = match s {
                // The daily check can find one after this said so.
                Step::Newest if view.update.is_none() => format!("You're up to date. {when}"),
                _ => when,
            };
            line(ui, RichText::new(text.trim_end()).weak());
        }
    });
}

fn failed(during: Stage) -> &'static str {
    match during {
        Stage::Check => "Couldn't check for updates",
        Stage::Install => "Couldn't update",
    }
}

/// WinUI's InfoBar: a colored edge, a bold title, a message, then its actions. Color is never
/// the only sign; the title says what happened.
/// https://learn.microsoft.com/windows/apps/design/controls/infobar
///
/// With `open`, What's new folds the change log; without it the log always shows.
fn offer_box(
    ui: &mut Ui,
    step: &Step,
    offer: &update::Offer,
    open: Option<&mut bool>,
    asked: &mut Asked,
) {
    let error = match step {
        Step::Failed {
            during: Stage::Install,
            error,
        } => Some(error),
        _ => None,
    };
    let color = if error.is_some() {
        theme::crit()
    } else {
        accent(ui)
    };
    egui::Frame::new()
        .fill(theme::halo(color, 0.12))
        .stroke(egui::Stroke::new(1.0, theme::halo(color, 0.6)))
        .corner_radius(6.0)
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = match error {
                Some(_) => failed(Stage::Install).to_string(),
                None => format!("blinkengraphs {} is available", offer.version),
            };
            ui.add(egui::Label::new(RichText::new(title).strong()).truncate());
            match (error, step.busy(), step.label(&offer.version)) {
                // Why it failed is worth the room it takes.
                (Some(e), ..) => {
                    ui.label(e);
                }
                (None, true, Some(label)) => line(ui, label),
                _ => line(
                    ui,
                    format!(
                        "Downloads {}, then restarts blinkengraphs.",
                        update::mb(offer.size)
                    ),
                ),
            }
            let shown = open.as_deref().copied().unwrap_or(true);
            let button = ui.spacing().interact_size.y.max(
                ui.text_style_height(&egui::TextStyle::Button)
                    + 2.0 * ui.spacing().button_padding.y,
            );
            fixed_row(ui, button, |ui| {
                if step.busy() {
                    let cancel = matches!(step, Step::Downloading { .. });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Cancel, not Stop: nothing is written until the download is whole.
                        // https://learn.microsoft.com/windows/win32/uxguide/progress-bars
                        // Its room is kept in every step, so the bar never changes length.
                        if ui
                            .add_visible(cancel, egui::Button::new("Cancel"))
                            .clicked()
                        {
                            asked.cancel_update = true;
                        }
                        progress(ui, step.bar(), ui.available_width());
                    });
                    return;
                }
                let (label, tip) = match error {
                    Some(_) => ("Try again", "Download, check and install it again"),
                    None => (
                        "Update and restart",
                        "Download it, check its signature and install it",
                    ),
                };
                if ui.add(primary(ui, label)).on_hover_text(tip).clicked() {
                    asked.install_update = true;
                }
                if let Some(open) = open {
                    let mark = if *open { "⌃" } else { "⌄" };
                    if ui.button(format!("What's new {mark}")).clicked() {
                        *open = !*open;
                    }
                }
            });
            if shown {
                change_log(ui, offer, asked);
            }
        });
}

/// Every release since the running one, newest first, then the way to the full notes.
fn change_log(ui: &mut Ui, offer: &update::Offer, asked: &mut Asked) {
    ui.separator();
    for n in &offer.notes {
        // One release's version is already in the title.
        if offer.notes.len() > 1 {
            ui.label(RichText::new(&n.version).strong());
        }
        for g in &n.groups {
            ui.label(RichText::new(&g.title).small().weak());
            for item in &g.items {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label("•");
                    ui.add(egui::Label::new(item).wrap());
                });
            }
        }
        if n.groups.is_empty() {
            ui.label(RichText::new("Maintenance only.").weak());
        }
    }
    if ui
        .button("Release notes on GitHub")
        .on_hover_text(&offer.page)
        .clicked()
    {
        asked.release_notes = true;
    }
}

/// A row exactly `height` tall whatever it holds.
fn fixed_row(ui: &mut Ui, height: f32, body: impl FnOnce(&mut Ui)) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    body(&mut row);
}

/// Text on one line; egui shows the whole of it on hover when it is cut short.
fn line(ui: &mut Ui, text: impl Into<egui::WidgetText>) {
    ui.add(egui::Label::new(text).truncate());
}

/// The Theme's accent: what egui fills a selection with, as the Panel's tabs do.
fn accent(ui: &Ui) -> egui::Color32 {
    ui.visuals().selection.bg_fill
}

/// The one accent-filled button in a group, for the action it exists for.
fn primary(ui: &Ui, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(ui.visuals().selection.stroke.color))
        .fill(accent(ui))
}

/// A determinate bar, or for an unknown end a segment that sweeps the track.
/// https://learn.microsoft.com/windows/apps/design/controls/progress-controls
fn progress(ui: &mut Ui, bar: Bar, width: f32) {
    let fill = accent(ui);
    match bar {
        Bar::None => {}
        Bar::Fill(f) => {
            ui.add(
                egui::ProgressBar::new(f)
                    .desired_width(width)
                    .desired_height(6.0)
                    .fill(fill),
            );
        }
        Bar::Indeterminate => {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(width, 6.0), egui::Sense::hover());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, "Working")
            });
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
            let t = ui.input(|i| i.time) as f32;
            let seg = rect.width() * 0.3;
            let x = rect.left() - seg + (t * 0.8).fract() * (rect.width() + seg);
            let r = egui::Rect::from_x_y_ranges(x..=x + seg, rect.y_range()).intersect(rect);
            painter.rect_filled(r, 3.0, fill);
            ui.ctx().request_repaint();
        }
    }
}

/// The workspace version, which release-please sets for every crate at once.
pub(crate) fn version() -> String {
    format!("blinkengraphs {}", model::VERSION)
}
