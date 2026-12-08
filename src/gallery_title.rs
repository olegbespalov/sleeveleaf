use crate::brand::{self, FontSize};
use iced::{
    Alignment, Element, Font, Length, Pixels, Renderer, Size,
    advanced::text::{self, Paragraph},
    alignment::Vertical,
    widget::{Column, Row, container, responsive, tooltip},
};
use std::{borrow::Cow, time::Duration};

const LINE_HEIGHT: f32 = 1.15;
const TITLE_SIZE: f32 = 14.0;

pub fn view<'a, Message: 'a>(
    faces: Vec<(&'a str, &'a str, f32)>,
    font: FontSize,
    mana: impl Fn(&'a str, f32) -> Element<'a, Message> + 'a,
) -> Element<'a, Message> {
    let size = Pixels(font.scale(TITLE_SIZE));
    let height = size.0 * LINE_HEIGHT;
    responsive(move |bounds| {
        let label = |value, face_font, width, lines| -> Element<'a, Message> {
            let shown = ellipsized(value, face_font, size, width, height * lines);
            let truncated = shown != value;
            let label = container(
                font.at(TITLE_SIZE, shown)
                    .font(face_font)
                    .line_height(LINE_HEIGHT)
                    .shaping(text::Shaping::Advanced)
                    .wrapping(text::Wrapping::Word),
            )
            .width(Length::Fill)
            .max_width(width)
            .clip(true);
            if !truncated {
                return label.into();
            }
            tooltip(label, font.text(value), tooltip::Position::Bottom)
                .gap(5)
                .padding(7)
                .delay(Duration::from_millis(220))
                .style(container::bordered_box)
                .into()
        };
        Column::with_children(faces.iter().enumerate().map(
            |(index, &(title, cost, mana_width))| {
                let cost_width = mana_width.min(bounds.width * 0.55);
                let gap = if cost_width > 0.0 { 5.0 } else { 0.0 };
                let title_width = (bounds.width - cost_width - gap).max(0.0);
                let face_font = if index == 0 {
                    brand::TITLE_FONT
                } else {
                    brand::BODY_FONT
                };
                let lines = if faces.len() == 1 { 2.0 } else { 1.0 };
                let mut row = Row::new()
                    .align_y(Alignment::Start)
                    .width(Length::Fill)
                    .spacing(gap)
                    .push(label(title, face_font, title_width, lines));
                if cost_width > 0.0 {
                    row =
                        row.push(container(mana(cost, cost_width)).padding(iced::padding::top(1)));
                }
                row.into()
            },
        ))
        .into()
    })
    .height(Length::Shrink)
    .into()
}

fn fits_text(content: &str, font: Font, size: Pixels, width: f32, height: f32) -> bool {
    if content.is_empty() {
        return true;
    }
    type Layout = <Renderer as text::Renderer>::Paragraph;
    let measured = Layout::with_text(text::Text {
        content,
        // Measure all lines rather than letting the renderer clip the overflow.
        bounds: Size::new(width, f32::INFINITY),
        size,
        line_height: LINE_HEIGHT.into(),
        font,
        align_x: text::Alignment::Default,
        align_y: Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::Word,
    })
    .min_bounds();
    measured.width <= width && measured.height <= height + 0.01
}

fn ellipsized(name: &str, font: Font, size: Pixels, width: f32, height: f32) -> Cow<'_, str> {
    let fits = |content: &str| fits_text(content, font, size, width, height);
    if fits(name) {
        return Cow::Borrowed(name);
    }
    // Search only valid UTF-8 boundaries so local names can be shortened safely.
    let offsets: Vec<_> = name.char_indices().map(|(offset, _)| offset).collect();
    let i = offsets.partition_point(|&offset| fits(&format!("{}…", name[..offset].trim_end())));
    let end = offsets.get(i.saturating_sub(1)).copied().unwrap_or(0);
    Cow::Owned(format!("{}…", name[..end].trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_localized_names_shorten_to_the_available_lines() -> anyhow::Result<()> {
        // Other GUI tests load the same font into Iced's shared font system.
        // Use the bundled metrics from the first measurement regardless of test order.
        iced::advanced::graphics::text::font_system()
            .write()
            .map_err(|_| anyhow::anyhow!("could not load the bundled test font"))?
            .load_font(brand::TITLE_FONT_BYTES.into());
        let size = Pixels(20.0);
        let name = "Страж сада у далёкой лесной реки";
        let fit = |name: &str, width, lines| {
            ellipsized(
                name,
                brand::TITLE_FONT,
                size,
                width,
                size.0 * LINE_HEIGHT * lines,
            )
            .into_owned()
        };
        assert_eq!(fit(name, 400.0, 2.0), name);
        assert_eq!(fit("Сад", 60.0, 1.0), "Сад");
        let compact = fit(name, 135.0, 2.0);
        let single = fit(name, 135.0, 1.0);
        assert!(compact.ends_with('…') && name.starts_with(compact.trim_end_matches('…')));
        assert!(single.ends_with('…') && compact.len() > single.len());
        assert_eq!(fit(compact.as_ref(), 135.0, 2.0), compact);
        let compound = "Gedankenlaternenzauber";
        let shortened = fit(compound, 135.0, 2.0);
        assert!(shortened.ends_with('…') && compound.starts_with(shortened.trim_end_matches('…')));
        assert_eq!(shortened, fit(compound, 135.0, 1.0));
        Ok(())
    }
}
