use iced::{
    Color, ContentFit, Element, Length, Point, Rectangle, Renderer, Size, Theme,
    advanced::image::Renderer as _,
    mouse,
    time::Instant,
    widget::{Stack, canvas, container, image::Handle},
    window,
};
use sleeveleaf::catalog::Rarity;
use std::{cell::Cell, f32::consts::TAU, time::Duration};

const GUTTER: f32 = 6.0;
const ART_GAP: f32 = 1.2;
const FRAME_TIME: Duration = Duration::from_millis(32);
const SWEEP_PERIOD: Duration = Duration::from_millis(2400);
const PULSE_PERIOD: Duration = Duration::from_millis(3200);
const BASE_ANGLE: f32 = 0.92;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Hover,
    Continuous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Iridescent,
    Gold,
    Silver,
    Copper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RimColors {
    base: Tone,
    sweep: Tone,
}

impl RimColors {
    fn for_card(rarity: Option<Rarity>, finish: &str) -> Option<Self> {
        let metal = match rarity {
            Some(Rarity::Rare) => Some(Tone::Gold),
            Some(Rarity::Uncommon) => Some(Tone::Silver),
            Some(Rarity::Mythic) => Some(Tone::Copper),
            _ => None,
        };
        let foil = (finish == "foil").then_some(Tone::Iridescent);
        Some(Self {
            base: metal.or(foil)?,
            sweep: foil.or(metal)?,
        })
    }

    fn base_palette(self, dark: bool) -> Palette {
        let mut base = palette(self.base, dark);
        if dark || self.sweep == self.base {
            return base;
        }
        // Keep a hint of foil on light metallic edges even when idle.
        let mix = |metal, tint| {
            let value = (3 * u16::from(metal) + u16::from(tint)) / 4;
            u8::try_from(value).unwrap_or(metal)
        };
        for ((r, g, b), (tr, tg, tb)) in base.iter_mut().zip(palette(self.sweep, false)) {
            (*r, *g, *b) = (mix(*r, tr), mix(*g, tg), mix(*b, tb));
        }
        base
    }
}

/// Keep the artwork and the glow on separate layers. The canvas
/// never changes the image or handles clicks.
pub fn frame<'a, Message: 'a>(
    rarity: Option<Rarity>,
    finish: &str,
    motion: Motion,
    height: f32,
    image: Option<&Handle>,
    art: impl FnOnce(f32) -> Element<'a, Message>,
) -> Element<'a, Message> {
    let Some(colors) = RimColors::for_card(rarity, finish) else {
        return art(height);
    };

    Stack::new()
        .push(container(art(height - 2.0 * GUTTER)).padding(GUTTER))
        .push_under(
            canvas(Rim {
                colors,
                motion,
                image: image.cloned(),
            })
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .into()
}

struct Rim {
    colors: RimColors,
    motion: Motion,
    image: Option<Handle>,
}

#[derive(Default)]
struct State {
    animation: Animation,
    base: canvas::Cache,
    base_key: Cell<Option<(Rectangle, bool, RimColors)>>,
}

#[derive(Default)]
struct Animation {
    started: Option<Instant>,
    elapsed: Duration,
}

struct RimPattern {
    angle: f32,
    opacity: f32,
    stops: [f32; 5],
}

impl Animation {
    /// Returns true only while a new frame is needed.
    fn advance(&mut self, motion: Motion, now: Instant, hovered: bool) -> bool {
        if motion == Motion::Hover && !hovered {
            *self = Self::default();
            return false;
        }
        let started = *self.started.get_or_insert(now);
        self.elapsed = now.saturating_duration_since(started);
        true
    }

