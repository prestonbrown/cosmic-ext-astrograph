//! Colors and font from the active COSMIC theme, read straight from its settings files. Anything missing or
//! unreadable falls back to the dark theme's defaults.

use serde::Deserialize;
use std::path::Path;

/// 8-bit sRGB.
pub type Rgb = [u8; 3];

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// The border around the selection.
    pub accent: Rgb,
    /// Behind the size label.
    pub panel: Rgb,
    /// The size label's text.
    pub text: Rgb,
    /// The interface font's family: COSMIC's default, Open Sans, when no font is configured.
    pub font_family: Option<String>,
    /// The interface font's weight.
    pub font_weight: Weight,
    /// Corner radius of buttons and panels, in logical pixels.
    pub radius: f32,
    /// COSMIC's compact interface density.
    pub compact: bool,
    /// Whether the theme is the dark one.
    pub dark: bool,
}

impl Default for Theme {
    fn default() -> Theme {
        Theme {
            accent: [0xa1, 0xc0, 0xeb],
            panel: [0x25, 0x21, 0x21],
            text: [0xf1, 0xf1, 0xf1],
            font_family: Some(DEFAULT_FONT.to_owned()),
            font_weight: Weight::Normal,
            radius: 8.0,
            compact: false,
            dark: true,
        }
    }
}

/// The interface font when `CosmicTk` names none (libcosmic's `SANS_FAMILY_DEFAULT`).
pub const DEFAULT_FONT: &str = "Open Sans";

/// A font weight as `CosmicTk` spells it.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
pub enum Weight {
    Thin,
    ExtraLight,
    Light,
    #[default]
    Normal,
    Medium,
    Semibold,
    Bold,
    ExtraBold,
    Black,
}

impl Weight {
    /// The weight's name in a fontconfig pattern.
    fn fontconfig(self) -> &'static str {
        match self {
            Weight::Thin => "thin",
            Weight::ExtraLight => "extralight",
            Weight::Light => "light",
            Weight::Normal => "regular",
            Weight::Medium => "medium",
            Weight::Semibold => "semibold",
            Weight::Bold => "bold",
            Weight::ExtraBold => "extrabold",
            Weight::Black => "black",
        }
    }
}

/// How dark the area outside the selection is, 0 to 255 of black.
pub const DIM_ALPHA: u8 = 102;
/// Opacity of the label's background.
pub const PANEL_ALPHA: u8 = 235;

#[derive(Deserialize)]
struct Color {
    red: f32,
    green: f32,
    blue: f32,
}

impl Color {
    fn rgb(&self) -> Rgb {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        [q(self.red), q(self.green), q(self.blue)]
    }
}

#[derive(Deserialize)]
struct Accent {
    base: Color,
}

#[derive(Deserialize)]
struct Background {
    base: Color,
    on: Color,
}

#[derive(Deserialize)]
struct CornerRadii {
    radius_m: (f32, f32, f32, f32),
}

#[derive(Deserialize)]
struct InterfaceFont {
    family: String,
    #[serde(default)]
    weight: Weight,
}

impl Theme {
    /// Reads the theme under a config home (`~/.config`).
    pub fn load(config_home: &Path) -> Theme {
        let read = |p: &str| std::fs::read_to_string(config_home.join("cosmic").join(p)).ok();
        let is_dark = read("com.system76.CosmicTheme.Mode/v1/is_dark");
        let mut theme = Theme::from_texts(
            is_dark.as_deref(),
            |mode| read(&format!("com.system76.CosmicTheme.{mode}/v1/accent")),
            |mode| read(&format!("com.system76.CosmicTheme.{mode}/v1/background")),
            read("com.system76.CosmicTk/v1/interface_font").as_deref(),
        );
        let mode = if theme.dark { "Dark" } else { "Light" };
        theme.apply_shape(
            read(&format!("com.system76.CosmicTheme.{mode}/v1/corner_radii")).as_deref(),
            read("com.system76.CosmicTk/v1/interface_density").as_deref(),
        );
        theme
    }

    /// Reads the corner radius and the interface density; a missing or unreadable text keeps the default.
    pub fn apply_shape(&mut self, radii: Option<&str>, density: Option<&str>) {
        if let Some(r) = radii.and_then(|t| ron::from_str::<CornerRadii>(t).ok()) {
            self.radius = r.radius_m.0.clamp(0.0, 32.0);
        }
        self.compact = density.is_some_and(|d| d.trim() == "Compact");
    }

    /// Builds a theme from the files' texts. `accent` and `background` are asked for by mode name, "Dark" or
    /// "Light".
    pub fn from_texts(
        is_dark: Option<&str>,
        accent: impl Fn(&str) -> Option<String>,
        background: impl Fn(&str) -> Option<String>,
        font: Option<&str>,
    ) -> Theme {
        let mut theme = Theme::default();
        let mode = match is_dark.map(str::trim) {
            Some("false") => "Light",
            _ => "Dark",
        };
        theme.dark = mode == "Dark";
        if mode == "Light" {
            theme.panel = [0xf0, 0xf0, 0xf0];
            theme.text = [0x1c, 0x1c, 0x1c];
        }
        if let Some(a) = accent(mode).and_then(|t| ron::from_str::<Accent>(&t).ok()) {
            theme.accent = a.base.rgb();
        }
        if let Some(b) = background(mode).and_then(|t| ron::from_str::<Background>(&t).ok()) {
            theme.panel = b.base.rgb();
            theme.text = b.on.rgb();
        }
        if let Some(f) = font
            .and_then(|t| ron::from_str::<InterfaceFont>(t).ok())
            .filter(|f| !f.family.is_empty())
        {
            theme.font_family = Some(f.family);
            theme.font_weight = f.weight;
        }
        theme
    }

