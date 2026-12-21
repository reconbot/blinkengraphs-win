use crate::{View, theme};
use config::{Config, MenuIcon, Mode, ProbeGroup, ProbeView, Row, Surface};
use egui::{RichText, Ui};
use model::Aggregate;
use model::{Family, Probe, Role, Section, Series, Target};
use palette::{Palette, Preset, Rgb, Shade};

/// What the user asked for that isn't a Config change.
#[derive(Default)]
pub struct Asked {
    /// Every stored row as CSV.
    pub export: bool,
    /// Forget all history; already confirmed.
    pub clear_history: bool,
    /// Open Windows Settings' Startup apps page.
    pub startup_apps: bool,
    pub quit: bool,
    /// Ask GitHub for the newest release now.
    pub check_update: bool,
    pub install_update: bool,
    pub cancel_update: bool,
    pub release_notes: bool,
}

/// The running version and Check for updates; then the release found, as an info bar with
/// one button, or the step under way, as a label over one progress bar, or why it failed,
/// with Try again (ADR 0044).
pub(crate) fn updates(ui: &mut Ui, view: &View, asked: &mut Asked) {
    let step = view.update_step;
    ui.horizontal(|ui| {
        ui.label(version());
        if !view.updates_managed && !step.busy() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Check for updates")
                    .on_hover_text("Ask GitHub for the newest release")
                    .clicked()
                {
                    asked.check_update = true;
                }
            });
        }
    });
    let version = view.update.map_or("the update", |o| o.version.as_str());
    match step {
        update::Step::Failed { during, error } => {
            let title = match during {
                update::Stage::Check => "Couldn't check for updates",
                update::Stage::Install => "Couldn't update",
            };
            info_bar(ui, theme::crit(), title, error, |ui| {
                if ui.button("Try again").clicked() {
                    match during {
                        update::Stage::Check => asked.check_update = true,
                        update::Stage::Install => asked.install_update = true,
                    }
                }
                if view.update.is_some() && ui.link("Release notes").clicked() {
                    asked.release_notes = true;
                }
            });
        }
        s if s.busy() => {
            if let Some(l) = s.label(version) {
                ui.label(l);
            }
            ui.horizontal(|ui| {
                let cancel = matches!(s, update::Step::Downloading { .. });
                let w = ui.available_width() - if cancel { 70.0 } else { 0.0 };
                progress(ui, s.bar(), w);
                // Cancel, not Stop: nothing is written until the download is whole.
                // https://learn.microsoft.com/windows/win32/uxguide/progress-bars
                if cancel && ui.button("Cancel").clicked() {
                    asked.cancel_update = true;
                }
            });
        }
        s => {
            if let Some(offer) = view.update {
                let what = if offer.prerelease {
                    "A prerelease. "
                } else {
                    ""
                };
                let body = format!(
                    "{what}Downloads {}, checks its signature, then restarts blinkengraphs.",
                    update::mb(offer.size)
                );
                let title = format!("blinkengraphs {} is available", offer.version);
                info_bar(ui, accent(ui), &title, &body, |ui| {
                    if ui
                        .add(primary(ui, "Update and restart"))
                        .on_hover_text("Download, check and install it")
                        .clicked()
                    {
                        asked.install_update = true;
                    }
                    if ui.link("Release notes").clicked() {
                        asked.release_notes = true;
                    }
                });
            } else if let Some(l) = s.label(version) {
                ui.label(RichText::new(l).weak());
            }
        }
    }
    ui.add_space(GAP);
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

/// WinUI's InfoBar: a colored edge, a bold title, a message, then its actions. Color is never
/// the only sign; the title says what happened.
/// https://learn.microsoft.com/windows/apps/design/controls/infobar
fn info_bar(
    ui: &mut Ui,
    color: egui::Color32,
    title: &str,
    message: &str,
    actions: impl FnOnce(&mut Ui),
) {
    egui::Frame::new()
        .fill(theme::halo(color, 0.12))
        .stroke(egui::Stroke::new(1.0, theme::halo(color, 0.6)))
        .corner_radius(6.0)
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).strong());
            ui.label(message);
            ui.horizontal(actions);
        });
}

