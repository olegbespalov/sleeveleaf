use iced::widget::image::Handle;
use sleeveleaf::catalog::{CardColor, CardType, Rarity};
use std::{cell::RefCell, collections::HashMap};
use tiny_skia::{
    FillRule, FilterQuality, LineCap, LineJoin, Mask, Paint, PathBuilder, Pixmap, PixmapPaint,
    Rect, Stroke, Transform,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Badge {
    Type(CardType),
    Spell,
    Rarity(Rarity),
    Token,
    Color(Option<CardColor>),
    AnyFilter,
    Multicolor,
    Etched,
    Foil,
    Unknown,
    Refresh,
    Sun,
    Moon,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GameMark {
    Tap,
    Untap,
    Energy,
    Snow,
    Paw,
    Planeswalker,
    Chaos,
    Acorn,
    Ticket,
    Legendary,
    LandDrop,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SymbolIcon {
    Mana(Option<CardColor>),
    Mark(GameMark),
    Phyrexian(Option<CardColor>),
    Hybrid(Option<CardColor>, CardColor, bool),
    TwoOrColor(CardColor),
    Half(CardColor),
}

impl SymbolIcon {
    pub fn from_mana_code(code: &str) -> Option<Self> {
        fn color(code: &str) -> Option<Option<CardColor>> {
            CardColor::from_scryfall(code)
                .map(Some)
                .or_else(|| (code == "C").then_some(None))
        }

        Some(match code {
            "S" => Self::Mark(GameMark::Snow),
            "H" => Self::Phyrexian(None),
            "HW" => Self::Half(CardColor::White),
            "HR" => Self::Half(CardColor::Red),
            _ => match code.split_once('/') {
                None => Self::Mana(color(code)?),
                Some((first, "P")) => Self::Phyrexian(color(first)?),
                Some(("2", second)) => Self::TwoOrColor(CardColor::from_scryfall(second)?),
                Some((first, second)) => {
                    let (second, phyrexian) = second
                        .strip_suffix("/P")
                        .map_or((second, false), |second| (second, true));
                    let first = color(first)?;
                    let second = CardColor::from_scryfall(second)?;
                    if first == Some(second) || (phyrexian && first.is_none()) {
                        return None;
                    }
                    Self::Hybrid(first, second, phyrexian)
                }
            },
        })
    }
}

fn extra_badges() -> impl Iterator<Item = Badge> {
    CardColor::ALL
        .into_iter()
        .map(|color| Badge::Color(Some(color)))
        .chain([
            Badge::Color(None),
            Badge::AnyFilter,
            Badge::Multicolor,
            Badge::Etched,
            Badge::Foil,
            Badge::Token,
            Badge::Spell,
            Badge::Refresh,
            Badge::Sun,
            Badge::Moon,
        ])
}

/// Original line icons on a 16-unit grid, rasterized once at 3× for crisp
/// rendering through the same cross-platform image widget as card art.
pub struct Icons {
    badges: HashMap<Badge, Handle>,
    unknown: Handle,
    symbols: RefCell<HashMap<SymbolIcon, Handle>>,
}

impl Icons {
    pub fn new(dark: bool, types: &[CardType], rarities: &[Rarity]) -> Self {
        Self {
            badges: types
                .iter()
                .copied()
                .map(Badge::Type)
                .chain(rarities.iter().copied().map(Badge::Rarity))
                .chain(extra_badges())
                .map(|badge| (badge, draw(badge, dark)))
                .collect(),
            unknown: draw(Badge::Unknown, dark),
            symbols: RefCell::default(),
        }
    }

    pub fn get(&self, badge: Badge) -> Handle {
        self.badges.get(&badge).unwrap_or(&self.unknown).clone()
    }

    pub fn symbol(&self, symbol: SymbolIcon) -> Handle {
        if let SymbolIcon::Mana(color) = symbol {
            return self.get(Badge::Color(color));
        }
        self.symbols
            .borrow_mut()
            .entry(symbol)
            .or_insert_with(|| to_handle(draw_oracle_symbol(symbol)))
            .clone()
    }
}

const SIDE: u32 = 48;
fn scale() -> Transform {
    Transform::from_scale(3.0, 3.0)
}
type Point = (f32, f32);
type Ink = [u8; 3];

fn draw(badge: Badge, dark: bool) -> Handle {
    to_handle(raster(badge, dark))
}

fn to_handle(pixmap: Pixmap) -> Handle {
    let rgba: Vec<_> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let rgba = pixel.demultiply();
            [rgba.red(), rgba.green(), rgba.blue(), rgba.alpha()]
        })
        .collect();
    Handle::from_rgba(SIDE, SIDE, rgba)
}

fn blank_icon() -> Pixmap {
    #[expect(
        clippy::expect_used,
        reason = "The 48×48 size is a valid pixmap constant"
    )]
    Pixmap::new(SIDE, SIDE).expect("fixed icon dimensions")
}

