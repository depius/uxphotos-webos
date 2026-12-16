use crate::{model::Language, paint::Color};
use chrono::Timelike;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    Auto,
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::Auto];

    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Dark => language.say("Dark", "Temna"),
            Self::Light => language.say("Light", "Svetla"),
            Self::Auto => language.say("Auto", "Samodejno"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Glass {
    #[default]
    Auto,
    Full,
    Reduced,
    Off,
}

impl Glass {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Full, Self::Reduced, Self::Off];

    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Auto => language.say("Auto", "Samodejno"),
            Self::Full => language.say("Full", "Polni"),
            Self::Reduced => language.say("Reduced", "Zmanjšani"),
            Self::Off => language.say("Off", "Izklopljeno"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Background {
    #[default]
    Gradient,
    Solid,
}

impl Background {
    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Gradient => language.say("Smooth gradient", "Gladek preliv"),
            Self::Solid => language.say("Solid color", "Enotna barva"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: Theme,
    pub glass: Glass,
    pub background: Background,
    pub opacity: u8,
    pub blur: u8,
    pub accent: Accent,
    pub light_start: u16,
    pub dark_start: u16,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            glass: Glass::Auto,
            background: Background::Gradient,
            opacity: 65,
            blur: 50,
            accent: Accent::Amber,
            light_start: 7 * 60,
            dark_start: 19 * 60,
        }
    }
}

impl Appearance {
    pub fn validate(&mut self) {
        self.opacity = self.opacity.clamp(15, 100);
        self.blur = self.blur.min(100);
        if self.light_start >= 1440
            || self.dark_start >= 1440
            || self.light_start == self.dark_start
        {
            self.light_start = Self::default().light_start;
            self.dark_start = Self::default().dark_start;
        }
    }

    pub fn at(self, minute: u16) -> Theme {
        if self.theme != Theme::Auto {
            return self.theme;
        }
        let light = if self.light_start < self.dark_start {
            (self.light_start..self.dark_start).contains(&minute)
        } else {
            minute >= self.light_start || minute < self.dark_start
        };
        if light {
            Theme::Light
        } else {
            Theme::Dark
        }
    }

    pub fn now(self) -> Theme {
        self.at((chrono::Local::now().num_seconds_from_midnight() / 60) as u16)
    }

    pub fn step(&mut self, light: bool, direction: i16) {
        let (current, other) = if light {
            (&mut self.light_start, self.dark_start)
        } else {
            (&mut self.dark_start, self.light_start)
        };
        let step = direction * 30;
        let mut next = (*current as i16 + step).rem_euclid(1440) as u16;
        if next == other {
            next = (next as i16 + step).rem_euclid(1440) as u16;
        }
        *current = next;
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub solid: Color,
    pub canvas: Color,
    pub panel: Color,
    pub panel_high: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub edge: Color,
    pub info: Color,
    pub warning: Color,
    pub error_panel: Color,
    pub glass: Color,
    pub glass_reduced: Color,
    pub shadow: Color,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum Accent {
    Golden,
    #[default]
    Amber,
    Ochre,
}

impl Accent {
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "A" => Some(Self::Golden),
            "B" => Some(Self::Amber),
            "C" => Some(Self::Ochre),
            _ => None,
        }
    }

    pub fn color(self, theme: Theme) -> Color {
        if theme == Theme::Light {
            return rgb(match self {
                Self::Golden => 0x785510,
                Self::Amber => 0x774b0e,
                Self::Ochre => 0x793f19,
            });
        }
        rgb(match self {
            Self::Golden => 0xe7b43c,
            Self::Amber => 0xdfa52b,
            Self::Ochre => 0xc9872a,
        })
    }
}
pub const RADIUS_PANEL: i32 = 26;
pub const RADIUS_CONTROL: i32 = 15;
pub const TITLE: u16 = 69;
pub const BODY: u16 = 30;
pub const FOCUS: f32 = 3.0;

const fn rgb(hex: u32) -> Color {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255]
}

pub const DARK: Palette = Palette {
    bg: rgb(0x101319),
    solid: rgb(0x101319),
    canvas: rgb(0x20232b),
    panel: rgb(0x20242d),
    panel_high: rgb(0x30343e),
    text: rgb(0xf5f5f7),
    muted: rgb(0xb4b5bc),
    accent: rgb(0xdfa52b),
    edge: rgb(0x4e515c),
    info: rgb(0x99cadb),
    warning: rgb(0xffb995),
    error_panel: rgb(0x422a2a),
    glass: [39, 43, 53, 222],
    glass_reduced: [32, 36, 45, 244],
    shadow: [0, 0, 0, 90],
};

pub const LIGHT: Palette = Palette {
    bg: rgb(0xe3e2df),
    solid: rgb(0xe3e2df),
    canvas: rgb(0xd6d9df),
    panel: rgb(0xedece9),
    panel_high: rgb(0xdcdad7),
    text: rgb(0x23252d),
    muted: rgb(0x555864),
    accent: rgb(0x774b0e),
    edge: rgb(0xbbb8b7),
    info: rgb(0x285e78),
    warning: rgb(0x882c1b),
    error_panel: rgb(0xffe6de),
    glass: [233, 232, 228, 222],
    glass_reduced: [229, 228, 225, 244],
    shadow: [38, 40, 54, 35],
};

