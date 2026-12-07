use iced::{
    Font, Size,
    advanced::text::IntoFragment,
    font,
    widget::{image, text},
    window,
};
use std::sync::LazyLock;

const LOGO: &[u8] = include_bytes!("../assets/brand/sleeveleaf.png");
const HEADER_LOGO: f32 = 34.0;
pub const BODY_FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/alegreya/Alegreya-Regular.ttf");
pub const TITLE_FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/alegreya/Alegreya-Bold.ttf");
pub const BODY_FONT: Font = Font::with_name("Alegreya");
pub const TITLE_FONT: Font = Font {
    weight: font::Weight::Bold,
    ..BODY_FONT
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontSize(u16);

impl Default for FontSize {
    fn default() -> Self {
        Self(16)
    }
}

impl FontSize {
    const RANGE: std::ops::RangeInclusive<u16> = 14..=20;

    pub fn from_setting(value: &str) -> Self {
        value
            .parse()
            .ok()
            .filter(|value| Self::RANGE.contains(value))
            .map(Self)
            .unwrap_or_default()
    }

    pub fn base(self) -> u32 {
        u32::from(self.0)
    }

    pub fn step(self, increase: bool) -> Option<Self> {
        let value = if increase { self.0 + 1 } else { self.0 - 1 };
        Self::RANGE.contains(&value).then_some(Self(value))
    }

    pub fn scale(self, at_default: f32) -> f32 {
        at_default * f32::from(self.0) / f32::from(Self::default().0)
    }

    pub fn text<'a>(self, value: impl IntoFragment<'a>) -> text::Text<'a> {
        text(value).size(self.base())
    }

    pub fn at<'a>(self, nominal: f32, value: impl IntoFragment<'a>) -> text::Text<'a> {
        text(value).size(self.scale(nominal))
    }
}

pub fn header_logo() -> image::Image {
    logo(HEADER_LOGO)
}

pub fn logo(size: f32) -> image::Image {
    static HANDLE: LazyLock<image::Handle> = LazyLock::new(|| image::Handle::from_bytes(LOGO));
    image(HANDLE.clone()).width(size).height(size)
}

pub fn window_settings() -> anyhow::Result<window::Settings> {
    let logo = ::image::load_from_memory_with_format(LOGO, ::image::ImageFormat::Png)?.into_rgba8();
    let (width, height) = logo.dimensions();
    let icon = window::icon::from_rgba(logo.into_raw(), width, height)?;
    Ok(window::Settings {
        size: Size::new(1080.0, 770.0),
        icon: Some(icon),
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: "io.sleeveleaf.Sleeveleaf".into(),
            ..Default::default()
        },
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_uses_an_opaque_mark_with_transparent_corners() -> anyhow::Result<()> {
        let icon = window_settings()?
            .icon
            .ok_or_else(|| anyhow::anyhow!("No window icon"))?;
        let (rgba, size) = icon.into_raw();
        assert_eq!(size, Size::new(256, 256));
        let (pixels, _) = rgba.as_chunks::<4>();
        let mut pixels = pixels.iter();
        assert_eq!(pixels.next().and_then(|pixel| pixel.last()), Some(&0));
        assert!(pixels.any(|pixel| pixel.last() == Some(&255)));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_window_matches_the_launcher_entry() -> anyhow::Result<()> {
        let app_id = window_settings()?.platform_specific.application_id;
        let entry = include_str!("../packaging/linux/io.sleeveleaf.Sleeveleaf.desktop");
        assert!(
            entry
                .lines()
                .any(|line| line.strip_prefix("StartupWMClass=") == Some(&app_id))
        );
        assert!(
            entry
                .lines()
                .any(|line| line.strip_prefix("Icon=") == Some(&app_id))
        );
        Ok(())
    }
}
