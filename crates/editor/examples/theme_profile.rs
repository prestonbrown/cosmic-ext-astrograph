//! theme_profile CONFIG_HOME PROFILE: writes a complete COSMIC theme into CONFIG_HOME/cosmic with libcosmic's own
//! theme builder, so the files are what cosmic-settings writes. PROFILE is dark, light, orange, square, round,
//! spacious or hc. Used by tools/theme-profile.sh; never reads the real config.

use cosmic::cosmic_config::{Config, ConfigSet, CosmicConfigEntry};
use cosmic::cosmic_theme::palette::Srgb;
use cosmic::cosmic_theme::{
    CornerRadii, Density, Roundness, Spacing, Theme, ThemeBuilder, ThemeMode,
};

fn main() {
    let mut args = std::env::args().skip(1);
    let home = args.next().expect("config home");
    let profile = args.next().expect("profile");
    // cosmic-config places its files under XDG_CONFIG_HOME.
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &home) };
    let (mut light, mut hc) = (false, false);
    let mut accent = None;
    let mut roundness = Roundness::Round;
    let mut density = Density::Standard;
    match profile.as_str() {
        "dark" => {}
        "light" => light = true,
        "orange" => accent = Some(Srgb::new(1.0, 122.0 / 255.0, 0.0)),
        "square" => roundness = Roundness::Square,
        "round" => roundness = Roundness::Round,
        "spacious" => density = Density::Spacious,
        "hc" => hc = true,
        other => panic!("unknown profile {other}"),
    }
    for dark in [true, false] {
        let mut builder = match (dark, hc) {
            (true, false) => ThemeBuilder::dark(),
            (false, false) => ThemeBuilder::light(),
            (true, true) => ThemeBuilder::dark_high_contrast(),
            (false, true) => ThemeBuilder::light_high_contrast(),
        };
        builder.accent = accent;
        builder.corner_radii = CornerRadii::from(roundness);
        builder.spacing = Spacing::from(density);
        let (builder_config, theme_config) = if dark {
            (ThemeBuilder::dark_config(), Theme::dark_config())
        } else {
            (ThemeBuilder::light_config(), Theme::light_config())
        };
        builder.write_entry(&builder_config.unwrap()).unwrap();
        builder.build().write_entry(&theme_config.unwrap()).unwrap();
    }
    ThemeMode {
        is_dark: !light,
        auto_switch: false,
    }
    .write_entry(&ThemeMode::config().unwrap())
    .unwrap();
    let tk = Config::new("com.system76.CosmicTk", 1).unwrap();
    tk.set("interface_density", density).unwrap();
    tk.set("header_size", density).unwrap();
    let dir = std::path::PathBuf::from(&home).join("cosmic/com.system76.CosmicTk/v1");
    std::fs::write(
        dir.join("interface_font"),
        "(family: \"Open Sans\", weight: Normal, stretch: Normal, style: Normal)",
    )
    .unwrap();
}