pub fn palette(theme: Theme) -> Palette {
    if theme == Theme::Light {
        LIGHT
    } else {
        DARK
    }
}

pub const AMBIENT_WIDTH: u32 = 480;
pub const AMBIENT_HEIGHT: u32 = 270;

pub fn ambient(palette: Palette, width: u32, height: u32) -> image::RgbaImage {
    const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let columns: Vec<_> = (0..width)
        .map(|x| (x as f32 / width as f32 - 0.6).powi(2))
        .collect();
    let rows: Vec<_> = (0..height)
        .map(|y| (y as f32 / height as f32 - 0.09).powi(2))
        .collect();
    image::RgbaImage::from_fn(width, height, |x, y| {
        let distance = columns[x as usize] + rows[y as usize];
        let weight = (1.0 - distance * 1.65).clamp(0.0, 1.0);
        let threshold = (f32::from(BAYER[(y % 4) as usize][(x % 4) as usize]) + 0.5) / 16.0;
        let mut color = [0, 0, 0, 255];
        for (i, channel) in color[..3].iter_mut().enumerate() {
            let start = f32::from(palette.bg[i]);
            let end = f32::from(palette.canvas[i]);
            *channel = (start + (end - start) * weight + threshold).floor() as u8;
        }
        image::Rgba(color)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_ambient_preserves_both_palettes() {
        for theme in [Theme::Light, Theme::Dark] {
            let start = std::time::Instant::now();
            let full = ambient(palette(theme), 1920, 1080);
            let full_time = start.elapsed();
            let small = ambient(palette(theme), AMBIENT_WIDTH, AMBIENT_HEIGHT);
            let small_time = start.elapsed() - full_time;
            let scaled =
                image::imageops::resize(&small, 1920, 1080, image::imageops::FilterType::Triangle);
            let difference = full
                .as_raw()
                .iter()
                .zip(scaled.as_raw())
                .map(|(a, b)| a.abs_diff(*b));
            let maximum = difference.max().unwrap();
            assert!(maximum <= 2, "{theme:?} differed by {maximum}");
            eprintln!("{theme:?}: full={full_time:?} scaled source={small_time:?} max_channel_delta={maximum}");
        }
    }

    #[test]
    fn both_palettes_keep_text_and_focus_visible() {
        fn luminance(c: Color) -> f64 {
            let linear = |channel: u8| {
                let c = f64::from(channel) / 255.;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
        }
        let contrast = |a, b| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for theme in [Theme::Dark, Theme::Light] {
            let c = palette(theme);
            for accent in [Accent::Golden, Accent::Amber, Accent::Ochre] {
                let ring = accent.color(theme);
                for base in [c.bg, c.canvas, c.panel, c.panel_high] {
                    assert!(contrast(c.text, base) >= 7.);
                    assert!(contrast(c.muted, base) >= 4.5);
                    assert!(contrast(ring, base) >= 3.);
                }
                assert!(contrast(ring, c.bg) >= 4.5);
            }
        }
    }

    #[test]
    fn uses_exact_boundaries_and_accepts_a_schedule_across_midnight() {
        let settings = Appearance {
            theme: Theme::Auto,
            ..Appearance::default()
        };
        for (minute, expected) in [
            (0, Theme::Dark),
            (419, Theme::Dark),
            (420, Theme::Light),
            (1139, Theme::Light),
            (1140, Theme::Dark),
        ] {
            assert_eq!(settings.at(minute), expected);
        }
        let inverted = Appearance {
            light_start: 1140,
            dark_start: 420,
            ..settings
        };
        assert_eq!(inverted.at(0), Theme::Light);
        assert_eq!(inverted.at(720), Theme::Dark);
        assert_eq!(Appearance::default().at(720), Theme::Dark);
    }

    #[test]
    fn migrates_old_settings_and_persists_theme_independently_of_glass() {
        use crate::model::Settings;
        let old: Settings = serde_json::from_str("{\"schema_version\":9}").unwrap();
        assert_eq!(old.appearance.theme, Theme::Dark);
        let mut appearance = Appearance {
            theme: Theme::Light,
            glass: Glass::Off,
            ..old.appearance
        };
        appearance.step(true, -1);
        let restored: Appearance =
            serde_json::from_str(&serde_json::to_string(&appearance).unwrap()).unwrap();
        assert_eq!(
            (restored.theme, restored.glass, restored.light_start),
            (Theme::Light, Glass::Off, 390)
        );
    }
}
#[test]
fn dither_distributes_fractional_colors_without_changing_the_palette() {
    let surface = ambient(DARK, 1920, 1080);
    let block: Vec<_> = (0..4)
        .flat_map(|y| (0..4).map(move |x| (x + 321, y + 320)))
        .map(|(x, y)| surface.get_pixel(x, y).0)
        .collect();
    let low = block.iter().map(|pixel| pixel[0]).min().unwrap();
    let high = block.iter().map(|pixel| pixel[0]).max().unwrap();
    assert_eq!(high - low, 1);
    assert!(block.iter().all(|pixel| pixel[3] == 255));
}
