//! Usage: screenshots <out_dir> [url_prefix]
//! Writes one PNG per fixture scenario and `index.md` linking them under `url_prefix`.

use fixtures::Scenario;
use model::Section;
use render::{Image, Meter, Status, Taskbar, app_icon, meter};
use std::{fmt::Write, fs, path::PathBuf};
use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

const ZOOM: u32 = 4;
const ICON: u32 = 32;
const TRAY: u32 = 24;
const GAP: u32 = 16;
const TASKBAR: u32 = 48;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(
        args.next()
            .expect("usage: screenshots <out_dir> [url_prefix]"),
    );
    let prefix = args.next().unwrap_or_default();
    fs::create_dir_all(&out).unwrap();

    let mut index = String::from("| Taskbar Strip | |\n|---|---|\n");
    for (file, caption) in strips(&out) {
        writeln!(index, "| {caption} | ![{file}]({prefix}{file}) |").unwrap();
    }
    index.push_str("\n| Panel | |\n|---|---|\n");
    for (file, caption) in panels(&out) {
        writeln!(index, "| {caption} | ![{file}]({prefix}{file}) |").unwrap();
    }
    let busy = fixtures::all().remove(1);
    sheet(&busy).save_png(out.join("tray-icons.png")).unwrap();
    writeln!(
        index,
        "\n**Tray Icons** ({}): the five Meters, then the Menu Icon as app icon and in each Verdict color; actual size on dark and light taskbars, then 4× zoom\n\n![tray-icons]({prefix}tray-icons.png)",
        busy.caption
    )
    .unwrap();
    fs::write(out.join("index.md"), index).unwrap();
}

fn meters(s: &Scenario, px: u32, taskbar: Taskbar) -> Vec<Image> {
    let pal = config::Config::default()
        .appearance
        .taskbar_palette(taskbar);
    let cores = fixtures::per_core(s.cpu.last().copied().unwrap_or(0.0));
    Section::ALL
        .iter()
        .map(|&section| {
            let m = match section {
                Section::Cpu => Meter::Cores(&cores),
                Section::Memory => Meter::Level(&s.memory),
                Section::Disk => Meter::Level(&s.disk),
                Section::Network => Meter::Duplex {
                    down: &s.down,
                    up: &s.up,
                },
                Section::Latency => Meter::Latency(&s.rtt),
            };
            meter(section, &m, px, &pal)
        })
        .chain(
            [
                None,
                Some(Status::Ok),
                Some(Status::Warn),
                Some(Status::Crit),
            ]
            .map(|status| app_icon(px, &pal, status)),
        )
        .collect()
}

fn sheet(s: &Scenario) -> Pixmap {
    let n = Section::ALL.len() as u32 + 4;
    let zoomed = ICON * ZOOM;
    let width = n * zoomed + (n + 1) * GAP;
    let height = 2 * TASKBAR + GAP + zoomed + GAP;
    let mut sheet = Pixmap::new(width, height).unwrap();
    sheet.fill(Color::from_rgba8(0x1b, 0x2a, 0x3a, 0xff));

    let tray_start = width - GAP - n * (TRAY + 8);
    for (row, (taskbar, bg)) in [(Taskbar::Dark, 0x20), (Taskbar::Light, 0xf3)]
        .into_iter()
        .enumerate()
    {
        let y = row as u32 * TASKBAR;
        let mut bar = Pixmap::new(width, TASKBAR).unwrap();
        bar.fill(Color::from_rgba8(bg, bg, bg, 0xff));
        blit(&mut sheet, &bar, 0, y, 1);
        for (i, img) in meters(s, TRAY, taskbar).iter().enumerate() {
            blit(
                &mut sheet,
                img,
                tray_start + i as u32 * (TRAY + 8),
                y + (TASKBAR - TRAY) / 2,
                1,
            );
        }
    }
    for (i, img) in meters(s, ICON, Taskbar::Dark).iter().enumerate() {
        blit(
            &mut sheet,
            img,
            GAP + i as u32 * (zoomed + GAP),
            2 * TASKBAR + GAP,
            ZOOM,
        );
    }
    sheet
}

fn blit(dst: &mut Pixmap, src: &Pixmap, x: u32, y: u32, scale: u32) {
    let paint = PixmapPaint {
        quality: FilterQuality::Nearest,
        ..Default::default()
    };
    let t = Transform::from_row(scale as f32, 0.0, 0.0, scale as f32, x as f32, y as f32);
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, t, None);
}

const NOW: u64 = 1_800_000_000;