/// A determinate bar, or for an unknown end a segment that sweeps the track.
/// https://learn.microsoft.com/windows/apps/design/controls/progress-controls
fn progress(ui: &mut Ui, bar: update::Bar, width: f32) {
    let fill = accent(ui);
    match bar {
        update::Bar::None => {}
        update::Bar::Fill(f) => {
            ui.add(
                egui::ProgressBar::new(f)
                    .desired_width(width)
                    .desired_height(6.0)
                    .fill(fill),
            );
        }
        update::Bar::Indeterminate => {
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

/// Starting at sign-in is Windows' own switch over the installer's Run value (ADR 0041).
fn startup(ui: &mut Ui, asked: &mut Asked) {
    ui.label("Whether blinkengraphs starts when you sign in is set in Windows Settings › Apps › Startup.");
    if ui.button("Open Startup apps").clicked() {
        asked.startup_apps = true;
    }
}

/// Returns true when `config` changed.
pub fn show(ui: &mut Ui, config: &mut Config, view: &View, asked: &mut Asked) -> bool {
    let before = config.clone();

    heading(ui, "Look");
    group(ui, "Theme", |ui| {
        form(ui, "theme", |ui| {
            row(ui, "Panel", Some("Light or dark for the Panel"), |ui| {
                mode_radios(ui, &mut config.appearance.mode)
            });
            for (label, shade) in [("Light Theme", Shade::Light), ("Dark Theme", Shade::Dark)] {
                let tip = if shade == Shade::Light {
                    "Drawn when the Panel or taskbar is light. Hover a Theme in the list to preview it"
                } else {
                    "Drawn when the Panel or taskbar is dark. Hover a Theme in the list to preview it"
                };
                row(ui, label, Some(tip), |ui| {
                    theme_picker(ui, config, label, shade)
                });
            }
            row(
                ui,
                "Graph values",
                Some("How each point of a history graph sums up the samples it covers"),
                |ui| {
                    egui::ComboBox::from_id_salt("graph_aggregate")
                        .selected_text(config.graph_aggregate.label())
                        .show_ui(ui, |ui| {
                            for a in Aggregate::ALL {
                                ui.selectable_value(&mut config.graph_aggregate, a, a.label());
                            }
                        });
                },
            );
        });
    });
    group(ui, "Taskbar", |ui| {
        form(ui, "taskbar", |ui| {
            row(ui, "Show", None, |ui| {
                ui.radio_value(&mut config.surface, Surface::TaskbarStrip, "Strip");
                ui.radio_value(&mut config.surface, Surface::TrayIcons, "Tray Icons");
            });
            row(
                ui,
                "Tray icon",
                Some("The one icon kept beside the Strip; it opens the Panel"),
                |ui| {
                    ui.add_enabled_ui(config.surface == Surface::TaskbarStrip, |ui| {
                        egui::ComboBox::from_id_salt("menu_icon")
                            .selected_text(config.menu_icon.label())
                            .show_ui(ui, |ui| {
                                let choices = [MenuIcon::App, MenuIcon::Verdict]
                                    .into_iter()
                                    .chain(Section::ALL.map(MenuIcon::Meter));
                                for m in choices {
                                    ui.selectable_value(&mut config.menu_icon, m, m.label());
                                }
                            })
                            .response
                            .on_disabled_hover_text(
                                "With Tray Icons, each Section has its own icon",
                            );
                    });
                },
            );
            row(
                ui,
                "Light or dark",
                Some(
                    "System matches the taskbar's own light or dark, which Windows sets apart from apps",
                ),
                |ui| mode_radios(ui, &mut config.appearance.taskbar),
            );
        });
    });

    heading(ui, "Sections");
    for section in Section::ALL {
        ui.push_id(("monitor", section), |ui| monitor(ui, config, section));
    }

    heading(ui, "Network");
    group(ui, "Diagnostics", |ui| diagnostics(ui, config, view));
    group(ui, "Probe Groups", |ui| {
        ui.label(
            RichText::new("Your own Probes, as URLs such as tcp://example.com:22 or https://example.com/. The Verdict reads only Diagnostics.")
                .small()
                .weak(),
        );
        if ui.button("Add Probe Group").clicked() {
            let n = config.groups.len() + 1;
            config.groups.push(ProbeGroup::new(format!("Group {n}")));
        }
    });
    let mut remove_group = None;
    for (gi, g) in config.groups.iter_mut().enumerate() {
        ui.push_id(("group", gi), |ui| {
            group(ui, "Probe Group", |ui| {
                probe_group(ui, g, &mut remove_group, gi)
            });
        });
    }
    if let Some(i) = remove_group {
        config.groups.remove(i);
    }

    heading(ui, "App");
    group(ui, "Panel", |ui| {
        form(ui, "panel", |ui| {
            row(ui, "Hotkey", Some("Opens and closes the Panel"), |ui| {
                ui.add(egui::TextEdit::singleline(&mut config.hotkey).desired_width(140.0));
            });
            row(ui, "Height", None, |ui| {
                let dragged = config.panel_height.is_some();
                ui.label(
                    RichText::new(if dragged {
                        "as you dragged it"
                    } else {
                        "default; drag the Panel's top or bottom edge"
                    })
                    .weak(),
                );
                if dragged && ui.small_button("Reset").clicked() {
                    config.panel_height = None;
                }
            });
        });
    });
    group(ui, "Sampling", |ui| {
        form(ui, "sampling", |ui| {
            row(
                ui,
                "Process list",
                Some("Only while the Panel is open"),
                |ui| seconds(ui, &mut config.process_interval_ms),
            );
        });
        ui.checkbox(
            &mut config.pause_when_idle,
            "Pause while locked or the screen saver runs",
        );
    });
    group(ui, "History", |ui| {
        form(ui, "history", |ui| {
            row(
                ui,
                "Keep for",
                Some("How far back the All range reaches"),
                |ui| {
                    ui.add(
                        egui::DragValue::new(&mut config.history.archive_days)
                            .range(1..=config::HistoryConfig::MAX_DAYS)
                            .suffix(" days"),
                    );
                },
            );
        });
        let series = model::Metric::ALL.len()
            + config
                .scheduled()
                .iter()
                .filter(|s| !s.probe.is_local())
                .count();
        let measured = view.history.storage();
        let estimate = history::estimate_bytes(
            series,
            &config.history_limits(),
            config.history.archive_days,
            measured,
        );
        let mut text = format!(
            "About {} on disk for {series} series: 24 hours at 5 minutes, 7 days hourly, then daily.",
            verdict::bytes(estimate as f64)
        );
        if let Some(s) = measured {
            text.push_str(&format!(" Using {} now.", verdict::bytes(s.bytes as f64)));
        }
        ui.label(RichText::new(text).small().weak());
        ui.add_space(GAP);
        ui.horizontal(|ui| {
            if ui
                .button("Export all…")
                .on_hover_text(
                    "Every stored 5-minute, hourly and daily row of every series, as CSV or JSON Lines, wherever you choose. `blinkengraphs export` filters by time, series and resolution",
                )
                .clicked()
            {
                asked.export = true;
            }
            if let Some(n) = view.notice {
                ui.label(RichText::new(n).small().weak());
            }
        });
    });
    group(ui, "Startup", |ui| startup(ui, asked));
    group(ui, "Updates", |ui| {
        updates(ui, view, asked);
        ui.add_enabled_ui(!view.updates_managed, |ui| {
            let mut check = config.updates.check && !view.updates_managed;
            ui.checkbox(&mut check, "Check GitHub for a newer release daily");
            if !view.updates_managed {
                config.updates.check = check;
            }
            ui.add_enabled(
                check,
                egui::Checkbox::new(
                    &mut config.updates.prereleases,
                    "Include prereleases (a build of every change)",
                ),
            );
        });
        if view.updates_managed {
            ui.label(RichText::new("Turned off by your organization's policy.").weak());
        }
    });
    group(ui, "Start over", |ui| {
        if confirmed(
            ui,
            "Clear history",
            "Delete every recorded measurement? Graphs start empty. This can't be undone.",
            "Delete history",
        ) {
            asked.clear_history = true;
        }
        ui.add_space(GAP);
        if confirmed(
            ui,
            "Reset settings",
            "Put every setting back to its default, including colors, Probes and the Panel's height? History is kept.",
            "Reset settings",
        ) {
            *config = Config::default();
        }
    });
    ui.add_space(GAP);
    ui.horizontal(|ui| {
        if ui
            .button("Quit blinkengraphs")
            .on_hover_text(
                "Closes the Strip, the tray icons and the Panel until you start it again",
            )
            .clicked()
        {
            asked.quit = true;
        }
    });
    ui.add_space(GAP * 2.0);

    *config != before
}

/// The space between rows, and between a card's title and its first row.
const GAP: f32 = 6.0;
/// Every card's labels share one column width, so controls line up down the page.
const LABEL_WIDTH: f32 = 104.0;

/// A page-level heading over a run of cards.
fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(GAP);
    ui.label(RichText::new(text.to_uppercase()).small().strong().weak());
    ui.add_space(GAP / 2.0);
}

/// A card's labelled rows: labels in one fixed column, controls beside them.
fn form(ui: &mut Ui, id: &str, body: impl FnOnce(&mut Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .min_col_width(LABEL_WIDTH)
        .spacing([8.0, GAP])
        .show(ui, body);
}

/// One row of a [`form`]; the hint shows when the label is hovered.
fn row(ui: &mut Ui, label: &str, hint: Option<&str>, controls: impl FnOnce(&mut Ui)) {
    let l = ui.label(label);
    if let Some(h) = hint {
        l.on_hover_text(h);
    }
    ui.horizontal(controls);
    ui.end_row();
}

fn mode_radios(ui: &mut Ui, mode: &mut Mode) {
    ui.radio_value(mode, Mode::System, "System");
    ui.radio_value(mode, Mode::Light, "Light");
    ui.radio_value(mode, Mode::Dark, "Dark");
}

fn theme_picker(ui: &mut Ui, config: &mut Config, id: &str, shade: Shade) {
    let preset = config.appearance.theme.get_mut(shade);
    egui::ComboBox::from_id_salt(id)
        .selected_text(preset.label())
        .width(150.0)
        .height(600.0)
        .show_ui(ui, |ui| {
            for p in Preset::ALL.into_iter().filter(|p| p.has(shade)) {
                let row = ui.horizontal(|ui| {
                    swatches(ui, p, shade);
                    ui.selectable_value(preset, p, p.label())
                });
                // Hovering a Theme draws the whole Panel and taskbar in it until the pointer leaves.
                if row.response.hovered() || row.inner.hovered() {
                    crate::theme::preview(ui.ctx(), p, shade);
                }
            }
        });
    swatches(ui, *preset, shade);
}

/// The Gateway and System DNS URLs, offered under a URL cell while its text matches
/// (`model::probe_presets`). The popup is wider than the cell, which is narrow.
fn preset_popup(edit: &egui::Response, text: &str) -> Option<&'static str> {
    use egui::{Popup, PopupCloseBehavior, SetOpenCommand};
    let presets = model::probe_presets(text);
    let open = if presets.is_empty() {
        Some(SetOpenCommand::Bool(false))
    } else if edit.gained_focus() || edit.changed() {
        Some(SetOpenCommand::Bool(true))
    } else {
        None
    };
    let mut picked = None;
    Popup::from_response(edit)
        .open_memory(open)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .width(220.0)
        .show(|ui| {
            for p in presets {
                let label = RichText::new(format!("{}    {}", p.name, p.url));
                if ui.selectable_label(false, label).clicked() {
                    picked = Some(p.url);
                }
            }
        });
    picked
}

/// A Probe URL field. The text is kept while it is being typed; each edit that parses and
/// passes `check` becomes the URL, and the field shows the canonical form once it loses focus
/// (spec `rules/probe.md`, Normalizing). Returns the error to show, if any.
fn url_field(ui: &mut Ui, url: &mut Probe, check: &dyn Fn(&Probe) -> Option<String>) {
    let id = ui.make_persistent_id("url-text");
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| url.to_string());
    let edit = ui.add(
        egui::TextEdit::singleline(&mut text)
            .hint_text("icmp://host")
            .desired_width(f32::INFINITY),
    );
    if let Some(u) = preset_popup(&edit, &text) {
        text = u.to_string();
    }
    let error = match text.trim().parse::<Probe>() {
        Ok(p) => match check(&p) {
            None => {
                if p != *url {
                    *url = p;
                }
                None
            }
            e => e,
        },
        Err(e) => Some(e),
    };
    if edit.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    if let Some(e) = error.filter(|_| edit.has_focus() || edit.lost_focus()) {
        edit.on_hover_text(&e);
        ui.label(RichText::new(e).small().color(theme::crit()));
    }
}

/// A button that asks before it acts: the first click shows `question` with `yes` and Cancel
/// beneath it, and only `yes` returns true.
fn confirmed(ui: &mut Ui, label: &str, question: &str, yes: &str) -> bool {
    let id = ui.make_persistent_id(("confirm", label));
    let asking = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let mut done = false;
    if !asking {
        if ui.button(label).clicked() {
            ui.data_mut(|d| d.insert_temp(id, true));
        }
        return false;
    }
    ui.label(question);
    ui.horizontal(|ui| {
        let warn = theme::crit();
        if ui.button(RichText::new(yes).color(warn).strong()).clicked() {
            done = true;
        }
        if done || ui.button("Cancel").clicked() {
            ui.data_mut(|d| d.insert_temp(id, false));
        }
    });
    done
}

/// The workspace version, which release-please sets for every crate at once.
fn version() -> String {
    format!("blinkengraphs {}", model::VERSION)
}

const MONITOR_WIDTHS: [f32; 3] = [0.0, 64.0, 44.0];
const LATENCY_WIDTHS: [f32; 5] = [0.0, 40.0, 40.0, 40.0, 40.0];

/// Every row, Diagnostics' members first.
fn rows_mut(config: &mut Config) -> impl Iterator<Item = &mut Row> {
    config
        .diagnostics
        .members
        .iter_mut()
        .map(|m| &mut m.row)
        .chain(config.groups.iter_mut().flat_map(|g| g.probes.iter_mut()))
}

/// Turns `s` on or off in a `graph` or `meter` option, writing the list out in full.
fn set_series(
    option: &mut Option<Vec<String>>,
    current: Vec<Series>,
    all: &[Series],
    s: Series,
    on: bool,
) {
    let mut v = current;
    v.retain(|x| *x != s);
    if on {
        v.push(s);
    }
    v.sort_by_key(|x| all.iter().position(|y| y == x));
    *option = Some(v.iter().map(|x| x.name().to_string()).collect());
}

fn series_toggle(ui: &mut Ui, r: &mut Row, s: Series, meter: bool) {
    let all = Series::of(&r.url.scheme);
    let current = if meter { r.meter() } else { r.graph() };
    let mut on = current.contains(&s);
    if ui.add(egui::Checkbox::without_text(&mut on)).changed() {
        let option = if meter {
            &mut r.options.meter
        } else {
            &mut r.options.graph
        };
        set_series(option, current, &all, s, on);
    }
}

/// One card per Section: its color, and which series of its Probes the Meter and the Panel
/// draw (spec `rules/probe.md`, Options).
fn monitor(ui: &mut Ui, config: &mut Config, section: Section) {
    let title = RichText::new(section.label())
        .color(theme::accent(section))
        .strong();
    group(ui, title, |ui| {
        let shade = if ui.visuals().dark_mode {
            Shade::Dark
        } else {
            Shade::Light
        };
        let base = Palette::new(
            config.appearance.theme.get(shade),
            shade,
            &Default::default(),
        )
        .section(section);
        form(ui, "section", |ui| {
            row(ui, "Color", None, |ui| {
                color_row(
                    ui,
                    "",
                    &mut config.appearance.overrides.sections,
                    section,
                    base,
                )
            });
        });
        let meter = if config.surface == Surface::TaskbarStrip {
            "Strip"
        } else {
            "Tray icon"
        };
        if section == Section::Latency {
            crate::table_cells(ui, &LATENCY_WIDTHS, false, |i, ui| {
                let h = ["", meter, "loss", "Panel", "loss"][i];
                ui.label(RichText::new(h).small().weak());
            });
            let rows = rows_mut(config).filter(|r| r.url.scheme.section() == section);
            for (i, r) in rows.enumerate() {
                ui.push_id(("latency", i), |ui| {
                    crate::table_cells(ui, &LATENCY_WIDTHS, i % 2 == 1, |c, ui| match c {
                        0 => {
                            let name = format!("{} {}", r.url.scheme.word(), r.label());
                            ui.add(egui::Label::new(name).truncate())
                                .on_hover_text(r.url.to_string());
                        }
                        1 => series_toggle(ui, r, Series::Latency, true),
                        2 => series_toggle(ui, r, Series::Loss, true),
                        3 => series_toggle(ui, r, Series::Latency, false),
                        _ => series_toggle(ui, r, Series::Loss, false),
                    });
                });
            }
            ui.add_space(6.0);
            probe_views(ui, config);
            return;
        }
        crate::table_cells(ui, &MONITOR_WIDTHS, false, |i, ui| {
            let h = ["", meter, "Panel"][i];
            ui.label(RichText::new(h).small().weak());
        });
        let mut i = 0;
        for r in rows_mut(config).filter(|r| r.url.scheme.section() == section) {
            let prefix = match r.url.to_string() {
                // The default local Probes need no name: the Section names them.
                u if ["cpu://", "memory://", "disk://all", "net://auto"].contains(&u.as_str()) => {
                    String::new()
                }
                _ => format!("{} ", r.label()),
            };
            // `cores` is always on the CPU Meter and never graphed, so it has no row.
            for s in Series::of(&r.url.scheme)
                .into_iter()
                .filter(|s| *s != Series::Cores)
            {
                ui.push_id(("series", i), |ui| {
                    crate::table_cells(ui, &MONITOR_WIDTHS, i % 2 == 1, |c, ui| match c {
                        0 => {
                            ui.label(format!("{prefix}{}", s.label()));
                        }
                        1 => series_toggle(ui, r, s, true),
                        _ => series_toggle(ui, r, s, false),
                    });
                });
                i += 1;
            }
        }
    });
}

/// A color button; picking stores an override, Reset removes it.
fn color_row<K: Ord + Clone>(
    ui: &mut Ui,
    label: &str,
    overrides: &mut std::collections::BTreeMap<K, Rgb>,
    key: K,
    base: Rgb,
) {
    ui.horizontal(|ui| {
        if !label.is_empty() {
            ui.label(label);
        }
        let current = overrides.get(&key).copied().unwrap_or(base);
        let mut rgb = [current.0, current.1, current.2];
        if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
            overrides.insert(key.clone(), Rgb(rgb[0], rgb[1], rgb[2]));
        }
        if overrides.contains_key(&key) && ui.small_button("Reset").clicked() {
            overrides.remove(&key);
        }
    });
}

