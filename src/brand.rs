use iced::{Font, Size, font, widget::image, window};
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

pub fn header_logo() -> image::Image {
    static HANDLE: LazyLock<image::Handle> = LazyLock::new(|| image::Handle::from_bytes(LOGO));
    image(HANDLE.clone()).width(HEADER_LOGO).height(HEADER_LOGO)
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
        let mut pixels = rgba.chunks_exact(4);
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
