use crate::{CardStep, Message, quick_search_view::Action};
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme,
    advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer, widget::Tree},
    keyboard::{self, Key, Modifiers, key},
    widget::stack,
};

pub fn wrap<'a>(
    content: Element<'a, Message>,
    overlay: Option<(Modal, Element<'a, Message>)>,
    detail_navigation: bool,
) -> Element<'a, Message> {
    // The top layer sees the shortcut before a focused input can insert its
    // punctuation or handle it as an editing command.
    let modal = overlay.as_ref().map(|(modal, _)| *modal);
    let mut layers = stack![Element::new(Background {
        content,
        frozen: modal.is_some()
    })];
    if let Some((_, overlay)) = overlay {
        layers = layers.push(overlay);
    }
    layers
        .push(Element::new(Shortcuts {
            modal,
            detail_navigation,
        }))
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Modal {
    QuickSearch,
    CardZoom,
    CardProperties,
}

struct Shortcuts {
    modal: Option<Modal>,
    detail_navigation: bool,
}

impl Widget<Message, Theme, Renderer> for Shortcuts {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, _: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::ZERO)
    }

    fn draw(
        &self,
        _: &Tree,
        _: &mut Renderer,
        _: &Theme,
        _: &renderer::Style,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
    }

    fn update(
        &mut self,
        _: &mut Tree,
        event: &Event,
        _: Layout<'_>,
        _: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        if matches!(self.modal, Some(Modal::CardZoom | Modal::CardProperties))
            && let Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat,
                ..
            }) = event
            && modifiers.is_empty()
            && matches!(key.as_ref(), Key::Named(key::Named::Escape))
        {
            if !repeat {
                shell.publish(if self.modal == Some(Modal::CardProperties) {
                    Message::CardProperties(crate::card_properties_view::Action::Close)
                } else {
                    Message::CloseCardZoom
                });
            }
            shell.capture_event();
        } else if let Some(action) =
            quick_search_action(event, self.modal == Some(Modal::QuickSearch))
        {
            if let Some(action) = action {
                shell.publish(Message::QuickSearch(action));
            }
            shell.capture_event();
        } else if let Some(increase) = size_step(event) {
            shell.publish(Message::StepFontSize(increase));
            shell.capture_event();
        } else if self.modal.is_none()
            && self.detail_navigation
            && let Some(step) = card_step(event)
        {
            shell.publish(Message::StepCard(step));
            shell.capture_event();
        }
    }
}

// Keep the background's widget state (including an in-progress edit and
// focus), but do not route input or its own popups through the modal.
struct Background<'a> {
    content: Element<'a, Message>,
    frozen: bool,
}

impl Widget<Message, Theme, Renderer> for Background<'_> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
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
        let cursor = if self.frozen {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        if !self.frozen {
            self.content
                .as_widget_mut()
                .operate(tree, layout, renderer, operation);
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
        if !self.frozen {
            self.content.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.frozen {
            mouse::Interaction::None
        } else {
            self.content
                .as_widget()
                .mouse_interaction(tree, layout, cursor, viewport, renderer)
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: iced::Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, Message, Theme, Renderer>> {
        if self.frozen {
            None
        } else {
            self.content
                .as_widget_mut()
                .overlay(tree, layout, renderer, viewport, translation)
        }
    }
}

// Some keyboard layouts do not produce a Latin K. Keep the physical shortcut
// usable on those layouts as well, without stealing another Latin key.
fn quick_search_action(event: &Event, open: bool) -> Option<Option<Action>> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        repeat,
        ..
    }) = event
    else {
        return None;
    };
    if *modifiers == Modifiers::COMMAND
        && (matches!(key.as_ref(), Key::Character("k" | "K"))
            || (matches!(key.as_ref(), Key::Character(value) if !value.is_ascii())
                && *physical_key == key::Physical::Code(key::Code::KeyK)))
    {
        return Some((!*repeat).then_some(Action::Toggle));
    }
    if !open || !modifiers.is_empty() {
        return None;
    }
    match key.as_ref() {
        Key::Named(key::Named::Escape) => Some((!*repeat).then_some(Action::Close)),
        Key::Named(key::Named::ArrowUp) => Some(Some(Action::Move(false))),
        Key::Named(key::Named::ArrowDown) => Some(Some(Action::Move(true))),
        Key::Named(key::Named::Enter) => Some((!*repeat).then_some(Action::OpenSelected)),
        _ => None,
    }
}

fn size_step(event: &Event) -> Option<bool> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key,
        modifiers,
        ..
    }) = event
    else {
        return None;
    };
    if !modifiers.control() || modifiers.intersects(Modifiers::ALT | Modifiers::LOGO) {
        return None;
    }
    match modified_key.as_ref() {
        Key::Character("+") => Some(true),
        // On layouts where + is Shift+=, Ctrl+= works without the extra Shift.
        Key::Character("=") if !modifiers.shift() => Some(true),
        Key::Character("-" | "−") => Some(false),
        _ => None,
    }
}