const VIEW_WIDTHS: [f32; 4] = [0.0, 70.0, 64.0, 56.0];

/// Color, window and aggregate for every latency Probe, as shown in the Panel and the Latency Meter.
fn probe_views(ui: &mut Ui, config: &mut Config) {
    let probes = config.line_probes();
    let shade = if ui.visuals().dark_mode {
        Shade::Dark
    } else {
        Shade::Light
    };
    let plain = Palette::new(
        config.appearance.theme.get(shade),
        shade,
        &Default::default(),
    );
    crate::table_cells(ui, &VIEW_WIDTHS, false, |i, ui| {
        let h = ["Probe", "Color", "Window", "Value"][i];
        ui.label(RichText::new(h).small().weak());
    });
    for (i, p) in probes.iter().enumerate() {
        let key = p.to_string();
        ui.push_id(("view", i), |ui| {
            crate::table_cells(ui, &VIEW_WIDTHS, i % 2 == 1, |c, ui| match c {
                0 => {
                    let name = format!("{} {}", p.scheme.word(), config.probe_name(p));
                    ui.add(egui::Label::new(name).truncate())
                        .on_hover_text(&key);
                }
                1 => color_row(
                    ui,
                    "",
                    &mut config.appearance.overrides.probes,
                    key.clone(),
                    plain.series(i),
                ),
                2 => {
                    let mut v = config.probe_view(p);
                    egui::ComboBox::from_id_salt("window")
                        .width(56.0)
                        .selected_text(ProbeView::window_label(v.window_secs))
                        .show_ui(ui, |ui| {
                            for w in ProbeView::WINDOWS {
                                ui.selectable_value(
                                    &mut v.window_secs,
                                    w,
                                    ProbeView::window_label(w),
                                );
                            }
                        });
                    store(config, &key, v);
                }
                _ => {
                    let mut v = config.probe_view(p);
                    egui::ComboBox::from_id_salt("aggregate")
                        .width(44.0)
                        .selected_text(v.aggregate.label())
                        .show_ui(ui, |ui| {
                            for a in Aggregate::ALL {
                                ui.selectable_value(&mut v.aggregate, a, a.label());
                            }
                        });
                    store(config, &key, v);
                }
            });
        });
    }
}

