//! An icon-and-label picker for gallery filters with shared badges.
//! Iced's text-only PickList cannot display image badges.

use crate::{Badge, Choice, FILTER_PADDING, Icons, Message};
use iced::{
    Element, Event, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Overlay, Shell, Widget, layout, mouse, overlay, renderer,
        text::{self, Paragraph as _, Renderer as _},
        widget::{Tree, tree},
    },
    alignment, keyboard,
    widget::{
        button, column, container, image, overlay::menu, pick_list, row, scrollable, space,
        text as label_widget,
    },
};

const ICON: f32 = 15.0;
const GAP: f32 = 4.0;

pub fn picker<K: Copy + Eq>(
    keys: impl IntoIterator<Item = K>,
    selected: K,
    describe: impl Fn(K) -> (String, Badge),
    on_select: impl Fn(Choice<K>) -> Message,
    icons: &Icons,
    text_size: f32,
) -> Element<'static, Message> {
    let (selected_label, selected_badge) = describe(selected);
    let options: Vec<_> = keys.into_iter().map(|key| (key, describe(key))).collect();
    let message = |(key, (label, _)): &(K, (String, Badge))| {
        on_select(Choice {
            key: *key,
            label: label.clone(),
        })
    };
    let selected_index = options.iter().position(|(key, _)| *key == selected);
    let previous = selected_index
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| options.get(index))
        .map(message);
    let next = selected_index
        .and_then(|index| options.get(index + 1))
        .map(message);
    let anchor = button(
        row_content(selected_label.clone(), selected_badge, icons, text_size).push(
            row![
                space::horizontal(),
                label_widget(Renderer::ARROW_DOWN_ICON)
                    .font(Renderer::ICON_FONT)
                    .size(text_size),
            ]
            .align_y(alignment::Vertical::Center),
        ),
    )
    .width(Length::Fill)
    .padding(FILTER_PADDING)
    .style(|theme, status| {
        let style = pick_list::default(
            theme,
            if status == button::Status::Active {
                pick_list::Status::Active
            } else {
                pick_list::Status::Hovered
            },
        );
        button::Style {
            background: Some(style.background),
            text_color: style.text_color,
            border: style.border,
            ..Default::default()
        }
    })
    .on_press(());

    let list = column(options.iter().map(|option @ (key, (label, badge))| {
        let active = *key == selected;
        button(row_content(label.clone(), *badge, icons, text_size))
            .width(Length::Fill)
            .padding(FILTER_PADDING)
            .style(move |theme, status| {
                let colors = menu::default(theme);
                let highlight =
                    active || matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: highlight.then_some(colors.selected_background),
                    text_color: if highlight {
                        colors.selected_text_color
                    } else {
                        colors.text_color
                    },
                    ..button::Style::default()
                }
            })
            .on_press(message(option))
            .into()
    }));
    let menu = container(scrollable(list)).style(|theme| {
        let style = menu::default(theme);
        container::Style {
            background: Some(style.background),
            border: style.border,
            ..Default::default()
        }
    });
    Element::new(Picker {
        anchor: anchor.into(),
        labels: std::iter::once(selected_label)
            .chain(options.into_iter().map(|(_, (label, _))| label))
            .collect(),
        menu: menu.into(),
        previous,
        next,
        text_size,
    })
}

fn row_content<T: 'static>(
    label: String,
    badge: Badge,
    icons: &Icons,
    text_size: f32,
) -> iced::widget::Row<'static, T> {
    row![
        image(icons.get(badge)).width(ICON).height(ICON),
        label_widget(label)
            .size(text_size)
            .shaping(text::Shaping::Advanced),
    ]
    .spacing(GAP)
    .align_y(alignment::Vertical::Center)
}

struct Picker {
    anchor: Element<'static, ()>,
    labels: Vec<String>,
    menu: Element<'static, Message>,
    previous: Option<Message>,
    next: Option<Message>,
    text_size: f32,
}

#[derive(Default)]
struct State {
    open: bool,
    menu: Option<Tree>,
    modifiers: keyboard::Modifiers,
}
fn label(content: &str, font: iced::Font, bounds: Size, size: f32) -> text::Text<&str> {
    text::Text {
        content,
        bounds,
        font,
        size: Pixels(size),
        line_height: text::LineHeight::default(),
        align_x: text::Alignment::Left,
        align_y: alignment::Vertical::Center,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    }
}