fn panels(out: &std::path::Path) -> Vec<(String, String)> {
    use panel::{Range, Tab};
    let mut shots = Vec::new();
    let targets = [
        ("isp-loss", Tab::Overview, Range::Min1),
        ("upload-saturation", Tab::Overview, Range::Min1),
        ("cpu-pinned", Tab::Overview, Range::Min1),
        ("upload-saturation", Tab::System, Range::Min1),
        ("isp-loss", Tab::Network, Range::Min1),
        ("isp-loss", Tab::Network, Range::Hour),
        ("idle", Tab::Settings, Range::Min1),
    ];
    for (name, tab, range) in targets {
        // Settings fits whole under the GPU's 8192 px texture limit at 2x.
        let height = if tab == Tab::Settings { 3800.0 } else { 1080.0 };
        let mut config = config::Config::default();
        if tab == Tab::Settings {
            // Shows the adapter picker, which an empty Probe Group has no row for.
            let url = "trace://1.1.1.1?via=Ethernet".parse().unwrap();
            config.groups[0].probes.push(config::Row::new(url));
        }
        let img = panel_image(name, tab, range, config, height, 2.0, Pose::Still);
        let suffix = if range == Range::Min1 {
            String::new()
        } else {
            format!("-{range:?}")
        };
        let file = format!("panel-{name}-{tab:?}{suffix}.png").to_lowercase();
        img.save(out.join(&file)).unwrap();
        let caption = fixtures::all()
            .into_iter()
            .find(|s| s.name == name)
            .unwrap()
            .caption;
        shots.push((file, format!("{tab:?} · {caption} · {range:?}")));
    }
    let file = "panel-isp-loss-rules.png".to_string();
    let config = config::Config::default();
    let img = panel_image(
        "isp-loss",
        Tab::Overview,
        Range::Min1,
        config,
        1400.0,
        2.0,
        Pose::RulesOpen,
    );
    img.save(out.join(&file)).unwrap();
    shots.push((
        file,
        "Overview · the Verdict unfolded into the rules it checked".into(),
    ));
    let file = "panel-isp-loss-hover.png".to_string();
    let img = panel_image(
        "isp-loss",
        Tab::Overview,
        Range::Min1,
        config::Config::default(),
        1080.0,
        2.0,
        Pose::Hover(egui::pos2(HOVER_X, HOVER_Y)),
    );
    img.save(out.join(&file)).unwrap();
    shots.push((
        file,
        "Overview · hovering a graph marks the values its tooltip reads".into(),
    ));
    let file = "panel-isp-loss-hops-hover.png".to_string();
    let img = panel_image(
        "isp-loss",
        Tab::Network,
        Range::Min1,
        config::Config::default(),
        1080.0,
        2.0,
        Pose::Hover(HOP_HOVER),
    );
    img.save(out.join(&file)).unwrap();
    shots.push((
        file,
        "Network · hovering one hop's graph reads the same round on every hop".into(),
    ));
    let mb = 1 << 20;
    for (file, tab, pose, caption) in [
        (
            "panel-update-overview.png",
            Tab::Overview,
            Pose::Update(update::Step::Idle, false),
            "Overview · a newer release",
        ),
        (
            "panel-update-changes.png",
            Tab::Overview,
            Pose::Update(update::Step::Idle, true),
            "Overview · the change log, from What's new",
        ),
        (
            "panel-update-downloading.png",
            Tab::Overview,
            Pose::Update(
                update::Step::Downloading {
                    got: 5 * mb,
                    size: 9 * mb,
                },
                true,
            ),
            "Overview · the update downloading, with nothing moved",
        ),
    ] {
        let config = config::Config::default();
        let img = panel_image("idle", tab, Range::Min1, config, 1400.0, 2.0, pose);
        img.save(out.join(file)).unwrap();
        shots.push((file.into(), caption.into()));
    }
    for mode in [config::Mode::Dark, config::Mode::Light] {
        shots.push(themes(out, mode));
    }
    shots
}