/// Default views are not written, so the TOML lists only Probes the user changed.
fn store(config: &mut Config, key: &str, v: ProbeView) {
    if v == ProbeView::default() {
        config.probe_views.remove(key);
    } else {
        config.probe_views.insert(key.to_string(), v);
    }
}

fn group(ui: &mut Ui, title: impl Into<RichText>, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new()
        .fill(theme::card_fill())
        .stroke(egui::Stroke::new(1.0, theme::card_edge()))
        .corner_radius(10.0)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = GAP;
            ui.label(title.into().strong());
            body(ui);
        });
    ui.add_space(GAP + 2.0);
}

fn interval(ui: &mut Ui, label: &str, ms: &mut u64) {
    ui.horizontal(|ui| {
        ui.label(label);
        seconds(ui, ms);
    });
}

fn seconds(ui: &mut Ui, ms: &mut u64) {
    let mut secs = *ms as f64 / 1000.0;
    if ui
        .add(
            egui::DragValue::new(&mut secs)
                .range(0.25..=60.0)
                .speed(0.25)
                .suffix(" s"),
        )
        .changed()
    {
        *ms = (secs * 1000.0).round() as u64;
    }
}

const DIAG_WIDTHS: [f32; 3] = [118.0, 0.0, 20.0];

/// Diagnostics: on or off, its interval and Followed Adapter, and each member's URL. A
/// member's role fixes its scheme and family (spec `rules/probe-group.md`, Diagnostics).
fn diagnostics(ui: &mut Ui, config: &mut Config, view: &View) {
    let d = &mut config.diagnostics;
    ui.checkbox(&mut d.enabled, "On")
        .on_hover_text("Off stops every member, and there is no Verdict");
    form(ui, "diagnostics", |ui| {
        row(ui, "Every", Some("Each member's default interval"), |ui| {
            seconds(ui, &mut d.interval_ms)
        });
        row(
            ui,
            "Adapter",
            Some(
                "Which network Diagnostics measures; Follow default route tracks the one Windows uses",
            ),
            |ui| {
                let current = d.via().unwrap_or("Follow default route").to_string();
                egui::ComboBox::from_id_salt("via")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut d.via, "auto".into(), "Follow default route");
                        for a in view.adapters {
                            ui.selectable_value(&mut d.via, a.clone(), a);
                        }
                    });
            },
        );
    });
    let defaults = config::defaults::get().diagnostics;
    for (i, m) in d.members.iter_mut().enumerate() {
        ui.push_id(("member", i), |ui| {
            let role = m.role;
            let want = defaults.member(role).row.url.scheme.word();
            crate::table_cells(ui, &DIAG_WIDTHS, i % 2 == 1, |c, ui| match c {
                0 => {
                    ui.add(egui::Label::new(role.label()).truncate());
                }
                1 => url_field(ui, &mut m.row.url, &|p| member_error(role, want, p)),
                _ => {
                    let mut on = m.row.enabled();
                    if ui
                        .add(egui::Checkbox::without_text(&mut on))
                        .on_hover_text("Measure this member")
                        .changed()
                    {
                        m.row.options.enabled = (!on).then_some(false);
                    }
                }
            });
        });
    }
}

