use crate::{Message, View, brand};
use fluent_bundle::FluentArgs;
use iced::{
    Alignment, Element, Length,
    widget::{Column, button, column, container, row, rule, scrollable, space},
};
use sleeveleaf::i18n::I18n;

const ALEGREYA_LICENSE: &str = include_str!("../assets/fonts/alegreya/OFL.txt");
const OCR_LICENSE: &str = include_str!("../android/app/src/main/assets/tessdata/LICENSE");

pub fn overview(l: &I18n, font: brand::FontSize) -> Element<'_, Message> {
    let mut args = FluentArgs::new();
    args.set("version", env!("CARGO_PKG_VERSION"));
    let hero = container(
        column![
            row![
                brand::logo(56.0),
                column![
                    font.at(32.0, l.t("app-name")).font(brand::TITLE_FONT),
                    font.at(14.0, l.format("about-version", Some(&args))),
                ]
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