fn raster(badge: Badge, dark: bool) -> Pixmap {
    let mut icon = blank_icon();
    let ink = if dark { [211, 227, 213] } else { [44, 71, 51] };
    match badge {
        Badge::Type(CardType::Creature) => draw_creature(&mut icon, ink),
        Badge::Spell | Badge::Type(CardType::Instant | CardType::Sorcery) => {
            fill(
                &mut icon,
                ink,
                &[
                    (8.6, 1.3),
                    (3.0, 8.8),
                    (7.0, 8.8),
                    (6.4, 14.7),
                    (13.2, 6.6),
                    (9.2, 6.6),
                    (10.4, 1.3),
                ],
            );
        }
        Badge::Type(CardType::Enchantment) => {
            sparkle(&mut icon, ink, 7., 8.7, 5.3);
            sparkle(&mut icon, ink, 12.1, 4.1, 2.6);
        }
        Badge::Type(CardType::Artifact) => stroke(
            &mut icon,
            ink,
            &[
                &[
                    (8., 1.9),
                    (13.5, 5.0),
                    (13.5, 11.2),
                    (8., 14.3),
                    (2.5, 11.2),
                    (2.5, 5.0),
                    (8., 1.9),
                ],
                &[(2.5, 5.0), (8., 8.1), (13.5, 5.0)],
                &[(8., 8.1), (8., 14.3)],
            ],
        ),
        Badge::Type(CardType::Land) => {
            stroke(
                &mut icon,
                ink,
                &[&[
                    (1.7, 12.4),
                    (6.1, 5.3),
                    (9., 9.0),
                    (11., 7.2),
                    (14.3, 12.4),
                    (1.7, 12.4),
                ]],
            );
            oval(&mut icon, ink, 11.5, 3.9, 1.3, 1.3);
        }
        Badge::Type(CardType::Battle) => stroke(
            &mut icon,
            ink,
            &[
                &[
                    (2.5, 2.6),
                    (4.7, 3.1),
                    (12., 10.4),
                    (10.4, 12.),
                    (3.1, 4.7),
                    (2.5, 2.6),
                ],
                &[(13.5, 2.6), (11.3, 3.1), (9., 5.4)],
                &[(6.4, 8.3), (3.0, 11.7)],
                &[(9.7, 12.7), (12.6, 9.8)],
                &[(3.3, 9.8), (6.1, 12.6)],
            ],
        ),
        Badge::Type(CardType::Conspiracy) => stroke(
            &mut icon,
            ink,
            &[
                &[
                    (1.8, 3.1),
                    (14.2, 3.1),
                    (14.2, 10.5),
                    (7., 10.5),
                    (4.0, 13.2),
                    (4., 10.5),
                    (1.8, 10.5),
                    (1.8, 3.1),
                ],
                &[(4.6, 6.8), (11.4, 6.8)],
            ],
        ),
        Badge::Type(CardType::Dungeon) => stroke(
            &mut icon,
            ink,
            &[
                &[(2.5, 13.2), (2.5, 3.1), (13.5, 3.1), (13.5, 13.2)],
                &[
                    (2.5, 13.2),
                    (5.4, 13.2),
                    (5.4, 10.9),
                    (8., 10.9),
                    (8., 8.5),
                    (10.6, 8.5),
                    (10.6, 6.1),
                    (13.5, 6.1),
                ],
            ],
        ),
        Badge::Type(CardType::Kindred) => stroke(
            &mut icon,
            ink,
            &[
                &[
                    (7.2, 6.1),
                    (5.3, 4.5),
                    (3.0, 5.1),
                    (1.9, 8.),
                    (3.0, 10.9),
                    (5.3, 11.5),
                    (7.2, 9.9),
                ],
                &[
                    (8.8, 6.1),
                    (10.7, 4.5),
                    (13., 5.1),
                    (14.1, 8.),
                    (13., 10.9),
                    (10.7, 11.5),
                    (8.8, 9.9),
                ],
                &[(5.6, 8.), (10.4, 8.)],
            ],
        ),
        Badge::Type(CardType::Phenomenon) => {
            sparkle(&mut icon, ink, 8., 8., 6.3);
            oval(&mut icon, ink, 2.8, 3.3, 0.8, 0.8);
            oval(&mut icon, ink, 13.2, 12.7, 0.8, 0.8);
        }
        Badge::Type(CardType::Plane) => {
            stroke(
                &mut icon,
                ink,
                &[
                    &[
                        (8., 2.3),
                        (12.9, 5.2),
                        (12.9, 10.8),
                        (8., 13.7),
                        (3.1, 10.8),
                        (3.1, 5.2),
                        (8., 2.3),
                    ],
                    &[(1.8, 8.), (14.2, 8.)],
                    &[(8., 2.3), (6.1, 8.), (8., 13.7)],
                ],
            );
        }
        Badge::Type(CardType::Planeswalker) => stroke(
            &mut icon,
            ink,
            &[&[
                (2.2, 4.8),
                (5.0, 7.2),
                (8., 2.6),
                (11., 7.2),
                (13.8, 4.8),
                (12.2, 12.3),
                (3.8, 12.3),
                (2.2, 4.8),
            ]],
        ),
        Badge::Type(CardType::Scheme) => stroke(
            &mut icon,
            ink,
            &[
                &[
                    (3.5, 2.5),
                    (10.2, 2.5),
                    (12.5, 4.8),
                    (12.5, 13.5),
                    (3.5, 13.5),
                    (3.5, 2.5),
                ],
                &[(6., 7.2), (10.1, 7.2)],
                &[(6., 10.), (10.1, 10.)],
            ],
        ),
        Badge::Type(CardType::Vanguard) => stroke(
            &mut icon,
            ink,
            &[&[
                (4., 13.8),
                (4., 2.2),
                (12.6, 3.7),
                (9.6, 6.1),
                (12.6, 8.1),
                (4., 8.1),
            ]],
        ),
        Badge::Rarity(rarity) => draw_rarity(&mut icon, rarity, dark),
        Badge::Token => stroke(
            &mut icon,
            ink,
            &[&[(3.7, 4.), (12.3, 4.)], &[(8., 4.), (8., 12.5)]],
        ),
        Badge::Color(color) => draw_color(&mut icon, color),
        Badge::AnyFilter => {
            oval(&mut icon, [189, 199, 193], 8., 8., 7.5, 7.5);
            oval(&mut icon, [33, 37, 34], 8., 8., 4.7, 4.7);
            oval(&mut icon, [189, 199, 193], 8., 8., 3., 3.);
        }
        Badge::Multicolor => {
            oval(&mut icon, [241, 210, 135], 8., 8., 7.5, 7.5);
            fill(
                &mut icon,
                [48, 36, 20],
                &[
                    (8., 2.8),
                    (9.5, 6.5),
                    (13.2, 8.),
                    (9.5, 9.5),
                    (8., 13.2),
                    (6.5, 9.5),
                    (2.8, 8.),
                    (6.5, 6.5),
                ],
            );
        }
        Badge::Foil => {
            stroke(
                &mut icon,
                ink,
                &[&[(8., 2.), (2.5, 2.), (2.5, 14.), (12., 14.), (12., 9.)]],
            );
            sparkle(&mut icon, ink, 11.5, 4.5, 3.5);
            sparkle(&mut icon, ink, 6.5, 9., 2.);
        }
        Badge::Etched => {
            stroke(
                &mut icon,
                ink,
                &[
                    &[(10., 4.), (3., 4.), (3., 14.), (11., 14.), (11., 8.)],
                    &[(6., 8.), (12., 2.)],
                    &[(7.5, 10.5), (14.5, 3.5)],
                ],
            );
        }
        Badge::Refresh => stroke(
            &mut icon,
            ink,
            &[
                &[
                    (13.5, 6.1),
                    (12.6, 4.4),
                    (11.2, 3.2),
                    (9.5, 2.5),
                    (7.5, 2.4),
                    (5.6, 2.9),
                    (4.0, 4.0),
                    (2.9, 5.6),
                    (2.4, 7.5),
                    (2.5, 9.5),
                    (3.3, 11.3),
                    (4.7, 12.7),
                    (6.4, 13.5),
                    (8.4, 13.7),
                    (10.3, 13.3),
                    (12.0, 12.2),
                    (13.2, 10.7),
                ],
                &[(10.0, 6.0), (13.7, 6.5), (14.2, 2.8)],
            ],
        ),
        Badge::Sun => {
            oval(&mut icon, ink, 8., 8., 3.2, 3.2);
            stroke(
                &mut icon,
                ink,
                &[
                    &[(8., 1.5), (8., 2.8)],
                    &[(8., 13.2), (8., 14.5)],
                    &[(1.5, 8.), (2.8, 8.)],
                    &[(13.2, 8.), (14.5, 8.)],
                    &[(3.4, 3.4), (4.3, 4.3)],
                    &[(11.7, 11.7), (12.6, 12.6)],
                    &[(3.4, 12.6), (4.3, 11.7)],
                    &[(11.7, 4.3), (12.6, 3.4)],
                ],
            );
        }
        Badge::Moon => {
            let mut crescent = PathBuilder::new();
            crescent.move_to(7.7, 1.8);
            crescent.cubic_to(1.7, 2.4, 0.1, 10.1, 5.2, 13.3);
            crescent.cubic_to(8.7, 15.6, 13.5, 13.7, 14.4, 9.5);
            crescent.cubic_to(9.4, 12.1, 4.5, 6.7, 7.7, 1.8);
            crescent.close();
            if let Some(path) = crescent.finish() {
                icon.fill_path(&path, &paint(ink), FillRule::Winding, scale(), None);
            }
        }
        Badge::Unknown => {
            stroke(
                &mut icon,
                ink,
                &[&[
                    (5.1, 5.2),
                    (5.6, 3.8),
                    (7.7, 2.9),
                    (9.9, 3.8),
                    (10.6, 5.3),
                    (9.8, 6.9),
                    (8., 8.4),
                    (8., 9.7),
                ]],
            );
            oval(&mut icon, ink, 8., 12.8, 1., 1.);
        }
    }
    icon
}