    fn accent(&self, dark: bool) -> Option<RimPattern> {
        self.started?;
        let elapsed = self.elapsed.as_secs_f32();
        Some(if dark {
            RimPattern {
                angle: 0.65 + TAU * (elapsed / SWEEP_PERIOD.as_secs_f32()).fract(),
                opacity: (elapsed / 0.22).min(1.0),
                stops: [0.0, 0.12, 1.0, 0.75, 0.0],
            }
        } else {
            let phase = TAU * (elapsed / PULSE_PERIOD.as_secs_f32()).fract();
            RimPattern {
                // Keep the colors fixed in place and vary the entire halo together.
                angle: BASE_ANGLE,
                opacity: 0.34 * (1.0 - phase.cos()),
                stops: [0.65; 5],
            }
        })
    }
}

impl<Message> canvas::Program<Message> for Rim {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let hovered = cursor.is_over(bounds);
        if let canvas::Event::Window(window::Event::RedrawRequested(now)) = event {
            state
                .animation
                .advance(self.motion, *now, hovered)
                .then(|| canvas::Action::request_redraw_at(*now + FRAME_TIME))
        } else if self.motion == Motion::Hover && hovered != state.animation.started.is_some() {
            // Mouse movement can start the animation even if the app is otherwise idle.
            Some(canvas::Action::request_redraw())
        } else {
            None
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let image_size = self.image.as_ref().and_then(|h| renderer.measure_image(h));
        let Some(outline) = outline(bounds.size(), image_size) else {
            return vec![];
        };
        let dark = theme.palette().background.r < 0.45;
        let key = Some((outline, dark, self.colors));
        if state.base_key.replace(key) != key {
            state.base.clear();
        }
        let base = state.base.draw(renderer, bounds.size(), |frame| {
            draw_rim(
                frame,
                outline,
                RimPaint::Base(self.colors.base_palette(dark)),
                dark,
                RimPattern {
                    angle: BASE_ANGLE,
                    opacity: if dark { 0.64 } else { 0.85 },
                    stops: [0.48, 0.53, 0.62, 0.40, 0.58],
                },
            );
        });
        if let Some(accent) = state.animation.accent(dark) {
            let mut frame = canvas::Frame::new(renderer, bounds.size());
            draw_rim(
                &mut frame,
                outline,
                RimPaint::Accent(self.colors.sweep),
                dark,
                accent,
            );
            vec![base, frame.into_geometry()]
        } else {
            vec![base]
        }
    }
}

fn outline(bounds: Size, image: Option<Size<u32>>) -> Option<Rectangle> {
    let area = Size::new(bounds.width - GUTTER * 2.0, bounds.height - GUTTER * 2.0);
    if area.width <= 0.0 || area.height <= 0.0 {
        return None;
    }
    let art = image
        .filter(|s| s.width > 0 && s.height > 0)
        .map_or(area, |s| {
            ContentFit::Contain.fit((s.width, s.height).into(), area)
        });
    Some(Rectangle {
        x: (bounds.width - art.width) / 2.0 - ART_GAP,
        y: (bounds.height - art.height) / 2.0 - ART_GAP,
        width: art.width + ART_GAP * 2.0,
        height: art.height + ART_GAP * 2.0,
    })
}

type Palette = [(u8, u8, u8); 5];

fn palette(tone: Tone, dark: bool) -> Palette {
    match (tone, dark) {
        (Tone::Iridescent, true) => [
            (99, 222, 243),
            (134, 139, 255),
            (234, 134, 235),
            (255, 181, 178),
            (142, 235, 213),
        ],
        (Tone::Iridescent, false) => [
            (2, 134, 170),
            (95, 92, 213),
            (173, 76, 195),
            (209, 99, 134),
            (0, 149, 129),
        ],
        (Tone::Gold, true) => [
            (230, 160, 53),
            (248, 198, 93),
            (255, 237, 167),
            (255, 216, 112),
            (229, 171, 56),
        ],
        (Tone::Gold, false) => [
            (164, 107, 21),
            (191, 131, 30),
            (208, 154, 42),
            (193, 139, 34),
            (157, 104, 20),
        ],
        (Tone::Silver, true) => [
            (164, 183, 197),
            (192, 209, 221),
            (237, 244, 249),
            (213, 227, 236),
            (168, 186, 200),
        ],
        (Tone::Silver, false) => [
            (97, 113, 127),
            (115, 132, 145),
            (141, 156, 169),
            (122, 138, 152),
            (92, 109, 124),
        ],
        (Tone::Copper, true) => [
            (243, 108, 72),
            (255, 142, 94),
            (255, 204, 167),
            (255, 173, 120),
            (235, 93, 66),
        ],
        (Tone::Copper, false) => [
            (175, 55, 33),
            (202, 72, 39),
            (226, 104, 55),
            (211, 85, 44),
            (158, 48, 30),
        ],
    }
}

