use crate::{View, theme};
use config::{Adapter, Config, MenuIcon, Mode, ProbeGroup, ProbeView, Surface, TargetRow};
use egui::{RichText, Ui};
use model::Aggregate;
use model::{Probe, Readout, Section, Target};
use palette::{Palette, Preset, Rgb, Shade};

/// What the user asked for that isn't a Config change.
#[derive(Default)]
pub struct Asked {
    /// Every stored row as CSV.
    pub export: bool,
    /// Forget all history; already confirmed.
    pub clear_history: bool,
    pub quit: bool,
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
    group(ui, "Probing", |ui| {
        form(ui, "probing", |ui| {
            row(
                ui,
                "Adapter",
                Some(
                    "Which network the Probes measure; Follow default route tracks the one Windows uses",
                ),
                |ui| {
                    let current = match &config.adapter {
                        Adapter::FollowDefaultRoute => "Follow default route".to_string(),
                        Adapter::Pinned(a) => a.clone(),
                    };
                    egui::ComboBox::from_id_salt("adapter")
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut config.adapter,
                                Adapter::FollowDefaultRoute,
                                "Follow default route",
                            );
                            for a in view.adapters {
                                ui.selectable_value(
                                    &mut config.adapter,
                                    Adapter::Pinned(a.clone()),
                                    a,
                                );
                            }
                        });
                },
            );
        });
        if ui.button("Add Probe Group").clicked() {
            let n = config.groups.len() + 1;
            let mut row = TargetRow::new(Target::from("1.1.1.1".to_string()));
            row.icmp = true;
            config
                .groups
                .push(ProbeGroup::new(format!("Group {n}"), vec![row]));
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
            row(ui, "System metrics", None, |ui| {
                seconds(ui, &mut config.system_interval_ms)
            });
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
                .groups
                .iter()
                .filter(|g| g.enabled)
                .map(|g| g.latency_probes().len() + g.dns_probes().len())
                .sum::<usize>();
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
    group(ui, "Updates", |ui| {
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
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(version()).small().weak());
        });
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

