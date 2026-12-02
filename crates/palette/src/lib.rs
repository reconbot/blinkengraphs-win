//! Every color blinkengraphs draws with, so Meters, the Strip and the Panel agree.

use model::Section;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Meter fill fractions that turn warn and crit: spec tokens `threshold.meter-warn` and
/// `threshold.meter-crit`. Constants because Meters compare against them every draw;
/// the conformance tests hold them to the spec.
pub const METER_WARN: f32 = 0.6;
pub const METER_CRIT: f32 = 0.85;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(v: u32) -> Self {
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
}

impl From<Rgb> for String {
    fn from(c: Rgb) -> String {
        format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
    }
}

impl TryFrom<String> for Rgb {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        s.strip_prefix('#')
            .filter(|h| h.len() == 6)
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .map(Rgb::hex)
            .ok_or(format!("expected #rrggbb, got {s:?}"))
    }
}

impl Serialize for Rgb {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&String::from(*self))
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Rgb::try_from(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// The background a color sits on: the taskbar for Meters, the Panel's mode for the Panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shade {
    #[default]
    Dark,
    Light,
}

/// A Theme (spec `CONTEXT.md`): a named set of colors. Ids are the spec's file names in
/// `tokens/themes/`; High contrast and Color-blind safe are this app's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Preset {
    #[default]
    #[serde(rename = "blinkengraphs", alias = "default")]
    Default,
    HighContrast,
    /// Okabe–Ito hues, distinguishable with the common color-vision deficiencies.
    ColorBlind,
    Hacker,
    Miami,
    Solarized,
    Kanagawa,
    Nord,
    Everforest,
    CatppuccinFrappe,
}

impl Preset {
    pub const ALL: [Preset; 10] = [
        Preset::Default,
        Preset::HighContrast,
        Preset::ColorBlind,
        Preset::Hacker,
        Preset::Miami,
        Preset::Solarized,
        Preset::Kanagawa,
        Preset::Nord,
        Preset::Everforest,
        Preset::CatppuccinFrappe,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Default => "blinkengraphs",
            Preset::HighContrast => "High contrast",
            Preset::ColorBlind => "Color-blind safe",
            Preset::Hacker => "Hacker",
            Preset::Miami => "Miami",
            Preset::Solarized => "Solarized",
            Preset::Kanagawa => "Kanagawa",
            Preset::Nord => "Nord",
            Preset::Everforest => "Everforest",
            Preset::CatppuccinFrappe => "Catppuccin Frappé",
        }
    }

    /// The spec Theme file, for the Themes the spec ships.
    fn spec_file(self) -> Option<&'static str> {
        Some(match self {
            Preset::Hacker => include_str!("../../../spec/tokens/themes/hacker.tokens.json"),
            Preset::Miami => include_str!("../../../spec/tokens/themes/miami.tokens.json"),
            Preset::Solarized => include_str!("../../../spec/tokens/themes/solarized.tokens.json"),
            Preset::Kanagawa => include_str!("../../../spec/tokens/themes/kanagawa.tokens.json"),
            Preset::Nord => include_str!("../../../spec/tokens/themes/nord.tokens.json"),
            Preset::Everforest => {
                include_str!("../../../spec/tokens/themes/everforest.tokens.json")
            }
            Preset::CatppuccinFrappe => {
                include_str!("../../../spec/tokens/themes/catppuccin-frappe.tokens.json")
            }
            Preset::Default | Preset::HighContrast | Preset::ColorBlind => return None,
        })
    }
}

/// User choices layered over a Preset.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Overrides {
    pub sections: BTreeMap<Section, Rgb>,
    /// Keyed by the Probe's display form, e.g. "icmp 1.1.1.1".
    pub probes: BTreeMap<String, Rgb>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub shade: Shade,
    sections: [Rgb; 5],
    pub upload: Rgb,
    pub loss: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
    pub crit: Rgb,
    series: [Rgb; 8],
    probes: BTreeMap<String, Rgb>,
    pub bg: Rgb,
    pub card: Rgb,
    pub card_edge: Rgb,
    pub faint: Rgb,
    pub field: Rgb,
    pub text: Rgb,
    pub text_weak: Rgb,
    themed: bool,
}

