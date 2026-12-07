use crate::{
    brand::{self, FontSize},
    summary_icons::{GameMark, Icons, SymbolIcon},
};
use iced::{
    Color, Element, Length, Pixels, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Layout, Text, Widget, image, layout, mouse, renderer,
        text::{self, Alignment, Paragraph, Span},
        widget::{Tree, tree},
    },
    alignment::Vertical,
    widget::span,
};
use sleeveleaf::catalog::CardColor;

const ICON_SIZE: f32 = 14.;
type RulesParagraph = <Renderer as text::Renderer>::Paragraph;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part<'a> {
    Plain(&'a str),
    Icon(SymbolIcon),
    Cost(&'a str),
}

fn symbol(code: &str) -> Option<Part<'_>> {
    fn mana(code: &str) -> Option<Option<CardColor>> {
        CardColor::from_scryfall(code)
            .map(Some)
            .or_else(|| (code == "C").then_some(None))
    }

    use CardColor::{Red, White};
    use GameMark::{
        Acorn, Chaos, Energy, LandDrop, Legendary, Paw, Planeswalker, Snow, Tap, Ticket, Untap,
    };
    use SymbolIcon::{Half, Hybrid, Mana, Mark, Phyrexian, TwoOrColor};
    Some(Part::Icon(match code {
        "T" => Mark(Tap),
        "Q" => Mark(Untap),
        "E" => Mark(Energy),
        "S" => Mark(Snow),
        "P" => Mark(Paw),
        "PW" => Mark(Planeswalker),
        "CHAOS" => Mark(Chaos),
        "A" => Mark(Acorn),
        "TK" => Mark(Ticket),
        "L" => Mark(Legendary),
        "D" => Mark(LandDrop),
        "H" => Phyrexian(None),
        "HW" => Half(White),
        "HR" => Half(Red),
        "X" | "Y" | "Z" | "½" | "∞" => return Some(Part::Cost(code)),
        _ if !code.is_empty() && code.len() <= 7 && code.bytes().all(|b| b.is_ascii_digit()) => {
            return Some(Part::Cost(code));
        }
        _ => match code.split_once('/') {
            None => Mana(mana(code)?),
            Some((first, "P")) => Phyrexian(mana(first)?),
            Some(("2", second)) => TwoOrColor(CardColor::from_scryfall(second)?),
            Some((first, second)) => {
                let (second, phyrexian) = second
                    .strip_suffix("/P")
                    .map_or((second, false), |second| (second, true));
                let first = mana(first)?;
                let second = CardColor::from_scryfall(second)?;
                if first == Some(second) || (phyrexian && first.is_none()) {
                    return None;
                }
                Hybrid(first, second, phyrexian)
            }
        },
    }))
}

fn parts(source: &str) -> Vec<Part<'_>> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut pending = 0;
    let mut depth = 0_usize;
    for (index, brace) in source.match_indices(['{', '}']) {
        if brace == "{" {
            if depth == 0 {
                start = index;
            }
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
            if depth == 0
                && let Some(part) = symbol(&source[start + 1..index])
            {
                if start > pending {
                    result.push(Part::Plain(&source[pending..start]));
                }
                result.push(part);
                pending = index + 1;
            }
        }
    }
    if pending < source.len() {
        result.push(Part::Plain(&source[pending..]));
    }
    result
}

pub fn view<'a, Message: 'a>(
    source: &'a str,
    icons: &'a Icons,
    font: FontSize,
) -> Element<'a, Message> {
    let parts = parts(source);
    if parts.iter().all(|p| matches!(p, Part::Plain(_))) {
        return font.text(source).width(Length::Fill).into();
    }
    Element::new(RulesText {
        source,
        parts,
        icons,
        font,
    })
}

struct RulesText<'a> {
    source: &'a str,
    parts: Vec<Part<'a>>,
    icons: &'a Icons,
    font: FontSize,
}

#[derive(Default)]
struct LayoutState {
    source: String,
    paragraph: RulesParagraph,
    font: FontSize,
}