/// The Gateway and System DNS presets, offered under a Target cell while its text matches
/// (`model::target_presets`). The popup is wider than the cell, which is narrow.
fn preset_popup(edit: &egui::Response, text: &str) -> Option<Target> {
    use egui::{Popup, PopupCloseBehavior, SetOpenCommand};
    let presets = model::target_presets(text);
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
        .width(200.0)
        .show(|ui| {
            for p in presets {
                let label = RichText::new(format!("{}    {}", p.name, p.keyword));
                if ui.selectable_label(false, label).clicked() {
                    picked = Some(p.target);
                }
            }
        });
    picked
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

/// One card per Section: which Readouts each Surface shows.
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
            if section == Section::Latency {
                row(
                    ui,
                    "Probe",
                    Some("The Probe the Strip and the Latency Meter show"),
                    |ui| {
                        let all: Vec<Probe> = config
                            .groups
                            .iter()
                            .flat_map(|g| g.latency_probes())
                            .collect();
                        egui::ComboBox::from_id_salt("primary")
                            .selected_text(config.primary.to_string())
                            .show_ui(ui, |ui| {
                                for p in all {
                                    let label = p.to_string();
                                    ui.selectable_value(&mut config.primary, p, label);
                                }
                            });
                    },
                );
            }
        });
        // Only one Surface is on the taskbar at a time, so only its Readouts are offered; the
        // other keeps its own for when the user switches back.
        let strip = config.surface == Surface::TaskbarStrip;
        crate::table_cells(ui, &MONITOR_WIDTHS, false, |i, ui| {
            let h = ["", if strip { "Strip" } else { "Tray icon" }, "Panel"][i];
            ui.label(RichText::new(h).small().weak());
        });
        let c = config.section_mut(section);
        for (ri, r) in Readout::ALL
            .into_iter()
            .filter(|r| r.section() == section)
            .enumerate()
        {
            crate::table_cells(ui, &MONITOR_WIDTHS, ri % 2 == 1, |i, ui| match i {
                0 => {
                    ui.label(r.label());
                }
                1 if strip => toggle(ui, &mut c.strip, r),
                1 => toggle(ui, &mut c.tray, r),
                _ => toggle(ui, &mut c.panel, r),
            });
        }
        if section == Section::Latency {
            ui.add_space(6.0);
            probe_views(ui, config);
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
    let probes: Vec<Probe> = config
        .groups
        .iter()
        .flat_map(|g| g.latency_probes())
        .collect();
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
                    ui.add(egui::Label::new(&key).truncate());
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

fn toggle(ui: &mut Ui, list: &mut Vec<Readout>, m: Readout) {
    let mut on = list.contains(&m);
    if ui.add(egui::Checkbox::without_text(&mut on)).changed() {
        if on {
            list.push(m);
            list.sort_by_key(|x| Readout::ALL.iter().position(|y| y == x));
        } else {
            list.retain(|x| *x != m);
        }
    }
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

// Each row takes two lines, as one didn't fit the Panel: the Target, its label and the remove
// button; then its Probes. TCP and UDP fit a checkbox and a five-digit port.
const NAME_WIDTHS: [f32; 3] = [0.0, 150.0, 16.0];
const WIDTHS: [f32; 7] = [0.0, 32.0, 68.0, 68.0, 30.0, 40.0, 34.0];

fn probe_group(ui: &mut Ui, g: &mut ProbeGroup, remove_group: &mut Option<usize>, gi: usize) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut g.name).desired_width(160.0));
        ui.checkbox(&mut g.enabled, "Enabled");
        if ui.small_button("Remove group").clicked() {
            *remove_group = Some(gi);
        }
    });
    ui.horizontal(|ui| {
        interval(ui, "Latency every", &mut g.latency_ms);
        interval(ui, "DNS", &mut g.dns_ms);
        interval(ui, "Trace", &mut g.trace_ms);
    });
    ui.add_space(4.0);
    crate::table_cells(ui, &WIDTHS, false, |i, ui| {
        let h = ["", "ICMP", "TCP", "UDP", "DNS", "HTTPS", "Trace"][i];
        let text = RichText::new(h).small().weak();
        // Over the checkbox, which starts the TCP and UDP cells.
        let label = if matches!(i, 2 | 3) {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.label(text)
            })
            .inner
        } else {
            ui.label(text)
        };
        match i {
            2 => {
                label.on_hover_text("Tick to time a TCP handshake to the port.");
            }
            5 => {
                label.on_hover_text(
                    "Tick to time a request to https://<target>/: connection, TLS and the server's answer. A certificate the system doesn't trust counts as TLS failed, not as loss.",
                );
            }
            3 => {
                label.on_hover_text(
                    "Tick to send a UDP datagram to the port. A closed port works: the host answers port-unreachable.",
                );
            }
            _ => {}
        }
    });
    let mut remove = None;
    for (ri, row) in g.targets.iter_mut().enumerate() {
        ui.push_id(ri, |ui| {
            // These can't run a Hop Trace or HTTPS: the Gateway's certificate can't be checked,
            // and system-dns has no address.
            let traceable = !matches!(row.target, Target::Gateway | Target::SystemResolver);
            let fill = if ri % 2 == 1 {
                theme::faint()
            } else {
                egui::Color32::TRANSPARENT
            };
            egui::Frame::new()
                .fill(fill)
                .corner_radius(4.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    crate::table_cells(ui, &NAME_WIDTHS, false, |i, ui| match i {
                        0 => {
                            let mut text = row.target.to_string();
                            let edit = ui.add(
                                egui::TextEdit::singleline(&mut text)
                                    .hint_text("Target")
                                    .desired_width(f32::INFINITY),
                            );
                            if edit.changed() {
                                row.target = Target::from(text.clone());
                            }
                            if let Some(t) = preset_popup(&edit, &text) {
                                row.target = t;
                                row.trace = false;
                                row.https = false;
                            }
                        }
                        1 => {
                            let mut text = row.label.clone().unwrap_or_default();
                            let edit = egui::TextEdit::singleline(&mut text)
                                .hint_text("Label")
                                .desired_width(f32::INFINITY);
                            if ui
                                .add(edit)
                                .on_hover_text(
                                    "Names the target in the Panel, such as Cloudflare IPv4.",
                                )
                                .changed()
                            {
                                let t = text.trim();
                                row.label = (!t.is_empty()).then(|| t.to_string());
                            }
                        }
                        _ => {
                            if ui
                                .small_button("×")
                                .on_hover_text("Remove target")
                                .clicked()
                            {
                                remove = Some(ri);
                            }
                        }
                    });
                    crate::table_cells(ui, &WIDTHS, false, |i, ui| match i {
                        1 => {
                            ui.add(egui::Checkbox::without_text(&mut row.icmp));
                        }
                        2 => port(ui, &mut row.tcp, TCP_PORT),
                        3 => port(ui, &mut row.udp, UDP_PORT),
                        4 => {
                            ui.add(egui::Checkbox::without_text(&mut row.dns));
                        }
                        5 => {
                            ui.add_enabled(traceable, egui::Checkbox::without_text(&mut row.https))
                                .on_disabled_hover_text("HTTPS needs an internet target");
                        }
                        6 => {
                            ui.add_enabled(traceable, egui::Checkbox::without_text(&mut row.trace))
                                .on_disabled_hover_text("Hop traces need an internet target");
                        }
                        _ => {}
                    });
                });
        });
    }
    if let Some(i) = remove {
        g.targets.remove(i);
    }
    if ui.small_button("+ Add target").clicked() {
        let mut row = TargetRow::new(Target::from("example.com".to_string()));
        row.icmp = true;
        g.targets.push(row);
    }
}