/// Why `p` can't fill `role`, whose default URL has scheme `want`.
fn member_error(role: Role, want: &str, p: &Probe) -> Option<String> {
    if p.scheme.word() != want {
        return Some(format!("{} takes a {want}:// URL", role.label()));
    }
    let family = role.family();
    let literal = matches!(p.target, Target::Addr(_));
    if family != Family::Auto && literal && p.family() != family {
        return Some(format!(
            "{} takes an {} address",
            role.label(),
            family.word()
        ));
    }
    None
}

const ROW_WIDTHS: [f32; 4] = [0.0, 110.0, 20.0, 16.0];

fn probe_group(ui: &mut Ui, g: &mut ProbeGroup, remove_group: &mut Option<usize>, gi: usize) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut g.name).desired_width(160.0));
        ui.checkbox(&mut g.enabled, "Enabled");
        if ui.small_button("Remove group").clicked() {
            *remove_group = Some(gi);
        }
    });
    interval(ui, "Every", &mut g.interval_ms);
    ui.add_space(4.0);
    let urls: Vec<Probe> = g.probes.iter().map(|r| r.url.clone()).collect();
    let mut remove = None;
    for (ri, r) in g.probes.iter_mut().enumerate() {
        ui.push_id(ri, |ui| {
            crate::table_cells(ui, &ROW_WIDTHS, ri % 2 == 1, |c, ui| match c {
                0 => url_field(ui, &mut r.url, &|p| {
                    // A group lists a URL once (spec `rules/probe-group.md`, User groups).
                    urls.iter()
                        .position(|u| u == p)
                        .filter(|&i| i != ri)
                        .map(|i| format!("Already listed as row {}", i + 1))
                }),
                1 => {
                    let mut text = r.options.label.clone().unwrap_or_default();
                    let edit = egui::TextEdit::singleline(&mut text)
                        .hint_text("Label")
                        .desired_width(f32::INFINITY);
                    if ui
                        .add(edit)
                        .on_hover_text("Names the Probe in the Panel, such as Office VPN.")
                        .changed()
                    {
                        let t = text.trim();
                        r.options.label = (!t.is_empty()).then(|| t.to_string());
                    }
                }
                2 => {
                    let mut on = r.enabled();
                    if ui.add(egui::Checkbox::without_text(&mut on)).changed() {
                        r.options.enabled = (!on).then_some(false);
                    }
                }
                _ => {
                    if ui.small_button("×").on_hover_text("Remove Probe").clicked() {
                        remove = Some(ri);
                    }
                }
            });
        });
    }
    if let Some(i) = remove {
        g.probes.remove(i);
    }
    if ui.small_button("+ Add Probe").clicked() {
        let mut n = 1;
        let url = loop {
            let u: Probe = format!(
                "icmp://example{}.com",
                if n == 1 { String::new() } else { n.to_string() }
            )
            .parse()
            .expect("a valid URL");
            if !g.probes.iter().any(|r| r.url == u) {
                break u;
            }
            n += 1;
        };
        g.probes.push(Row::new(url));
    }
}

