use crate::{FILTER_PADDING, FILTER_SIZE, FontSize, Message};
use iced::{
    Element, Event, Length, Rectangle, Renderer, Size, Theme,
    advanced::{Clipboard, Layout, Shell, Widget, clipboard, layout, mouse, renderer, widget},
    widget::{TextInput, text_input},
};
use widget::Tree;

pub(super) fn view<'a>(placeholder: &str, phrase: &str, font: FontSize) -> Element<'a, Message> {
    Element::new(OracleInput(
        text_input(placeholder, phrase)
            .on_input(Message::OracleText)
            .size(font.scale(FILTER_SIZE))
            .padding(FILTER_PADDING)
            .width(font.scale(170.0)),
    ))
}

struct OracleInput<'a>(TextInput<'a, Message>);

impl Widget<Message, Theme, Renderer> for OracleInput<'_> {
    fn tag(&self) -> widget::tree::Tag {
        self.0.tag()
    }

    fn state(&self) -> widget::tree::State {
        self.0.state()
    }

    fn diff(&self, tree: &mut Tree) {
        self.0.diff(tree);
    }

    fn size(&self) -> Size<Length> {
        Widget::size(&self.0)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        Widget::layout(&mut self.0, tree, renderer, limits)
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
        Widget::draw(
            &self.0, tree, renderer, theme, style, layout, cursor, viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.0.operate(tree, layout, renderer, operation);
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
        // TextInput removes control characters before on_paste sees the text.
        self.0.update(
            tree,
            event,
            layout,
            cursor,
            renderer,
            &mut PhraseClipboard(clipboard),
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.0
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
}

struct PhraseClipboard<'a>(&'a mut dyn Clipboard);

impl Clipboard for PhraseClipboard<'_> {
    fn read(&self, kind: clipboard::Kind) -> Option<String> {
        self.0
            .read(kind)
            .map(|text| text.replace("\r\n", " ").replace(['\r', '\n', '\t'], " "))
    }

    fn write(&mut self, kind: clipboard::Kind, contents: String) {
        self.0.write(kind, contents);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use iced::{
        Pixels,
        advanced::renderer::Headless,
        keyboard::{self, Key, Location, Modifiers, key},
    };

    struct TestClipboard;

    impl Clipboard for TestClipboard {
        fn read(&self, _: clipboard::Kind) -> Option<String> {
            Some("draw a\ncard\tthen\r\nstop\rhere".into())
        }

        fn write(&mut self, _: clipboard::Kind, _: String) {}
    }

    #[test]
    fn pasting_oracle_text_preserves_word_boundaries() -> anyhow::Result<()> {
        let renderer = iced::futures::executor::block_on(Renderer::new(
            crate::brand::BODY_FONT,
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .context("headless renderer")?;
        let mut field = view("English rules text", "", FontSize::default());
        let mut tree = Tree::new(&field);
        let widget = field.as_widget_mut();
        let viewport = Rectangle::with_size(Size::new(400.0, 100.0));
        let node = widget.layout(
            &mut tree,
            &renderer,
            &layout::Limits::new(Size::ZERO, viewport.size()),
        );
        let layout = Layout::new(&node);
        let mut messages = Vec::new();
        for event in [
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::COMMAND)),
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Character("v".into()),
                modified_key: Key::Character("v".into()),
                physical_key: key::Physical::Code(key::Code::KeyV),
                location: Location::Standard,
                modifiers: Modifiers::COMMAND,
                text: None,
                repeat: false,
            }),
        ] {
            widget.update(
                &mut tree,
                &event,
                layout,
                mouse::Cursor::Available(layout.bounds().center()),
                &renderer,
                &mut TestClipboard,
                &mut Shell::new(&mut messages),
                &viewport,
            );
        }
        assert!(
            matches!(messages.as_slice(), [Message::OracleText(phrase)] if phrase == "draw a card then stop here")
        );
        Ok(())
    }
}