/// The port a Probe starts on when ticked: HTTPS, and the first port traceroute uses, which
/// is almost always closed and so draws port-unreachable.
const TCP_PORT: u16 = 443;
const UDP_PORT: u16 = 33434;

/// A checkbox turns the Probe on and shows its port beside it; unticking hides the port, which
/// comes back as it was if ticked again this session. A text field with an "off" hint didn't
/// read as an input.
fn port(ui: &mut Ui, value: &mut Option<u16>, default: u16) {
    let remembered = ui.make_persistent_id(("port", default));
    let mut on = value.is_some();
    let mut port = value.unwrap_or_else(|| ui.data(|d| d.get_temp(remembered)).unwrap_or(default));
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        // The theme's 10 pt button padding and 40 pt minimum widget width overflow the column.
        let spacing = ui.spacing_mut();
        spacing.item_spacing.x = 4.0;
        spacing.button_padding = egui::vec2(3.0, 1.0);
        spacing.interact_size.x = 0.0;
        ui.add(egui::Checkbox::without_text(&mut on));
        if on {
            ui.add_sized(
                [ui.available_width(), 18.0],
                egui::DragValue::new(&mut port)
                    .range(1..=u16::MAX)
                    .speed(1.0),
            )
            .on_hover_text("Port. Click to type, or drag.");
        }
    });
    ui.data_mut(|d| d.insert_temp(remembered, port));
    *value = probe_port(on, port);
}

fn probe_port(on: bool, port: u16) -> Option<u16> {
    (on && port > 0).then_some(port)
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

    #[test]
    fn an_unticked_port_measures_nothing() {
        assert_eq!(probe_port(false, 443), None);
        assert_eq!(probe_port(true, 443), Some(443));
        assert_eq!(probe_port(true, 0), None);
    }

    use egui::accesskit::Role;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn typing_gate_offers_gateway_and_picking_it_saves_gateway() {
        let mut harness = Harness::builder()
            .with_size(egui::vec2(320.0, 240.0))
            .allow_missing_glyphs()
            .with_accessibility_check(false)
            .build_ui_state(
                |ui, target: &mut Target| {
                    let mut text = target.to_string();
                    let edit = ui.add(egui::TextEdit::singleline(&mut text));
                    if edit.changed() {
                        *target = Target::from(text.clone());
                    }
                    if let Some(t) = preset_popup(&edit, &text) {
                        *target = t;
                    }
                },
                Target::from(String::new()),
            );
        harness.run();
        assert!(
            harness.query_by_label_contains("Gateway").is_none(),
            "closed until focused"
        );
        let field = harness.get_by_role(Role::TextInput);
        field.focus();
        field.type_text("gate");
        harness.run();
        assert!(harness.query_by_label_contains("System DNS").is_none());
        harness.get_by_label_contains("Gateway").click();
        harness.run();
        assert_eq!(*harness.state(), Target::Gateway);
        assert_eq!(harness.state().to_string(), "gateway");
        assert!(
            harness.query_by_label_contains("Gateway").is_none(),
            "closes once picked"
        );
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
