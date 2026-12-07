use crate::Message;
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme,
    advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer, widget::Tree},
    keyboard::{self, Key, Modifiers},
    widget::stack,
};

pub fn wrap(content: Element<'_, Message>) -> Element<'_, Message> {
    // The top layer sees the shortcut before a focused input can insert its
    // punctuation. It passes through every other keyboard and pointer event.
    stack![content, Element::new(FontShortcuts)].into()
}

struct FontShortcuts;

impl Widget<Message, Theme, Renderer> for FontShortcuts {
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
        if let Some(increase) = size_step(event) {
            shell.publish(Message::StepFontSize(increase));
            shell.capture_event();
        }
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
    fn font_shortcuts_do_not_type_into_the_focused_input() -> anyhow::Result<()> {
        let renderer = iced::futures::executor::block_on(Renderer::new(
            crate::brand::BODY_FONT,
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .ok_or_else(|| anyhow::anyhow!("could not initialize the software UI renderer"))?;
        let mut view = wrap(text_input("Search", "").on_input(Message::Query).into());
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
