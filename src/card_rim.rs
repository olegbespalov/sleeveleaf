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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Still,
    Hover,
    Continuous,
}

impl Motion {
    pub fn in_theme(self, dark: bool) -> Self {
        if dark { self } else { Self::Still }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Iridescent,
    Gold,
    Silver,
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
        // On light backgrounds, tint the fixed metallic edge instead of
        // animating a darker layer over it.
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
    sweep: Option<Sweep>,
}

#[derive(Clone, Copy)]
struct Sweep {
    angle: f32,
    opacity: f32,
}

impl Animation {
    /// Returns true only while a new frame is needed.
    fn advance(&mut self, motion: Motion, now: Instant, hovered: bool) -> bool {
        if motion == Motion::Still || (motion == Motion::Hover && !hovered) {
            *self = Self::default();
            return false;
        }
        let started = *self.started.get_or_insert(now);
        let elapsed = now.saturating_duration_since(started);
        self.sweep = Some(Sweep {
            angle: 0.65 + TAU * (elapsed.as_secs_f32() / SWEEP_PERIOD.as_secs_f32()).fract(),
            opacity: (elapsed.as_secs_f32() / 0.22).min(1.0),
        });
        true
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
            // Mouse movement can begin a sweep even if the app is otherwise idle.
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
                self.colors.base_palette(dark),
                dark,
                0.92,
                0.64,
                false,
            );
        });
        if self.motion != Motion::Still
            && let Some(sweep) = state.animation.sweep
        {
            let mut frame = canvas::Frame::new(renderer, bounds.size());
            draw_rim(
                &mut frame,
                outline,
                palette(self.colors.sweep, dark),
                dark,
                sweep.angle,
                sweep.opacity,
                true,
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
    }
}

fn rim_strokes(dark: bool) -> &'static [(f32, f32)] {
    if dark {
        // The translucent outer strokes read as a glow against a dark surface.
        &[(9.0, 0.09), (5.0, 0.20), (2.8, 0.30), (1.3, 0.78)]
    } else {
        // On a pale surface they read as nested tinted borders. Keep only
        // the narrow color edge.
        &[(1.6, 0.92)]
    }
}

fn draw_rim(
    frame: &mut canvas::Frame,
    outline: Rectangle,
    colors: Palette,
    dark: bool,
    angle: f32,
    opacity: f32,
    sweeping: bool,
) {
    let path = canvas::Path::rounded_rectangle(outline.position(), outline.size(), 4.0.into());
    let (sin, cos) = angle.sin_cos();
    let extent = (cos.abs() * outline.width + sin.abs() * outline.height) / 2.0;
    let center = outline.center();
    let start = Point::new(center.x - extent * cos, center.y - extent * sin);
    let end = Point::new(center.x + extent * cos, center.y + extent * sin);
    let stops = if sweeping {
        [0.0, 0.12, 1.0, 0.75, 0.0]
    } else {
        [0.48, 0.53, 0.62, 0.40, 0.58]
    };
    for &(width, gain) in rim_strokes(dark) {
        let gradient = [0.0, 0.25, 0.52, 0.75, 1.0]
            .into_iter()
            .zip(colors)
            .zip(stops)
            .fold(
                canvas::gradient::Linear::new(start, end),
                |gradient, ((at, (r, g, b)), stop)| {
                    gradient.add_stop(at, Color::from_rgba8(r, g, b, opacity * gain * stop))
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
    fn rare_and_uncommon_get_metallic_rims_and_keep_the_foil_sweep() {
        for (rarity, metal) in [(Rarity::Rare, Tone::Gold), (Rarity::Uncommon, Tone::Silver)] {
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
        for rarity in [
            Rarity::Common,
            Rarity::Mythic,
            Rarity::Special,
            Rarity::Bonus,
        ] {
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
        let cycle_start = animation.sweep.map(|sweep| sweep.angle);
        assert!(animation.advance(
            Motion::Continuous,
            now + SWEEP_PERIOD * 2 + SWEEP_PERIOD / 2,
            false
        ));
        assert_ne!(animation.sweep.map(|sweep| sweep.angle), cycle_start);
        assert!(animation.sweep.is_some_and(|sweep| sweep.opacity == 1.0));
    }

    #[test]
    fn gallery_sweep_runs_only_during_hover_and_can_restart() {
        let mut animation = Animation::default();
        let now = Instant::now();
        assert!(!animation.advance(Motion::Hover, now, false));
        assert!(animation.advance(Motion::Hover, now, true));
        let first = animation.sweep.map(|sweep| sweep.angle);
        assert!(animation.advance(Motion::Hover, now + SWEEP_PERIOD / 2, true));
        assert_ne!(animation.sweep.map(|sweep| sweep.angle), first);
        assert!(!animation.advance(Motion::Hover, now + SWEEP_PERIOD, false));
        assert!(animation.sweep.is_none());
        assert!(animation.advance(Motion::Hover, now + SWEEP_PERIOD, true));
        assert_eq!(animation.sweep.map(|sweep| sweep.angle), first);
    }

    #[test]
    fn light_theme_stops_a_dark_theme_sweep_even_during_hover_or_details() {
        let now = Instant::now();
        for motion in [Motion::Hover, Motion::Continuous] {
            let mut animation = Animation::default();
            assert!(animation.advance(motion.in_theme(true), now, true));
            assert!(animation.sweep.is_some());

            for time in [now + FRAME_TIME, now + SWEEP_PERIOD] {
                assert!(!animation.advance(motion.in_theme(false), time, true));
                assert!(animation.sweep.is_none());
            }

            assert!(animation.advance(motion.in_theme(true), now + SWEEP_PERIOD, true));
            assert!(animation.sweep.is_some_and(|sweep| sweep.opacity == 0.0));
        }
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
    fn light_rim_has_no_outer_halo_but_dark_rim_still_does() -> anyhow::Result<()> {
        let [(width, gain)] = rim_strokes(false) else {
            anyhow::bail!("the light rim should render a single visible contour");
        };
        assert!(width / 2.0 < ART_GAP && *gain > 0.0);
        assert!(
            rim_strokes(true)
                .iter()
                .any(|&(width, gain)| width / 2.0 > ART_GAP && gain > 0.0)
        );
        Ok(())
    }
}