fn draw_creature(icon: &mut Pixmap, ink: Ink) {
    let mut head = PathBuilder::new();
    head.move_to(8., 2.6);
    head.cubic_to(10.2, 2.6, 11.8, 3.8, 12.4, 5.7);
    head.line_to(14.4, 5.1);
    head.quad_to(14.5, 7.7, 12.8, 8.7);
    head.cubic_to(12.6, 11.6, 10.6, 13.6, 8., 13.6);
    head.cubic_to(5.4, 13.6, 3.4, 11.6, 3.2, 8.7);
    head.quad_to(1.5, 7.7, 1.6, 5.1);
    head.line_to(3.6, 5.7);
    head.cubic_to(4.2, 3.8, 5.8, 2.6, 8., 2.6);
    head.close();
    for x in [5.9, 10.1] {
        head.push_circle(x, 8.1, 1.05);
    }
    if let Some(path) = head.finish() {
        icon.fill_path(&path, &paint(ink), FillRule::EvenOdd, scale(), None);
    }
}

pub fn mana_palette(color: Option<CardColor>) -> (Ink, Ink) {
    match color {
        Some(CardColor::White) => ([250, 239, 196], [53, 42, 23]),
        Some(CardColor::Blue) => ([167, 213, 241], [20, 45, 70]),
        Some(CardColor::Black) => ([201, 188, 207], [42, 26, 47]),
        Some(CardColor::Red) => ([247, 158, 125], [68, 23, 18]),
        Some(CardColor::Green) => ([172, 217, 171], [21, 54, 35]),
        None => ([210, 214, 218], [45, 49, 56]),
    }
}