/// The Overview in every Theme that has the `mode` Appearance, side by side.
fn themes(out: &std::path::Path, mode: config::Mode) -> (String, String) {
    use config::Mode;
    use palette::{Preset, Shade};
    let (w, h, cols, label) = (460u32, 640u32, 4u32, 40u32);
    let shade = if mode == Mode::Light {
        Shade::Light
    } else {
        Shade::Dark
    };
    let choices: Vec<Preset> = Preset::ALL.into_iter().filter(|p| p.has(shade)).collect();
    let rows = (choices.len() as u32).div_ceil(cols);
    let mut sheet = image::RgbaImage::from_pixel(
        cols * w,
        rows * (label + h),
        image::Rgba([0x80, 0x80, 0x80, 0xff]),
    );
    for (i, theme) in choices.iter().enumerate() {
        let mut config = config::Config::default();
        config.appearance.theme = config::Themes::both(*theme);
        config.appearance.mode = mode;
        let img = panel_image(
            "isp-loss",
            panel::Tab::Overview,
            panel::Range::Min1,
            config,
            h as f32,
            1.0,
            Pose::Still,
        );
        let (x, y) = (i as u32 % cols * w, i as u32 / cols * (label + h));
        image::imageops::overlay(
            &mut sheet,
            &name_image(theme.label(), w, label),
            x as i64,
            y as i64,
        );
        image::imageops::overlay(&mut sheet, &img, x as i64, (y + label) as i64);
    }
    let names: Vec<&str> = choices.iter().map(|p| p.label()).collect();
    let which = if mode == Mode::Light { "light" } else { "dark" };
    let file = format!("panel-themes-{which}.png");
    sheet.save(out.join(&file)).unwrap();
    (
        file,
        format!("Themes ({which}), left to right: {}", names.join(", ")),
    )
}

/// A Theme's name, white on the sheet's grey, to sit above its tile.
fn name_image(name: &str, w: u32, h: u32) -> image::RgbaImage {
    let name = name.to_string();
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(w as f32, h as f32))
        .with_pixels_per_point(1.0)
        .with_accessibility_check(false)
        .wgpu()
        .build_ui(move |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, egui::Color32::from_gray(0x80));
            ui.centered_and_justified(|ui| {
                ui.label(
                    egui::RichText::new(&name)
                        .size(20.0)
                        .strong()
                        .color(egui::Color32::WHITE),
                );
            });
        });
    harness.run_steps(2);
    harness.render().expect("wgpu render")
}

/// What a Panel screenshot shows beyond its data.
#[derive(Clone, PartialEq)]
enum Pose {
    Still,
    /// The Verdict unfolded into the rules it checked.
    RulesOpen,
    /// The pointer resting here, in points.
    Hover(egui::Pos2),
    /// A newer release at this step, its change log unfolded or not.
    Update(update::Step, bool),
}

/// A point over the Latency graph in the 460-wide Overview, in points.
const HOVER_X: f32 = 270.0;
const HOVER_Y: f32 = 440.0;
/// A point over the second Hop's graph in the 460-wide Network tab, in points.
const HOP_HOVER: egui::Pos2 = egui::pos2(118.0, 875.0);

fn panel_image(
    name: &str,
    tab: panel::Tab,
    range: panel::Range,
    mut config: config::Config,
    height: f32,
    pixels_per_point: f32,
    pose: Pose,
) -> image::RgbaImage {
    use panel::Panel;
    let mut scene = Scene::new(name, &config);
    let mut panel = Panel::default();
    panel.tab = tab;
    panel.range = range;
    panel.walk_open = pose == Pose::RulesOpen;
    if let Pose::Update(step, open) = &pose {
        scene.update = Some(offer());
        scene.step = step.clone();
        panel.notes_open = *open;
    }
    let mut themed = false;
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(460.0, height))
        .with_pixels_per_point(pixels_per_point)
        .allow_missing_glyphs()
        .with_accessibility_check(false)
        .wgpu()
        .build_ui(|ui| {
            if !themed {
                panel::theme::install(ui.ctx());
                themed = true;
            }
            let view = scene.view();
            panel.show(ui, &view, &mut config);
        });
    harness.run_steps(4);
    if let Pose::Hover(pos) = pose {
        harness.hover_at(pos);
        harness.run_steps(6);
    }
    let img = harness.render().expect("wgpu render");
    drop(harness);
    // As tall as the app would open it: no taller than the tab needs.
    match panel
        .fit_height()
        .map(|h| (h * pixels_per_point).ceil() as u32)
    {
        Some(h) if h < img.height() => {
            image::imageops::crop_imm(&img, 0, 0, img.width(), h).to_image()
        }
        _ => img,
    }
}

/// A newer release, with the notes of the two since the running one.
fn offer() -> update::Offer {
    let notes = |version: &str, title: &str, items: &[&str]| update::Notes {
        version: version.into(),
        groups: vec![update::Group {
            title: title.into(),
            items: items.iter().map(|s| s.to_string()).collect(),
        }],
    };
    update::Offer {
        version: "99.1.0".into(),
        prerelease: false,
        page: "https://github.com/reconbot/blinkengraphs-win/releases".into(),
        msi: String::new(),
        url: String::new(),
        sha256: String::new(),
        size: 9 << 20,
        notes: vec![
            notes(
                "99.1.0",
                "Features",
                &[
                    "A latency graph under each Hop",
                    "The CPU Meter draws one bar per logical CPU",
                ],
            ),
            notes(
                "99.0.1",
                "Bug Fixes",
                &["A tile whose value shrinks to fit keeps its height"],
            ),
        ],
    }
}

