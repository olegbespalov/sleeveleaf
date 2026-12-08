use crate::{Message, View, brand};
use fluent_bundle::FluentArgs;
use iced::{
    Alignment, Element, Length,
    widget::{Column, button, column, container, image, row, rule, scrollable, space},
};
use sleeveleaf::i18n::I18n;
use std::{process::Command, sync::LazyLock};

const ALEGREYA_LICENSE: &str = include_str!("../assets/fonts/alegreya/OFL.txt");
const OCR_LICENSE: &str = include_str!("../android/app/src/main/assets/tessdata/LICENSE");
const OCTICONS_LICENSE: &str = include_str!("../assets/octicons/LICENSE");
const PROJECT_URL: &str = env!("CARGO_PKG_REPOSITORY");

pub fn open_project() -> bool {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    #[cfg(windows)]
    let mut command = {
        // The only argument after `start`'s empty title is the fixed repository URL.
        let mut command = Command::new("cmd.exe");
        command.args(["/C", "start", ""]);
        command
    };
    command.arg(PROJECT_URL).status().is_ok_and(|s| s.success())
}

fn github_icon(dark: bool, size: f32) -> image::Image {
    static BLACK: LazyLock<image::Handle> = LazyLock::new(|| {
        image::Handle::from_bytes(
            include_bytes!("../assets/octicons/mark-github-black.png").as_slice(),
        )
    });
    static WHITE: LazyLock<image::Handle> = LazyLock::new(|| {
        image::Handle::from_bytes(
            include_bytes!("../assets/octicons/mark-github-white.png").as_slice(),
        )
    });
    image(if dark { WHITE.clone() } else { BLACK.clone() })
        .width(size)
        .height(size)
}

pub fn overview(l: &I18n, font: brand::FontSize, dark: bool) -> Element<'_, Message> {
    let mut args = FluentArgs::new();
    args.set("version", env!("CARGO_PKG_VERSION"));
    let hero = container(
        column![
            row![
                brand::logo(56.0),
                column![
                    font.at(32.0, l.t("app-name")).font(brand::TITLE_FONT),
                    font.at(14.0, l.format("about-version", Some(&args))),
                ],
                space::horizontal(),
                button(
                    row![
                        github_icon(dark, font.scale(16.0)),
                        font.at(14.0, l.t("about-github")),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                )
                .style(button::background)
                .padding([6, 12])
                .on_press(Message::OpenProject),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
            font.at(21.0, l.t("about-tagline")).font(brand::TITLE_FONT),
            font.text(l.t("about-description")),
            font.text(l.t("about-local")),
            font.text(l.t("about-agents")),
        ]
        .spacing(9),
    )
    .padding([18, 22])
    .width(Length::Fill)
    .style(container::rounded_box);

    let credit = |name, description| {
        row![
            font.text(name)
                .font(brand::TITLE_FONT)
                .width(font.scale(124.0)),
            font.text(l.t(description)).width(Length::Fill),
        ]
        .spacing(8)
    };
    let credits = column![
        row![
            font.at(22.0, l.t("about-credits")).font(brand::TITLE_FONT),
            space::horizontal(),
            button(font.at(14.0, l.t("about-licenses")))
                .style(button::secondary)
                .padding([6, 12])
                .on_press(Message::View(View::AboutLicenses)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        credit("Scryfall", "about-scryfall"),
        credit("Cardmarket", "about-cardmarket"),
        credit("Alegreya", "about-alegreya"),
        credit("Tesseract", "about-tesseract"),
    ]
    .spacing(8);
    let notice = column![
        font.at(18.0, l.t("about-fan-content"))
            .font(brand::TITLE_FONT),
        font.at(14.0, l.t("about-body")),
    ]
    .spacing(4);
    page(column![hero, credits, rule::horizontal(1), notice].spacing(18))
}

pub fn licenses(l: &I18n, font: brand::FontSize) -> Element<'_, Message> {
    let license = |heading, terms| {
        column![
            font.at(20.0, l.t(heading)).font(brand::TITLE_FONT),
            font.text(terms).width(Length::Fill),
        ]
        .spacing(8)
    };
    column![
        container(
            row![
                button(font.at(14.0, l.t("about-back")))
                    .style(button::text)
                    .on_press(Message::View(View::About)),
                font.at(28.0, l.t("about-licenses-title"))
                    .font(brand::TITLE_FONT),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .max_width(730),
        page(
            column![
                license("about-font-license", ALEGREYA_LICENSE),
                rule::horizontal(1),
                license("about-ocr-license", OCR_LICENSE),
                rule::horizontal(1),
                license("about-octicons-license", OCTICONS_LICENSE),
            ]
            .spacing(18),
        ),
    ]
    .spacing(12)
    .align_x(Alignment::Center)
    .into()
}

fn page(content: Column<'_, Message>) -> Element<'_, Message> {
    scrollable(
        container(content.width(Length::Fill).max_width(710))
            .center_x(Length::Fill)
            .padding([6, 10]),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