fn press(event: &Event, cursor: mouse::Cursor) -> Option<Point> {
    match event {
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => cursor.position(),
        Event::Touch(iced::touch::Event::FingerPressed { position, .. }) => Some(*position),
        _ => None,
    }
}

impl Widget<Message, Theme, Renderer> for Picker {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.anchor)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.anchor));
        if let Some(menu) = &mut tree.state.downcast_mut::<State>().menu {
            menu.diff(&self.menu);
        }
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let measure = |value, font| {
            <Renderer as text::Renderer>::Paragraph::with_text(label(
                value,
                font,
                Size::INFINITE,
                self.text_size,
            ))
            .min_width()
        };
        let width = self.labels.iter().fold(0.0_f32, |width, name| {
            width.max(measure(name, renderer.default_font()))
        });
        let arrow = measure(&Renderer::ARROW_DOWN_ICON.to_string(), Renderer::ICON_FONT);
        let width = width + 2. * (f32::from(FILTER_PADDING[1]) + GAP) + ICON + arrow;
        tree.children.first_mut().map_or_else(
            || layout::Node::new(Size::ZERO),
            |tree| {
                self.anchor
                    .as_widget_mut()
                    .layout(tree, renderer, &limits.width(width))
            },
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(tree) = tree.children.first() {
            self.anchor
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => {
                state.modifiers = *modifiers;
            }
            // Preserve Iced PickList's shortcut for stepping through closed choices.
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { y, .. },
            }) if state.modifiers.command() && !state.open && cursor.is_over(layout.bounds()) => {
                let choice = if *y < 0. {
                    &self.next
                } else if *y > 0. {
                    &self.previous
                } else {
                    &None
                };
                if let Some(message) = choice {
                    shell.publish(message.clone());
                }
                shell.capture_event();
                return;
            }
            _ => {}
        }
        let Some(anchor) = tree.children.first_mut() else {
            return;
        };
        let mut clicks = Vec::new();
        let mut trigger = Shell::new(&mut clicks);
        self.anchor.as_widget_mut().update(
            anchor,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            &mut trigger,
            viewport,
        );
        if trigger.is_event_captured() {
            shell.capture_event();
        }
        shell.request_redraw_at(trigger.redraw_request());
        if !trigger.is_empty() {
            state.open = true;
            state.menu = Some(Tree::new(&self.menu));
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        _renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        if !state.open || !viewport.intersects(&bounds) {
            return None;
        }
        Some(overlay::Element::new(Box::new(Popup {
            anchor: bounds + translation,
            open: &mut state.open,
            menu: &mut self.menu,
            tree: state.menu.as_mut()?,
        })))
    }
}

struct Popup<'a> {
    anchor: Rectangle,
    open: &'a mut bool,
    menu: &'a mut Element<'static, Message>,
    tree: &'a mut Tree,
}