impl Palette {
    pub fn new(preset: Preset, shade: Shade, overrides: &Overrides) -> Self {
        if let Some(file) = preset.spec_file() {
            return Palette::from_theme(file, shade, overrides);
        }
        let light = shade == Shade::Light;
        let h = Rgb::hex;
        let pick = |dark: u32, lite: u32| h(if light { lite } else { dark });
        let (sections, upload, loss, ok, warn, crit, series) = match preset {
            Preset::Default => (
                Section::ALL.map(|x| token(shade, &format!("section.{}", key(x)))),
                token(shade, "section.upload"),
                token(shade, "loss"),
                token(shade, "severity.ok"),
                token(shade, "severity.warn"),
                token(shade, "severity.crit"),
                [
                    token(shade, "section.latency"),
                    token(shade, "section.cpu"),
                    pick(0xf48fb1, 0xc2185b),
                    token(shade, "section.memory"),
                    token(shade, "section.disk"),
                    pick(0xff8a65, 0xd84315),
                    pick(0x4dd0e1, 0x00838f),
                    pick(0xe0e0e0, 0x424242),
                ],
            ),
            Preset::HighContrast => (
                [
                    pick(0x00e5ff, 0x005b9f),
                    pick(0x76ff03, 0x1b5e20),
                    pick(0x82b1ff, 0x0d47a1),
                    pick(0xea80fc, 0x6a1b9a),
                    pick(0xffff00, 0x8d6e00),
                ],
                pick(0xff4081, 0xad1457),
                pick(0xff1744, 0xb71c1c),
                pick(0x00e676, 0x1b5e20),
                pick(0xffab00, 0xbf360c),
                pick(0xff1744, 0xb71c1c),
                [
                    pick(0xffff00, 0x8d6e00),
                    pick(0x00e5ff, 0x005b9f),
                    pick(0xff4081, 0xad1457),
                    pick(0x76ff03, 0x1b5e20),
                    pick(0xea80fc, 0x6a1b9a),
                    pick(0xff9100, 0xbf360c),
                    pick(0x18ffff, 0x006064),
                    pick(0xffffff, 0x000000),
                ],
            ),
            // https://jfly.uni-koeln.de/color/ (Okabe & Ito)
            Preset::ColorBlind => (
                [
                    h(0x56b4e9),
                    h(0x009e73),
                    h(0x0072b2),
                    h(0xcc79a7),
                    pick(0xf0e442, 0xb8860b),
                ],
                h(0xd55e00),
                h(0xd55e00),
                h(0x009e73),
                h(0xe69f00),
                h(0xd55e00),
                [
                    pick(0xf0e442, 0xb8860b),
                    h(0x56b4e9),
                    h(0xcc79a7),
                    h(0x009e73),
                    h(0x0072b2),
                    h(0xe69f00),
                    h(0xd55e00),
                    pick(0xe0e0e0, 0x424242),
                ],
            ),
            _ => unreachable!("spec Themes returned above"),
        };
        let mut p = Palette {
            shade,
            sections,
            upload,
            loss,
            ok,
            warn,
            crit,
            series,
            probes: overrides.probes.clone(),
            bg: token(shade, "surface.background"),
            card: token(shade, "surface.card"),
            card_edge: token(shade, "surface.card-edge"),
            faint: pick(0x202631, 0xeef0f4),
            field: pick(0x0e1116, 0xe8ebf0),
            text: token(shade, "surface.text"),
            text_weak: token(shade, "surface.text-weak"),
            themed: false,
        };
        for (s, c) in &overrides.sections {
            p.sections[index(*s)] = *c;
        }
        p
    }

    /// A spec Theme file (spec `tokens/README.md`, Themes). With a `shade` the Theme lacks it
    /// draws its only appearance, so `shade` on the result is the one actually drawn.
    fn from_theme(file: &str, shade: Shade, overrides: &Overrides) -> Self {
        let theme: serde_json::Value = serde_json::from_str(file).expect("spec theme");
        let name = |s: Shade| if s == Shade::Light { "light" } else { "dark" };
        let other = if shade == Shade::Light {
            Shade::Dark
        } else {
            Shade::Light
        };
        let shade = if theme.get(name(shade)).is_some() {
            shade
        } else {
            other
        };
        let colors = &theme[name(shade)]["color"];
        // A path the Theme lacks takes the blinkengraphs value (spec tokens/README.md).
        let c = |path: &str| {
            path.split('.').fold(colors, |v, k| &v[k])["$value"]
                .as_str()
                .and_then(|h| Rgb::try_from(h.to_string()).ok())
                .unwrap_or_else(|| token(shade, path))
        };
        let sections = Section::ALL.map(|x| c(&format!("section.{}", key(x))));
        let (bg, card, text) = (
            c("surface.background"),
            c("surface.card"),
            c("surface.text"),
        );
        let mut p = Palette {
            shade,
            sections,
            upload: c("section.upload"),
            loss: c("loss"),
            ok: c("severity.ok"),
            warn: c("severity.warn"),
            crit: c("severity.crit"),
            // Probe colors: the Theme's own hues, in the order the default series uses.
            series: [
                c("section.latency"),
                c("section.cpu"),
                c("section.upload"),
                c("section.memory"),
                c("section.disk"),
                c("severity.warn"),
                c("section.network"),
                c("surface.text-weak"),
            ],
            probes: overrides.probes.clone(),
            bg,
            card,
            card_edge: c("surface.card-edge"),
            faint: mix(card, text, 0.05),
            field: if shade == Shade::Light {
                mix(bg, text, 0.05)
            } else {
                mix(bg, Rgb(0, 0, 0), 0.3)
            },
            text,
            text_weak: c("surface.text-weak"),
            themed: true,
        };
        for (s, c) in &overrides.sections {
            p.sections[index(*s)] = *c;
        }
        p
    }