// Sleeveleaf's own silhouettes, drawn for legibility at toolbar size.
fn draw_color(icon: &mut Pixmap, color: Option<CardColor>) {
    let (disc, ink) = mana_palette(color);
    oval(icon, disc, 8., 8., 7.5, 7.5);
    let mut path = PathBuilder::new();
    match color {
        Some(CardColor::White) => {
            oval(icon, ink, 8., 8., 2.8, 2.8);
            for ray in 0_u8..8 {
                let (y, x) = (f32::from(ray) * std::f32::consts::FRAC_PI_4).sin_cos();
                fill(
                    icon,
                    ink,
                    &[
                        (8. + 3.4 * x - 0.8 * y, 8. + 3.4 * y + 0.8 * x),
                        (8. + 5.7 * x, 8. + 5.7 * y),
                        (8. + 3.4 * x + 0.8 * y, 8. + 3.4 * y - 0.8 * x),
                    ],
                );
            }
        }
        Some(CardColor::Blue) => {
            path.move_to(8.7, 2.7);
            path.cubic_to(8.9, 5.4, 12.2, 7.8, 12.2, 10.);
            path.cubic_to(12.2, 14.8, 3.8, 14.8, 3.8, 10.);
            path.cubic_to(3.8, 7.4, 6.8, 5.6, 8.7, 2.7);
            path.close();
        }
        Some(CardColor::Black) => {
            path.move_to(5.7, 12.7);
            path.line_to(5.3, 10.7);
            path.cubic_to(1.7, 9.9, 2.8, 3.5, 8., 3.5);
            path.cubic_to(13.2, 3.5, 14.3, 9.9, 10.7, 10.7);
            path.line_to(10.3, 12.7);
            path.close();
        }
        Some(CardColor::Red) => {
            path.move_to(12.9, 3.7);
            path.cubic_to(11.4, 6., 13.6, 9.2, 12.1, 11.6);
            path.cubic_to(10.3, 14.4, 5.4, 14.4, 3.8, 11.8);
            path.cubic_to(2.4, 9.6, 3.8, 7.3, 6., 6.6);
            path.cubic_to(5.4, 7.7, 5.5, 8.7, 6.2, 9.2);
            path.cubic_to(5.9, 6., 8.8, 5.5, 8.9, 2.5);
            path.cubic_to(10.6, 3.6, 10.9, 5., 10.2, 6.8);
            path.cubic_to(11.1, 6., 11.4, 4.5, 12.9, 3.7);
            path.close();
        }
        Some(CardColor::Green) => {
            path.move_to(6.7, 13.1);
            path.line_to(7., 10.8);
            path.cubic_to(2.6, 12.2, 2.1, 8.3, 4.6, 7.3);
            path.cubic_to(3.9, 5.4, 5.5, 4.3, 6.8, 4.6);
            path.cubic_to(7.7, 1.7, 11.1, 3.1, 10.9, 5.3);
            path.cubic_to(13.5, 5.5, 14., 9.3, 11.6, 10.3);
            path.cubic_to(10.7, 10.8, 9.8, 10.9, 9., 10.7);
            path.line_to(9.4, 13.1);
            path.close();
        }
        None => fill(icon, ink, &[(8., 2.8), (12.2, 8.), (8., 13.2), (3.8, 8.)]),
    }
    if let Some(path) = path.finish() {
        icon.fill_path(&path, &paint(ink), FillRule::Winding, scale(), None);
    }
    match color {
        Some(CardColor::Blue) => oval(icon, disc, 6.2, 10.2, 0.75, 1.15),
        Some(CardColor::Black) => {
            oval(icon, disc, 5.7, 8.2, 1.15, 1.05);
            oval(icon, disc, 10.3, 8.2, 1.15, 1.05);
            fill(icon, disc, &[(8., 9.1), (8.6, 10.7), (7.4, 10.7)]);
        }
        Some(CardColor::Red) => {
            let mut curl = PathBuilder::new();
            curl.move_to(9.8, 8.);
            curl.cubic_to(8.8, 9.7, 9.9, 10.5, 9.2, 11.5);
            curl.cubic_to(8.6, 12.4, 6.6, 12.1, 6.8, 11.);
            curl.cubic_to(6.9, 9.5, 8.8, 9.6, 9.8, 8.);
            curl.close();
            if let Some(path) = curl.finish() {
                icon.fill_path(&path, &paint(disc), FillRule::Winding, scale(), None);
            }
        }
        _ => {}
    }
}