fn shape(parts: &[Part<'_>], bounds: Size, font: FontSize) -> RulesParagraph {
    let spans: Vec<Span<'_>> = parts
        .iter()
        .map(|part| match part {
            Part::Plain(text) => span(*text),
            // Reserve inline advances in the real paragraph. Like a letter, this
            // placeholder stays with adjacent symbols and punctuation at wraps.
            Part::Cost(label) if label.len() > 3 && label.is_ascii() => {
                span("MM").font(brand::TITLE_FONT).color(Color::TRANSPARENT)
            }
            _ => span("M").font(brand::TITLE_FONT).color(Color::TRANSPARENT),
        })
        .collect();
    RulesParagraph::with_spans(Text {
        content: &spans,
        bounds,
        size: Pixels::from(font.base()),
        line_height: text::LineHeight::default(),
        font: brand::BODY_FONT,
        align_x: Alignment::Default,
        align_y: Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::WordOrGlyph,
    })
}

impl<Message> Widget<Message, Theme, Renderer> for RulesText<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<LayoutState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(LayoutState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(&mut self, tree: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        let state = tree.state.downcast_mut::<LayoutState>();
        layout::sized(limits, Length::Fill, Length::Shrink, |limits| {
            let bounds = limits.max();
            if state.source != self.source || state.font != self.font {
                self.source.clone_into(&mut state.source);
                state.font = self.font;
                state.paragraph = shape(&self.parts, bounds, self.font);
            } else if state.paragraph.bounds() != bounds {
                state.paragraph.resize(bounds);
            }
            state.paragraph.min_bounds()
        })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use text::Renderer as _;
        if !layout.bounds().intersects(viewport) {
            return;
        }
        let paragraph = &tree.state.downcast_ref::<LayoutState>().paragraph;
        renderer.fill_paragraph(paragraph, layout.position(), style.text_color, *viewport);
        let icon_size = self.font.scale(ICON_SIZE);
        for (index, part) in self.parts.iter().enumerate() {
            if matches!(part, Part::Plain(_)) {
                continue;
            }
            let Some(slot) = paragraph.span_bounds(index).into_iter().next() else {
                continue;
            };
            let center = slot.center() + Vector::new(layout.position().x, layout.position().y - 1.);
            let width = match part {
                Part::Cost(label) if label.len() > 3 && label.is_ascii() => slot.width - 1.,
                _ => icon_size.min(slot.width - 1.),
            };
            let height = width.min(icon_size);
            let bounds = Rectangle::new(
                center - Vector::new(width / 2., height / 2.),
                Size::new(width, height),
            );
            match part {
                Part::Plain(_) => {}
                Part::Icon(icon) => {
                    let handle = self.icons.oracle(*icon);
                    image::Renderer::draw_image(
                        renderer,
                        image::Image::new(handle),
                        bounds,
                        *viewport,
                    );
                    if matches!(icon, SymbolIcon::TwoOrColor(_)) {
                        let offset = self.font.scale(2.7);
                        draw_label(
                            renderer,
                            "2",
                            center - Vector::new(offset, offset),
                            self.font.scale(7.),
                            *viewport,
                        );
                    }
                }
                Part::Cost(label) => {
                    use iced::advanced::Renderer as _;
                    let (disc, _) = crate::summary_icons::mana_palette(None);
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds,
                            border: iced::border::rounded(icon_size / 2.),
                            ..renderer::Quad::default()
                        },
                        Color::from_rgb8(disc[0], disc[1], disc[2]),
                    );
                    let size = match label.len() {
                        3 if label.is_ascii() => 9.,
                        4.. => 8.,
                        _ => 11.,
                    };
                    draw_label(renderer, label, center, self.font.scale(size), *viewport);
                }
            }
        }
    }
}

fn draw_label(
    renderer: &mut Renderer,
    label: &str,
    center: iced::Point,
    size: f32,
    viewport: Rectangle,
) {
    use text::Renderer as _;
    renderer.fill_text(
        Text {
            content: label.into(),
            // Tiny Skia's cached text path wraps at an infinite width. Give
            // it finite space for the whole label, then center the result.
            bounds: Size::new(64., 24.),
            size: Pixels(size),
            line_height: text::LineHeight::Relative(1.0),
            font: brand::TITLE_FONT,
            align_x: Alignment::Center,
            align_y: Vertical::Center,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::None,
        },
        center,
        Color::from_rgb8(45, 49, 56),
        viewport,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oracle_symbols_keep_surrounding_text_and_unknown_notation() {
        let source = "({T}: Sample {G}{12}.)\nKeep {future}, é, {{X}} and {open";
        assert_eq!(
            parts(source),
            [
                Part::Plain("("),
                Part::Icon(SymbolIcon::Mark(GameMark::Tap)),
                Part::Plain(": Sample "),
                Part::Icon(SymbolIcon::Mana(Some(CardColor::Green))),
                Part::Cost("12"),
                Part::Plain(".)\nKeep {future}, é, {{X}} and {open"),
            ],
        );
    }

    #[test]
    fn complex_costs_are_single_symbols_without_discarding_unknowns() {
        use CardColor::{Blue, Green, White};
        assert_eq!(
            parts("{W/U}{2/G}{C/W}{G/P}{W/U/P}{X}{∞}{D}{W/?}"),
            [
                Part::Icon(SymbolIcon::Hybrid(Some(White), Blue, false)),
                Part::Icon(SymbolIcon::TwoOrColor(Green)),
                Part::Icon(SymbolIcon::Hybrid(None, White, false)),
                Part::Icon(SymbolIcon::Phyrexian(Some(Green))),
                Part::Icon(SymbolIcon::Hybrid(Some(White), Blue, true)),
                Part::Cost("X"),
                Part::Cost("∞"),
                Part::Icon(SymbolIcon::Mark(GameMark::LandDrop)),
                Part::Plain("{W/?}"),
            ],
        );
    }

    #[test]
    fn adjacent_symbols_wrap_together_and_follow_explicit_newlines() -> anyhow::Result<()> {
        {
            let mut fonts = iced::advanced::graphics::text::font_system()
                .write()
                .map_err(|_| anyhow::anyhow!("could not load the bundled test fonts"))?;
            fonts.load_font(brand::BODY_FONT_BYTES.into());
            fonts.load_font(brand::TITLE_FONT_BYTES.into());
        }
        let parts = parts("{T} Sample words, then ({G}{2}).\n{Q} Another line.");
        let narrow = shape(&parts, Size::new(115., 300.), FontSize::default());
        let wide = shape(&parts, Size::new(500., 300.), FontSize::default());
        let slot = |index| {
            narrow
                .span_bounds(index)
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("missing inline slot {index}"))
        };
        let tap = slot(0)?;
        let green = slot(2)?;
        let two = slot(3)?;
        let untap = slot(5)?;
        assert!(green.y > tap.y);
        assert!((green.y - two.y).abs() < 0.1);
        assert!(two.x > green.x);
        assert!(untap.y > two.y);
        assert!(narrow.min_height() > wide.min_height());
        Ok(())
    }
}