    /// Whether this came from a spec Theme file, whose widget colors the Panel derives
    /// instead of using the blinkengraphs blues.
    pub fn themed(&self) -> bool {
        self.themed
    }

    pub fn section(&self, s: Section) -> Rgb {
        self.sections[index(s)]
    }

    /// A Probe's chosen color, else the `i`th series color.
    pub fn probe(&self, probe: &str, i: usize) -> Rgb {
        self.probes
            .get(probe)
            .copied()
            .unwrap_or(self.series[i % self.series.len()])
    }

    pub fn series(&self, i: usize) -> Rgb {
        self.series[i % self.series.len()]
    }
}

/// `a` moved `t` of the way to `b`.
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn key(s: Section) -> &'static str {
    match s {
        Section::Cpu => "cpu",
        Section::Memory => "memory",
        Section::Network => "network",
        Section::Disk => "disk",
        Section::Latency => "latency",
    }
}

/// A color from the spec's design tokens (spec `tokens/README.md`): the base file is the dark
/// Appearance; in the light one, each color the light file has replaces the base one.
fn token(shade: Shade, path: &str) -> Rgb {
    use std::sync::OnceLock;
    type Tokens = serde_json::Value;
    static BASE: OnceLock<Tokens> = OnceLock::new();
    static LIGHT: OnceLock<Tokens> = OnceLock::new();
    let parse = |s: &str| serde_json::from_str::<Tokens>(s).expect("spec tokens");
    let base = BASE.get_or_init(|| {
        parse(include_str!(
            "../../../spec/tokens/blinkengraphs.tokens.json"
        ))
    });
    let light = LIGHT.get_or_init(|| {
        parse(include_str!(
            "../../../spec/tokens/blinkengraphs.light.tokens.json"
        ))
    });
    let find =
        |t: &'static Tokens| path.split('.').fold(&t["color"], |v, k| &v[k])["$value"].as_str();
    let hex = (shade == Shade::Light)
        .then(|| find(light))
        .flatten()
        .or_else(|| find(base))
        .unwrap_or_else(|| panic!("spec token color.{path} missing"));
    Rgb::try_from(hex.to_string()).unwrap_or_else(|e| panic!("color.{path}: {e}"))
}

fn index(s: Section) -> usize {
    Section::ALL.iter().position(|x| *x == s).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let c = Rgb::try_from("#4fc3f7".to_string()).unwrap();
        assert_eq!(c, Rgb(0x4f, 0xc3, 0xf7));
        assert_eq!(String::from(c), "#4fc3f7");
        assert!(Rgb::try_from("4fc3f7".to_string()).is_err());
    }

    #[test]
    fn overrides_win() {
        let mut o = Overrides::default();
        o.sections.insert(Section::Cpu, Rgb::hex(0x123456));
        o.probes.insert("icmp 1.1.1.1".into(), Rgb::hex(0xabcdef));
        let p = Palette::new(Preset::ColorBlind, Shade::Light, &o);
        assert_eq!(p.section(Section::Cpu), Rgb::hex(0x123456));
        assert_eq!(p.probe("icmp 1.1.1.1", 3), Rgb::hex(0xabcdef));
        assert_eq!(p.probe("icmp 8.8.8.8", 1), p.series(1));
    }

    #[test]
    fn every_theme_draws_its_spec_colors() {
        for p in Preset::ALL {
            for shade in [Shade::Dark, Shade::Light] {
                let pal = Palette::new(p, shade, &Overrides::default());
                assert_ne!(pal.text, pal.bg, "{p:?} {shade:?}");
            }
        }
        let nord = Palette::new(Preset::Nord, Shade::Dark, &Overrides::default());
        assert_eq!(nord.bg, Rgb::hex(0x2e3440));
        assert_eq!(nord.section(Section::Cpu), Rgb::hex(0x88c0d0));
    }

    #[test]
    fn a_dark_only_theme_stays_dark_under_light() {
        let p = Palette::new(Preset::Hacker, Shade::Light, &Overrides::default());
        assert_eq!(p.shade, Shade::Dark);
        let s = Palette::new(Preset::Solarized, Shade::Light, &Overrides::default());
        assert_eq!((s.shade, s.bg), (Shade::Light, Rgb::hex(0xfdf6e3)));
    }

    #[test]
    fn theme_ids_are_the_spec_file_names() {
        let id = |p: Preset| serde_json::to_string(&p).unwrap();
        assert_eq!(id(Preset::Default), "\"blinkengraphs\"");
        assert_eq!(id(Preset::CatppuccinFrappe), "\"catppuccin-frappe\"");
        // Configs written before Themes said "default".
        let old: Preset = serde_json::from_str("\"default\"").unwrap();
        assert_eq!(old, Preset::Default);
    }
}