fn draw_oracle_symbol(symbol: SymbolIcon) -> Pixmap {
    let mut icon = blank_icon();
    let (neutral, ink) = mana_palette(None);
    match symbol {
        SymbolIcon::Mana(color) => draw_color(&mut icon, color),
        SymbolIcon::Mark(mark) => draw_game_mark(&mut icon, mark),
        SymbolIcon::Phyrexian(color) => {
            let (disc, ink) = mana_palette(color);
            oval(&mut icon, disc, 8., 8., 7.5, 7.5);
            draw_phyrexian(&mut icon, ink);
        }
        SymbolIcon::Hybrid(left, right, phyrexian) => {
            draw_split_disc(&mut icon, mana_palette(left).0, mana_palette(Some(right)).0);
            if phyrexian {
                draw_phyrexian(&mut icon, ink);
            } else {
                place_small_mana(&mut icon, left, 5., 5.);
                place_small_mana(&mut icon, Some(right), 11., 11.);
            }
        }
        SymbolIcon::TwoOrColor(color) => {
            draw_split_disc(&mut icon, neutral, mana_palette(Some(color)).0);
            stroke(
                &mut icon,
                ink,
                &[&[
                    (3.5, 3.9),
                    (4.4, 3.1),
                    (5.7, 3.2),
                    (6.2, 4.),
                    (5.8, 5.),
                    (3.5, 6.8),
                    (6.2, 6.8),
                ]],
            );
            place_small_mana(&mut icon, Some(color), 11., 11.);
        }
        SymbolIcon::Half(color) => {
            let mut half = blank_icon();
            draw_color(&mut half, Some(color));
            if let Some(mut mask) = Mask::new(SIDE, SIDE)
                && let Some(rect) = Rect::from_ltrb(0., 0., 8., 16.)
            {
                mask.fill_path(
                    &PathBuilder::from_rect(rect),
                    FillRule::Winding,
                    false,
                    scale(),
                );
                half.apply_mask(&mask);
            }
            icon = half;
        }
    }
    icon
}