/// A fixture scenario as the running app would hold it: History, the Verdict, processes,
/// Episodes and a Public Address.
struct Scene {
    h: history::History,
    verdict: verdict::Verdict,
    path: Option<verdict::path::Path>,
    processes: Vec<model::ProcessRow>,
    episodes: Vec<verdict::Episode>,
    public: [probe::public::Reading; 2],
    adapters: Vec<String>,
    update: Option<update::Offer>,
    step: update::Step,
}

impl Scene {
    fn new(name: &str, config: &config::Config) -> Self {
        let s = fixtures::all()
            .into_iter()
            .find(|s| s.name == name)
            .unwrap();
        let mut h = history::History::open(None, config.history_limits());
        fixtures::populate(&mut h, &s, NOW);
        let seen = engine::Seen {
            net: &engine::Network::default(),
            links: &[],
            captive: None,
        };
        let verdict = engine::diagnose(&h, config, &seen, NOW).unwrap_or_default();
        let path = engine::path(&h, config, &[], NOW);
        let processes = fixtures::processes();
        // The scenario's Findings as Episodes that began two minutes in, as a running app would
        // have them.
        let episodes: Vec<verdict::Episode> = verdict
            .findings
            .iter()
            .filter_map(|f| {
                Some(verdict::Episode {
                    rule: f.rule?,
                    domain: f.domain,
                    severity: f.severity,
                    headline: f.headline.clone(),
                    start: NOW - 120,
                    end: NOW,
                    open: true,
                    link: None,
                })
            })
            .collect();
        // Documentation addresses (RFC 5737, RFC 3849), as the screenshots show no real network.
        let public = [
            probe::public::Reading::Agree {
                address: "198.51.100.7".parse().unwrap(),
                asn: Some("64500".into()),
            },
            probe::public::Reading::Agree {
                address: "2001:db8::7".parse().unwrap(),
                asn: Some("64500".into()),
            },
        ];
        let adapters = vec!["Wi-Fi".to_string(), "Ethernet".to_string()];
        Self {
            h,
            verdict,
            path,
            processes,
            episodes,
            public,
            adapters,
            update: None,
            step: update::Step::Idle,
        }
    }

    fn view(&self) -> panel::View<'_> {
        panel::View {
            history: &self.h,
            findings: &self.verdict.findings,
            walk: &self.verdict.walk,
            path: self.path.as_ref(),
            diagnostics_off: false,
            processes: &self.processes,
            episodes: &self.episodes,
            adapters: &self.adapters,
            links: &[],
            public: Some(&self.public),
            now: NOW,
            elevated: false,
            config_error: None,
            notice: None,
            update: self.update.as_ref(),
            update_step: &self.step,
            update_checked: NOW - 3600,
            updates_managed: false,
        }
    }
}

fn font_bytes() -> Option<Vec<u8>> {
    [
        r"C:\Windows\Fonts\segoeui.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]
    .iter()
    .find_map(|p| fs::read(p).ok())
}

fn strips(out: &std::path::Path) -> Vec<(String, String)> {
    let bytes = font_bytes();
    let font = bytes
        .as_deref()
        .and_then(|b| render::FontRef::try_from_slice(b).ok());
    let config = config::Config::default();
    let scale = 1.5;
    let height = (48.0 * scale) as u32;
    fixtures::all()
        .iter()
        .map(|s| {
            let mut h = history::History::open(None, config::Config::default().history_limits());
            fixtures::populate(&mut h, s, NOW);
            let dark = meters::strip(
                &h,
                &config,
                height,
                scale,
                font.as_ref(),
                Taskbar::Dark,
                NOW,
            );
            let light = meters::strip(
                &h,
                &config,
                height,
                scale,
                font.as_ref(),
                Taskbar::Light,
                NOW,
            );
            let w = dark.width() + (220.0 * scale) as u32;
            let mut bar = Pixmap::new(w, 2 * height).unwrap();
            bar.fill(Color::from_rgba8(0x1c, 0x1c, 0x1c, 0xff));
            let mut lightbar = Pixmap::new(w, height).unwrap();
            lightbar.fill(Color::from_rgba8(0xf3, 0xf3, 0xf3, 0xff));
            blit(&mut bar, &lightbar, 0, height, 1);
            blit(&mut bar, &dark, (40.0 * scale) as u32, 0, 1);
            blit(&mut bar, &light, (40.0 * scale) as u32, height, 1);
            let file = format!("strip-{}.png", s.name);
            bar.save_png(out.join(&file)).unwrap();
            (file, s.caption.to_string())
        })
        .collect()
}