/// A Theme at a glance: its background, accent, then the CPU, MEM, NET and latency colors.
fn swatches(ui: &mut Ui, p: Preset, shade: Shade) {
    let pal = Palette::new(p, shade, &Default::default());
    let colors = [
        pal.bg,
        pal.accent,
        pal.section(Section::Cpu),
        pal.section(Section::Memory),
        pal.section(Section::Network),
        pal.section(Section::Latency),
    ];
    let (rect, _) = ui.allocate_exact_size(egui::vec2(6.0 * 9.0, 12.0), egui::Sense::hover());
    let r = pal.style.corner_radius.min(3.0);
    ui.painter()
        .rect_filled(rect, r, theme::color(pal.card_edge));
    for (i, c) in colors.iter().enumerate() {
        let x = rect.left() + i as f32 * 9.0;
        let cell =
            egui::Rect::from_min_size(egui::pos2(x + 1.0, rect.top() + 1.0), egui::vec2(8.0, 10.0));
        ui.painter().rect_filled(cell, 0.0, theme::color(*c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_the_release_s() {
        let workspace = include_str!("../../../Cargo.toml");
        let want = workspace
            .lines()
            .find_map(|l| l.strip_prefix("version = \""))
            .and_then(|l| l.split('"').next())
            .unwrap();
        assert_eq!(version(), format!("blinkengraphs {want}"));
    }

    use egui::accesskit::Role as A11y;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn typing_gate_offers_gateway_and_picking_it_saves_its_url() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(320.0, 240.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, url: &mut Probe| url_field(ui, url, &|_| None),
                "icmp://1.1.1.1".parse::<Probe>().unwrap(),
            );
        harness.run();
        assert!(
            harness.query_by_label_contains("Gateway").is_none(),
            "closed until focused"
        );
        let field = harness.get_by_role(A11y::TextInput);
        field.focus();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.get_by_role(A11y::TextInput).type_text("gate");
        harness.run();
        assert!(harness.query_by_label_contains("System DNS").is_none());
        harness.get_by_label_contains("Gateway").click();
        harness.run();
        assert_eq!(harness.state().to_string(), "icmp://gateway");
    }

    #[test]
    fn a_member_keeps_its_role_s_scheme_and_family() {
        let p = |u: &str| u.parse::<Probe>().unwrap();
        assert_eq!(
            member_error(Role::IcmpIp4, "icmp", &p("icmp://9.9.9.9")),
            None
        );
        assert_eq!(
            member_error(Role::IcmpIp4, "icmp", &p("icmp://example.com")),
            None,
            "a name takes the role's family on load"
        );
        assert!(member_error(Role::IcmpIp4, "icmp", &p("icmp://[::1]")).is_some());
        assert!(member_error(Role::IcmpIp4, "icmp", &p("tcp://9.9.9.9:53")).is_some());
    }

    #[test]
    fn startup_is_switched_in_windows_settings() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 200.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui_state(|ui, asked: &mut Asked| startup(ui, asked), Asked::default());
        harness.run();
        assert!(!harness.state().startup_apps);
        harness.get_by_label("Open Startup apps").click();
        harness.run();
        assert!(harness.state().startup_apps);
    }

    #[test]
    fn a_confirmed_button_acts_only_after_its_confirmation() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(420.0, 200.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, done: &mut u32| {
                    if confirmed(ui, "Clear history", "Delete it all?", "Delete history") {
                        *done += 1;
                    }
                },
                0u32,
            );
        harness.run();
        harness.get_by_label("Clear history").click();
        harness.run();
        assert_eq!(*harness.state(), 0, "the first click only asks");
        harness.get_by_label("Cancel").click();
        harness.run();
        assert_eq!(*harness.state(), 0);
        assert!(
            harness.query_by_label("Delete history").is_none(),
            "Cancel closes it"
        );
        harness.get_by_label("Clear history").click();
        harness.run();
        harness.get_by_label("Delete history").click();
        harness.run();
        assert_eq!(*harness.state(), 1, "confirming acts once");
        assert!(harness.query_by_label("Delete history").is_none());
    }
}