fn draw_split_disc(icon: &mut Pixmap, left: Ink, right: Ink) {
    oval(icon, left, 8., 8., 7.5, 7.5);
    // Rotate the lower semicircle so the two inks meet on a diagonal.
    let mut arc = PathBuilder::new();
    arc.move_to(0.5, 8.);
    arc.cubic_to(0.5, 12.142, 3.858, 15.5, 8., 15.5);
    arc.cubic_to(12.142, 15.5, 15.5, 12.142, 15.5, 8.);
    arc.close();
    if let Some(path) = arc.finish() {
        let transform = Transform::from_rotate_at(-45., 8., 8.).post_concat(scale());
        icon.fill_path(&path, &paint(right), FillRule::Winding, transform, None);
    }
}

fn place_small_mana(icon: &mut Pixmap, color: Option<CardColor>, x: f32, y: f32) {
    const FACTOR: f32 = 0.48;
    let mut small = blank_icon();
    draw_color(&mut small, color);
    icon.draw_pixmap(
        0,
        0,
        small.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..PixmapPaint::default()
        },
        Transform::from_scale(FACTOR, FACTOR)
            .post_translate((x - 8. * FACTOR) * 3., (y - 8. * FACTOR) * 3.),
        None,
    );
}

fn draw_phyrexian(icon: &mut Pixmap, ink: Ink) {
    // Use an outlined oval so hybrid colors stay visible through the mark.
    if let Some(path) = Rect::from_ltrb(4.5, 5.2, 11.5, 10.8).and_then(PathBuilder::from_oval) {
        icon.stroke_path(
            &path,
            &paint(ink),
            &Stroke {
                width: 1.25,
                ..Stroke::default()
            },
            scale(),
            None,
        );
    }
    stroke(icon, ink, &[&[(8., 3.), (8., 13.)]]);
}