impl Overlay<Message, Theme, Renderer> for Popup<'_> {
    fn layout(&mut self, renderer: &Renderer, window: Size) -> layout::Node {
        let below = (window.height - (self.anchor.y + self.anchor.height)).max(0.);
        let above = self.anchor.y.max(0.);
        let width = self.anchor.width.min(window.width);
        let node = self.menu.as_widget_mut().layout(
            self.tree,
            renderer,
            &layout::Limits::new(Size::new(width, 0.), Size::new(width, above.max(below))),
        );
        let y = if below >= above {
            self.anchor.y + self.anchor.height
        } else {
            self.anchor.y - node.size().height
        };
        node.move_to(Point::new(self.anchor.x.clamp(0., window.width - width), y))
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        self.menu.as_widget().draw(
            self.tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &layout.bounds(),
        );
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let escape = matches!(
            event,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            })
        );
        let outside = press(event, cursor).filter(|p| !layout.bounds().contains(*p));
        if escape || outside.is_some() {
            *self.open = false;
            shell.request_redraw();
            if escape || outside.is_some_and(|p| self.anchor.contains(p)) {
                shell.capture_event();
            }
            return;
        }

        let mut messages = Vec::new();
        let mut menu_shell = Shell::new(&mut messages);
        self.menu.as_widget_mut().update(
            self.tree,
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            &mut menu_shell,
            &layout.bounds(),
        );
        if !menu_shell.is_empty() {
            *self.open = false;
        }
        shell.merge(menu_shell, |message| message);
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.menu.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &layout.bounds(),
            renderer,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::{clipboard, renderer::Headless};

    use crate::{
        App, ColorFilter, TypeFilter, color_filter_badge, rarity_filter_badge, type_filter_badge,
    };
    use sleeveleaf::catalog::{CardColor, CardType, Rarity};

    #[test]
    fn choosing_the_red_icon_selects_red_and_dismisses_the_menu() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let (app, _) = App::open_at(tmp.path().join("db"), tmp.path().join("art"), true);
        let red = ColorFilter::Includes(CardColor::Red);
        let picker = app.badge_filter(
            [ColorFilter::Any, red],
            ColorFilter::Any,
            color_filter_badge,
            Message::CardColor,
        );
        assert!(
            matches!(select_second(picker)?, Message::CardColor(Choice { key, .. }) if key == red)
        );
        Ok(())
    }

    #[test]
    fn choosing_icon_options_selects_the_matching_type_and_rarity() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let (app, _) = App::open_at(tmp.path().join("db"), tmp.path().join("art"), true);
        let artifact = TypeFilter::Exact(CardType::Artifact);
        let types = app.badge_filter(
            [TypeFilter::Any, artifact],
            TypeFilter::Any,
            type_filter_badge,
            Message::CardType,
        );
        assert!(
            matches!(select_second(types)?, Message::CardType(Choice { key, .. }) if key == artifact)
        );
        let rarities = app.badge_filter(
            [None, Some(Rarity::Rare)],
            None,
            rarity_filter_badge,
            Message::Rarity,
        );
        assert!(matches!(
            select_second(rarities)?,
            Message::Rarity(Choice {
                key: Some(Rarity::Rare),
                ..
            })
        ));
        Ok(())
    }

    fn select_second(mut picker: Element<'static, Message>) -> anyhow::Result<Message> {
        let renderer = iced::futures::executor::block_on(Renderer::new(
            crate::brand::BODY_FONT,
            Pixels(16.),
            Some("tiny-skia"),
        ))
        .ok_or_else(|| anyhow::anyhow!("could not initialize the software UI renderer"))?;
        let mut tree = Tree::new(&picker);
        let viewport = Rectangle::with_size(Size::new(700., 500.));
        let layout = picker.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        let layout = Layout::new(&layout);
        let click = |pressed| {
            Event::Mouse(if pressed {
                mouse::Event::ButtonPressed(mouse::Button::Left)
            } else {
                mouse::Event::ButtonReleased(mouse::Button::Left)
            })
        };
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        assert!(
            picker
                .as_widget_mut()
                .overlay(&mut tree, layout, &renderer, &viewport, Vector::ZERO)
                .is_none()
        );

        for pressed in [true, false] {
            picker.as_widget_mut().update(
                &mut tree,
                &click(pressed),
                layout,
                mouse::Cursor::Available(layout.bounds().center()),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
                &viewport,
            );
        }
        let mut popup = picker
            .as_widget_mut()
            .overlay(&mut tree, layout, &renderer, &viewport, Vector::ZERO)
            .ok_or_else(|| anyhow::anyhow!("click did not open the badge menu"))?;
        let popup_layout = popup.as_overlay_mut().layout(&renderer, viewport.size());
        let popup_layout = Layout::new(&popup_layout);
        let bounds = popup_layout.bounds();
        let second_row = Point::new(bounds.center_x(), bounds.y + bounds.height * 0.75);
        for pressed in [true, false] {
            popup.as_overlay_mut().update(
                &click(pressed),
                popup_layout,
                mouse::Cursor::Available(second_row),
                &renderer,
                &mut clipboard::Null,
                &mut shell,
            );
        }
        drop(popup);

        assert!(
            picker
                .as_widget_mut()
                .overlay(&mut tree, layout, &renderer, &viewport, Vector::ZERO)
                .is_none()
        );
        anyhow::ensure!(messages.len() == 1, "expected exactly one selection");
        messages
            .pop()
            .ok_or_else(|| anyhow::anyhow!("no selection"))
    }
}