fn card_step(event: &Event) -> Option<CardStep> {
    let Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) = event else {
        return None;
    };
    if !modifiers.is_empty() {
        return None;
    }
    match key.as_ref() {
        Key::Named(key::Named::ArrowLeft) => Some(CardStep::Previous),
        Key::Named(key::Named::ArrowRight) => Some(CardStep::Next),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::{
        Pixels,
        advanced::{clipboard, renderer::Headless},
        keyboard::{Location, key},
        widget::text_input,
    };

    #[test]
    fn quick_search_shortcut_works_in_russian_layout_and_modal_keys_do_not_leak()
    -> anyhow::Result<()> {
        let renderer = iced::futures::executor::block_on(Renderer::new(
            crate::brand::BODY_FONT,
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .ok_or_else(|| anyhow::anyhow!("could not initialize the software UI renderer"))?;
        let focus_and_send = |modal: Option<Modal>, event| {
            let body = text_input("Underlying edit", "")
                .id("background-test-edit")
                .on_input(Message::Query)
                .on_submit(Message::SubmitQuery);
            let bounds = Rectangle::with_size(Size::new(700.0, 500.0));
            let mut view = wrap(
                body.into(),
                modal.map(|mode| (mode, iced::widget::space().width(Length::Fill).into())),
                false,
            );
            let mut tree = Tree::new(&view);
            let widget = view.as_widget_mut();
            let node = widget.layout(
                &mut tree,
                &renderer,
                &layout::Limits::new(Size::ZERO, bounds.size()),
            );
            let layout = Layout::new(&node);
            let mut focus =
                iced::advanced::widget::operation::focusable::focus("background-test-edit".into());
            widget.operate(&mut tree, layout, &renderer, &mut focus);
            let mut messages = Vec::new();
            widget.update(
                &mut tree,
                &event,
                layout,
                mouse::Cursor::Unavailable,
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
                &bounds,
            );
            messages
        };
        let key = |value: Key, physical, modifiers| {
            Event::Keyboard(keyboard::Event::KeyPressed {
                modified_key: value.clone(),
                key: value,
                physical_key: key::Physical::Code(physical),
                modifiers,
                location: Location::Standard,
                text: None,
                repeat: false,
            })
        };
        for value in ["k", "л"] {
            let messages = focus_and_send(
                None,
                key(
                    Key::Character(value.into()),
                    key::Code::KeyK,
                    Modifiers::COMMAND,
                ),
            );
            assert!(matches!(
                messages.as_slice(),
                [Message::QuickSearch(Action::Toggle)]
            ));
        }
        let other_modifier = if cfg!(target_os = "macos") {
            Modifiers::CTRL
        } else {
            Modifiers::LOGO
        };
        for modifiers in [other_modifier, Modifiers::COMMAND | Modifiers::SHIFT] {
            assert!(
                !focus_and_send(
                    None,
                    key(Key::Character("k".into()), key::Code::KeyK, modifiers),
                )
                .iter()
                .any(|message| matches!(message, Message::QuickSearch(_)))
            );
        }
        let enter = || {
            key(
                Key::Named(key::Named::Enter),
                key::Code::Enter,
                Modifiers::NONE,
            )
        };
        assert!(matches!(
            focus_and_send(None, enter()).as_slice(),
            [Message::SubmitQuery]
        ));
        assert!(matches!(
            focus_and_send(Some(Modal::QuickSearch), enter()).as_slice(),
            [Message::QuickSearch(Action::OpenSelected)]
        ));
        let escape = key(
            Key::Named(key::Named::Escape),
            key::Code::Escape,
            Modifiers::NONE,
        );
        assert!(matches!(
            focus_and_send(Some(Modal::QuickSearch), escape.clone()).as_slice(),
            [Message::QuickSearch(Action::Close)]
        ));
        assert!(focus_and_send(Some(Modal::CardZoom), enter()).is_empty());
        assert!(matches!(
            focus_and_send(Some(Modal::CardZoom), escape).as_slice(),
            [Message::CloseCardZoom]
        ));
        Ok(())
    }

    #[test]
    fn font_shortcuts_do_not_type_into_the_focused_input() -> anyhow::Result<()> {
        let renderer = iced::futures::executor::block_on(Renderer::new(
            crate::brand::BODY_FONT,
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .ok_or_else(|| anyhow::anyhow!("could not initialize the software UI renderer"))?;
        let mut view = wrap(
            text_input("Search", "").on_input(Message::Query).into(),
            None,
            false,
        );
        let mut tree = Tree::new(&view);
        let viewport = Rectangle::with_size(Size::new(700.0, 500.0));
        let node = view.as_widget_mut().layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        let layout = Layout::new(&node);
        let mut send = |event| {
            let mut messages = Vec::new();
            view.as_widget_mut().update(
                &mut tree,
                &event,
                layout,
                mouse::Cursor::Available(layout.bounds().center()),
                &renderer,
                &mut clipboard::Null,
                &mut Shell::new(&mut messages),
                &viewport,
            );
            messages
        };
        let key = |base: &str, modified: &str, modifiers, code, location| {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Character(base.into()),
                modified_key: Key::Character(modified.into()),
                physical_key: key::Physical::Code(code),
                location,
                modifiers,
                text: Some(modified.into()),
                repeat: false,
            })
        };

        assert!(
            send(Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left
            )))
            .is_empty()
        );
        for (base, modified, modifiers, code, location, increase) in [
            (
                "=",
                "+",
                Modifiers::CTRL | Modifiers::SHIFT,
                key::Code::Equal,
                Location::Standard,
                true,
            ),
            (
                "=",
                "=",
                Modifiers::CTRL,
                key::Code::Equal,
                Location::Standard,
                true,
            ),
            (
                "+",
                "+",
                Modifiers::CTRL,
                key::Code::NumpadAdd,
                Location::Numpad,
                true,
            ),
            (
                "-",
                "-",
                Modifiers::CTRL,
                key::Code::Minus,
                Location::Standard,
                false,
            ),
            (
                "-",
                "-",
                Modifiers::CTRL,
                key::Code::NumpadSubtract,
                Location::Numpad,
                false,
            ),
        ] {
            assert!(matches!(
                send(key(base, modified, modifiers, code, location)).as_slice(),
                [Message::StepFontSize(step)] if *step == increase
            ));
        }
        assert!(matches!(
            send(key("-", "-", Modifiers::NONE, key::Code::Minus, Location::Standard)).as_slice(),
            [Message::Query(value)] if value == "-"
        ));
        Ok(())
    }
}