fn draw_game_mark(icon: &mut Pixmap, mark: GameMark) {
    use GameMark::*;
    let (disc, ink) = match mark {
        Untap => ([45, 49, 56], [243, 244, 241]),
        Energy => ([253, 213, 135], [71, 44, 13]),
        Snow => ([240, 244, 245], [57, 78, 93]),
        _ => mana_palette(None),
    };
    if mark == Untap {
        oval(icon, [166, 174, 178], 8., 8., 7.5, 7.5);
    }
    let radius = if mark == Untap { 6.7 } else { 7.5 };
    oval(icon, disc, 8., 8., radius, radius);
    match mark {
        Tap | Untap => {
            let y = |y| if mark == Untap { 16. - y } else { y };
            stroke(
                icon,
                ink,
                &[&[
                    (3.7, y(9.7)),
                    (4.4, y(7.)),
                    (6.6, y(5.2)),
                    (9.6, y(5.2)),
                    (11.4, y(6.7)),
                ]],
            );
            fill(icon, ink, &[(9.1, y(8.9)), (12.7, y(9.1)), (12.7, y(5.4))]);
        }
        Energy => fill(
            icon,
            ink,
            &[
                (8.4, 2.6),
                (4.5, 8.8),
                (7.4, 8.8),
                (6.1, 13.4),
                (11.5, 6.8),
                (8.5, 6.8),
                (10.1, 2.6),
            ],
        ),
        Snow => {
            for ray in 0_u8..6 {
                let (y, x) = (f32::from(ray) * std::f32::consts::FRAC_PI_3).sin_cos();
                let tip = (8. + 4.8 * x, 8. + 4.8 * y);
                stroke(
                    icon,
                    ink,
                    &[
                        &[(8., 8.), tip],
                        &[
                            (8. + 3.2 * x - y, 8. + 3.2 * y + x),
                            tip,
                            (8. + 3.2 * x + y, 8. + 3.2 * y - x),
                        ],
                    ],
                );
            }
        }
        Paw => {
            for (x, y) in [(4.2, 6.4), (6.6, 4.7), (9.4, 4.7), (11.8, 6.4)] {
                oval(icon, ink, x, y, 0.95, 1.25);
            }
            oval(icon, ink, 8., 10.4, 3.1, 2.1);
        }
        Planeswalker => fill(
            icon,
            ink,
            &[
                (3., 6.8),
                (5.4, 8.),
                (5.4, 4.9),
                (7., 6.6),
                (8., 2.9),
                (9., 6.6),
                (10.6, 4.9),
                (10.6, 8.),
                (13., 6.8),
                (11.4, 10.7),
                (8., 13.),
                (4.6, 10.7),
            ],
        ),
        Chaos => {
            for (x, y) in [(5.2, 6.), (10.8, 6.), (8., 10.9)] {
                oval(icon, ink, x, y, 1.9, 1.9);
            }
        }
        Acorn => {
            oval(icon, ink, 8., 9., 2.8, 3.5);
            oval(icon, ink, 8., 6.8, 3.8, 1.6);
            stroke(icon, ink, &[&[(8., 5.9), (9., 4.)]]);
        }
        Ticket => {
            fill(
                icon,
                ink,
                &[(3.8, 5.3), (12.2, 5.3), (12.2, 10.7), (3.8, 10.7)],
            );
            for x in [3.8, 12.2] {
                oval(icon, disc, x, 8., 1.1, 1.1);
            }
        }
        Legendary => sparkle(icon, ink, 8., 8., 5.3),
        LandDrop => stroke(
            icon,
            ink,
            &[&[
                (3.1, 11.2),
                (6.6, 5.4),
                (9.3, 10.),
                (10.8, 8.1),
                (12.9, 11.2),
            ]],
        ),
    }
}

fn draw_rarity(icon: &mut Pixmap, rarity: Rarity, dark: bool) {
    let ink = match (rarity, dark) {
        (Rarity::Common, true) => [185, 192, 187],
        (Rarity::Common, false) => [70, 77, 73],
        (Rarity::Uncommon, true) => [190, 217, 231],
        (Rarity::Uncommon, false) => [61, 93, 111],
        (Rarity::Rare, true) => [244, 211, 126],
        (Rarity::Rare, false) => [135, 96, 17],
        (Rarity::Mythic, true) => [252, 153, 111],
        (Rarity::Mythic, false) => [168, 64, 34],
        (Rarity::Special, true) => [216, 186, 246],
        (Rarity::Special, false) => [111, 62, 154],
        (Rarity::Bonus, true) => [133, 225, 209],
        (Rarity::Bonus, false) => [24, 110, 97],
    };
    let diamond = [(8., 2.3), (13.7, 8.), (8., 13.7), (2.3, 8.)];
    match rarity {
        Rarity::Common => stroke(icon, ink, &[&diamond, &[(2.3, 8.), (8., 2.3)]]),
        Rarity::Uncommon => {
            stroke(icon, ink, &[&diamond, &[(2.3, 8.), (8., 2.3)]]);
            fill(icon, ink, &[(2.3, 8.), (13.7, 8.), (8., 13.7)]);
        }
        Rarity::Rare => fill(icon, ink, &diamond),
        Rarity::Mythic => sparkle(icon, ink, 8., 8., 6.4),
        Rarity::Special => stroke(
            icon,
            ink,
            &[&[(8., 2.1), (14., 12.7), (2., 12.7), (8., 2.1)]],
        ),
        Rarity::Bonus => stroke(
            icon,
            ink,
            &[&[(8., 3.1), (8., 12.9)], &[(3.1, 8.), (12.9, 8.)]],
        ),
    }
}