    /// The fontconfig pattern for the interface font: the family, with the weight when it is not regular.
    pub fn font_pattern(&self) -> Option<String> {
        let family = self.font_family.as_deref()?;
        Some(match self.font_weight {
            Weight::Normal => family.to_owned(),
            w => format!("{family}:weight={}", w.fontconfig()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCENT: &str = "(base: (red: 0.5, green: 1.0, blue: 0.0, alpha: 1.0), hover: (red: 0.1, green: 0.1, blue: 0.1, alpha: 1.0))";
    const BACKGROUND: &str = "(base: (red: 0.0, green: 0.2, blue: 1.0, alpha: 1.0), component: (base: (red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)), on: (red: 1.0, green: 0.0, blue: 0.0, alpha: 1.0))";

    #[test]
    fn colors_come_from_the_active_mode_and_round_to_8_bits() {
        let t = Theme::from_texts(
            Some("true\n"),
            |m| (m == "Dark").then(|| ACCENT.to_string()),
            |m| (m == "Dark").then(|| BACKGROUND.to_string()),
            None,
        );
        assert_eq!(t.accent, [128, 255, 0]); // 0.5 * 255 = 127.5 rounds up
        assert_eq!(t.panel, [0, 51, 255]);
        assert_eq!(t.text, [255, 0, 0]);
    }

    #[test]
    fn light_mode_reads_the_light_files() {
        let t = Theme::from_texts(
            Some("false"),
            |m| (m == "Light").then(|| ACCENT.to_string()),
            |_| None,
            None,
        );
        assert_eq!(t.accent, [128, 255, 0]);
        // no background file: light defaults
        assert_eq!(t.panel, [0xf0, 0xf0, 0xf0]);
        assert_eq!(t.text, [0x1c, 0x1c, 0x1c]);
    }

    #[test]
    fn corner_radius_and_density_are_read_and_bad_text_keeps_the_defaults() {
        let mut t = Theme::default();
        t.apply_shape(
            Some("(radius_0: (0.0, 0.0, 0.0, 0.0), radius_m: (6.0, 6.0, 6.0, 6.0))"),
            Some("Compact"),
        );
        assert_eq!((t.radius, t.compact), (6.0, true));
        t.apply_shape(Some("nonsense"), Some("Standard"));
        assert_eq!((t.radius, t.compact), (6.0, false));
    }

    #[test]
    fn the_light_theme_is_marked_light() {
        let t = Theme::from_texts(Some("false"), |_| None, |_| None, None);
        assert!(!t.dark);
        assert!(Theme::from_texts(Some("true"), |_| None, |_| None, None).dark);
    }

    #[test]
    fn unreadable_files_keep_the_defaults() {
        let t = Theme::from_texts(
            None,
            |_| Some("garbage".into()),
            |_| Some("(".into()),
            Some("x"),
        );
        assert_eq!(t, Theme::default());
    }

    #[test]
    fn the_interface_font_family_is_taken() {
        let t = Theme::from_texts(
            None,
            |_| None,
            |_| None,
            Some("(family: \"Open Sans\", weight: Normal)"),
        );
        assert_eq!(t.font_family.as_deref(), Some("Open Sans"));
    }

    #[test]
    fn without_a_configured_font_the_family_is_open_sans() {
        let t = Theme::from_texts(None, |_| None, |_| None, None);
        assert_eq!(t.font_family.as_deref(), Some("Open Sans"));
        assert_eq!(t.font_pattern().as_deref(), Some("Open Sans"));
        let broken = Theme::from_texts(None, |_| None, |_| None, Some("(family: \"\")"));
        assert_eq!(broken.font_family.as_deref(), Some("Open Sans"));
    }

    #[test]
    fn a_configured_weight_goes_into_the_pattern() {
        let t = Theme::from_texts(
            None,
            |_| None,
            |_| None,
            Some("(family: \"Inter\", weight: Semibold, stretch: Normal, style: Normal)"),
        );
        assert_eq!(t.font_pattern().as_deref(), Some("Inter:weight=semibold"));
        let plain = Theme::from_texts(None, |_| None, |_| None, Some("(family: \"Inter\")"));
        assert_eq!(plain.font_pattern().as_deref(), Some("Inter"));
    }

    #[test]
    fn load_reads_files_under_a_config_home() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("cosmic");
        for (name, text) in [
            ("com.system76.CosmicTheme.Mode/v1/is_dark", "true"),
            ("com.system76.CosmicTheme.Dark/v1/accent", ACCENT),
        ] {
            let p = base.join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        assert_eq!(Theme::load(dir.path()).accent, [128, 255, 0]);
        assert_eq!(Theme::load(Path::new("/nonexistent")), Theme::default());
    }
}