fn rim_strokes(dark: bool) -> &'static [(f32, f32)] {
    if dark {
        // The translucent outer strokes read as a glow against a dark surface.
        &[(9.0, 0.09), (5.0, 0.20), (2.8, 0.30), (1.3, 0.78)]
    } else {
        // A pale surface needs a stronger, wider colored edge. Keep the
        // outer strokes progressively softer so it still reads as a halo.
        &[
            (9.4, 0.13),
            (7.8, 0.22),
            (6.0, 0.32),
            (4.2, 0.50),
            (2.2, 1.0),
        ]
    }
}

enum RimPaint {
    Base(Palette),
    Accent(Tone),
}

fn draw_rim(
    frame: &mut canvas::Frame,
    outline: Rectangle,
    paint: RimPaint,
    dark: bool,
    pattern: RimPattern,
) {
    let path = canvas::Path::rounded_rectangle(outline.position(), outline.size(), 4.0.into());
    let (sin, cos) = pattern.angle.sin_cos();
    let extent = (cos.abs() * outline.width + sin.abs() * outline.height) / 2.0;
    let center = outline.center();
    let start = Point::new(center.x - extent * cos, center.y - extent * sin);
    let end = Point::new(center.x + extent * cos, center.y + extent * sin);
    let (edge, halo) = match paint {
        RimPaint::Base(colors) => (colors, colors),
        // Keep the highlight bright, with enough color in the light halo.
        RimPaint::Accent(tone) => (palette(tone, true), palette(tone, dark)),
    };
    for &(width, gain) in rim_strokes(dark) {
        let colors = if width / 2.0 <= ART_GAP { edge } else { halo };
        let gradient = [0.0, 0.25, 0.52, 0.75, 1.0]
            .into_iter()
            .zip(colors)
            .zip(pattern.stops)
            .fold(
                canvas::gradient::Linear::new(start, end),
                |gradient, ((at, (r, g, b)), stop)| {
                    gradient.add_stop(
                        at,
                        Color::from_rgba8(r, g, b, pattern.opacity * gain * stop),
                    )
                },
            );
        frame.stroke(
            &path,
            canvas::Stroke {
                width,
                style: canvas::Style::Gradient(gradient.into()),
                ..canvas::Stroke::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_foil_gets_the_iridescent_frame() {
        for (finish, art_height) in [("nonfoil", 210.0), ("foil", 198.0), ("etched", 210.0)] {
            let _ = frame::<()>(None, finish, Motion::Hover, 210.0, None, |height| {
                assert_eq!(height, art_height);
                iced::widget::space().height(height).into()
            });
        }
    }

    #[test]
    fn metallic_rarities_get_distinct_rims_and_keep_the_foil_sweep() {
        for (rarity, metal) in [
            (Rarity::Rare, Tone::Gold),
            (Rarity::Uncommon, Tone::Silver),
            (Rarity::Mythic, Tone::Copper),
        ] {
            for (finish, sweep) in [
                ("nonfoil", metal),
                ("etched", metal),
                ("foil", Tone::Iridescent),
            ] {
                assert_eq!(
                    RimColors::for_card(Some(rarity), finish),
                    Some(RimColors { base: metal, sweep })
                );
            }
        }
        for rarity in [Rarity::Common, Rarity::Special, Rarity::Bonus] {
            assert_eq!(RimColors::for_card(Some(rarity), "nonfoil"), None);
            assert_eq!(
                RimColors::for_card(Some(rarity), "foil"),
                Some(RimColors {
                    base: Tone::Iridescent,
                    sweep: Tone::Iridescent,
                })
            );
        }
    }

    #[test]
    fn details_keep_sweeping_without_hover_across_multiple_cycles() {
        let mut animation = Animation::default();
        let now = Instant::now();
        assert!(animation.advance(Motion::Continuous, now, false));
        assert!(animation.advance(Motion::Continuous, now + SWEEP_PERIOD * 2, false));
        let cycle_start = animation.accent(true).map(|sweep| sweep.angle);
        assert!(animation.advance(
            Motion::Continuous,
            now + SWEEP_PERIOD * 2 + SWEEP_PERIOD / 2,
            false
        ));
        assert_ne!(animation.accent(true).map(|sweep| sweep.angle), cycle_start);
        assert!(
            animation
                .accent(true)
                .is_some_and(|sweep| sweep.opacity == 1.0)
        );
    }

    #[test]
    fn gallery_sweep_runs_only_during_hover_and_can_restart() {
        let mut animation = Animation::default();
        let now = Instant::now();
        assert!(!animation.advance(Motion::Hover, now, false));
        assert!(animation.advance(Motion::Hover, now, true));
        let first = animation.accent(true).map(|sweep| sweep.angle);
        assert!(animation.advance(Motion::Hover, now + SWEEP_PERIOD / 2, true));
        assert_ne!(animation.accent(true).map(|sweep| sweep.angle), first);
        assert!(!animation.advance(Motion::Hover, now + SWEEP_PERIOD, false));
        assert!(animation.accent(true).is_none());
        assert!(animation.advance(Motion::Hover, now + SWEEP_PERIOD, true));
        assert_eq!(animation.accent(true).map(|sweep| sweep.angle), first);
    }

    #[test]
    fn light_accent_pulses_together_without_moving_around_the_outline() {
        let mut animation = Animation::default();
        let now = Instant::now();
        animation.advance(Motion::Hover, now, true);
        let start = animation.accent(false).expect("start of pulse");
        animation.advance(Motion::Hover, now + PULSE_PERIOD / 2, true);
        let peak = animation.accent(false).expect("peak of pulse");
        animation.advance(Motion::Hover, now + PULSE_PERIOD, true);
        let end = animation.accent(false).expect("end of pulse");

        assert!(start.opacity < peak.opacity && end.opacity < peak.opacity);
        assert_eq!(start.angle, peak.angle);
        assert_eq!(end.angle, peak.angle);
        assert!(
            peak.stops
                .iter()
                .all(|&stop| stop > 0.0 && stop == peak.stops[0])
        );
        assert_eq!(start.stops, peak.stops);
        assert_eq!(end.stops, peak.stops);

        animation.advance(Motion::Hover, now + PULSE_PERIOD, false);
        assert!(animation.accent(false).is_none());
    }

    #[test]
    fn rim_follows_the_contained_image_instead_of_the_art_viewport() {
        let wide = Size::new(240.0, 150.0);
        let tall = Size::new(50_u32, 100_u32);
        let outline = outline(wide, Some(tall)).expect("visible rim");
        assert_eq!(outline.center(), Rectangle::with_size(wide).center());
        assert!(outline.width > 69.0 && outline.width < 72.0);
        assert!(outline.height > 138.0 && outline.height < 141.0);
    }

    #[test]
    fn both_themes_render_a_visible_halo_that_fades_away_from_the_art() {
        for dark in [false, true] {
            let strokes = rim_strokes(dark);
            assert!(
                strokes
                    .iter()
                    .any(|&(width, gain)| width / 2.0 < ART_GAP && gain > 0.0)
            );
            let mut halo = strokes
                .iter()
                .copied()
                .filter(|&(width, gain)| width / 2.0 > ART_GAP && gain > 0.0);
            let (outer_width, outer_gain) = halo.next().expect("visible outer halo");
            let (inner_width, inner_gain) = halo.next().expect("stronger inner halo");
            assert!(outer_width > inner_width && outer_gain < inner_gain);
        }
    }
}