fn sparkle(icon: &mut Pixmap, ink: Ink, x: f32, y: f32, r: f32) {
    let q = r * 0.25;
    fill(
        icon,
        ink,
        &[
            (x, y - r),
            (x + q, y - q),
            (x + r, y),
            (x + q, y + q),
            (x, y + r),
            (x - q, y + q),
            (x - r, y),
            (x - q, y - q),
        ],
    );
}

fn oval(icon: &mut Pixmap, ink: Ink, x: f32, y: f32, rx: f32, ry: f32) {
    if let Some(path) =
        Rect::from_ltrb(x - rx, y - ry, x + rx, y + ry).and_then(PathBuilder::from_oval)
    {
        icon.fill_path(&path, &paint(ink), FillRule::Winding, scale(), None);
    }
}

fn fill(icon: &mut Pixmap, ink: Ink, points: &[Point]) {
    let mut builder = PathBuilder::new();
    add_line(&mut builder, points);
    builder.close();
    if let Some(path) = builder.finish() {
        icon.fill_path(&path, &paint(ink), FillRule::Winding, scale(), None);
    }
}

fn stroke(icon: &mut Pixmap, ink: Ink, lines: &[&[Point]]) {
    let mut builder = PathBuilder::new();
    for line in lines {
        add_line(&mut builder, line);
    }
    if let Some(path) = builder.finish() {
        icon.stroke_path(
            &path,
            &paint(ink),
            &Stroke {
                width: 1.4,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            },
            scale(),
            None,
        );
    }
}

fn add_line(builder: &mut PathBuilder, points: &[Point]) {
    if let Some((&(x, y), rest)) = points.split_first() {
        builder.move_to(x, y);
        for &(x, y) in rest {
            builder.line_to(x, y);
        }
    }
}

fn paint(ink: Ink) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(ink[0], ink[1], ink[2], 255);
    paint
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CARD_TYPES, RARITIES};

    #[test]
    fn oracle_uses_the_same_color_badge_and_draws_both_hybrid_colors() {
        let icons = Icons::new(false, &[], &[]);
        let white = Some(CardColor::White);
        let blue = CardColor::Blue;
        assert_eq!(
            icons.symbol(SymbolIcon::Mana(white)),
            icons.get(Badge::Color(white))
        );
        let hybrid = draw_oracle_symbol(SymbolIcon::Hybrid(white, blue, false));
        for color in [white, Some(blue)] {
            let ([r, g, b], _) = mana_palette(color);
            assert!(hybrid.pixels().iter().any(|pixel| pixel.alpha() == 255
                && (pixel.red(), pixel.green(), pixel.blue()) == (r, g, b)));
        }
    }

    #[test]
    fn missing_badge_uses_unknown_icon() {
        let icons = Icons::new(false, &[CardType::Creature], &[Rarity::Common]);
        assert_eq!(
            icons.get(Badge::Type(CardType::Land)),
            icons.get(Badge::Unknown)
        );
    }

    #[test]
    fn creature_badge_has_two_eye_cutouts_in_both_themes() {
        for dark in [false, true] {
            let icon = raster(Badge::Type(CardType::Creature), dark);
            let (rows, _) = icon.pixels().as_chunks::<{ SIDE as usize }>();
            let rows_with_two_eyes = rows.iter().filter(|row| {
                row.first().is_some_and(|pixel| pixel.alpha() == 0)
                    && row.last().is_some_and(|pixel| pixel.alpha() == 0)
                    && row
                        .chunk_by(|a, b| (a.alpha() >= 128) == (b.alpha() >= 128))
                        .count()
                        == 7
            });
            assert!(rows_with_two_eyes.count() >= 3);
        }
    }

    #[test]
    fn every_summary_icon_draws_on_both_themes() {
        let badges = CARD_TYPES
            .into_iter()
            .map(Badge::Type)
            .chain(RARITIES.into_iter().map(Badge::Rarity))
            .chain(extra_badges())
            .chain([Badge::Unknown]);
        for badge in badges {
            for dark in [false, true] {
                let pixels = raster(badge, dark);
                assert!(
                    pixels.pixels().iter().any(|pixel| pixel.alpha() == 255),
                    "{badge:?}"
                );
                assert!(
                    pixels.pixels().iter().any(|pixel| pixel.alpha() == 0),
                    "{badge:?}"
                );
            }
        }
    }
}
