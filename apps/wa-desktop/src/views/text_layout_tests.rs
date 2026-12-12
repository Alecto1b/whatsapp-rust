use super::test_support::{demo_state, send_text};
use crate::state::Message;
use crate::theme::UI_FONT_FILES;
use iced::advanced::graphics::text::Editor;
use iced::advanced::graphics::text::cosmic_text::{
    Attrs, AttrsList, Buffer, FontSystem, Metrics, ShapeLine, Shaping, Wrap, fontdb,
};
use iced::advanced::text::editor::{Action, Edit, Editor as _, Motion, Selection};
use iced::advanced::text::highlighter::PlainText;
use iced::advanced::text::{LineHeight, Wrapping};
use iced::widget::{column, rich_text, span, text, text_editor, text_input};
use iced::{Element, Font, Never, Pixels, Point, Size};
use iced_test::Simulator;
use std::time::Duration;
use wacore::time::Instant;

const SEPARATORS: [char; 5] = ['\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2029}'];

fn mixed_direction_texts() -> Vec<String> {
    SEPARATORS
        .into_iter()
        .flat_map(|separator| {
            [
                format!("\u{200f}{separator}a"),
                format!("שלום{separator}hello"),
                format!("hello{separator}مرحبا"),
                format!("مرحبا 12{separator}\n{separator}hello 👍{separator}"),
            ]
        })
        .collect()
}

fn deeply_nested_texts() -> Vec<String> {
    ['\u{202a}', '\u{202b}', '\u{2066}', '\u{2067}', '\u{2068}']
        .into_iter()
        .flat_map(|opener| {
            let nested = opener.to_string().repeat(130);
            [
                format!("{nested}{}", "word 12 ".repeat(30)),
                format!("{nested}{}", "שלום 12 ".repeat(30)),
            ]
        })
        .collect()
}

fn lay_out_widgets(content: &str) {
    let editor = text_editor::Content::with_text(content);
    assert_eq!(
        editor.text().trim_end_matches('\n'),
        content.trim_end_matches('\n')
    );

    let view: Element<'_, Message> = column![
        text(content),
        rich_text![span::<Never, _>(content)],
        text_input("", content),
        text_editor(&editor),
    ]
    .width(120)
    .into();
    Simulator::new(view).into_messages().for_each(drop);
}

fn assert_offsets_address_the_text(font_system: &mut FontSystem, content: &str) {
    let mut buffer = Buffer::new(font_system, Metrics::new(14.0, 20.0));
    buffer.set_size(font_system, Some(120.0), None);
    buffer.set_wrap(font_system, Wrap::WordOrGlyph);
    buffer.set_text(font_system, content, &Attrs::new(), Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    assert!(buffer.layout_runs().next().is_some());
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            assert!(
                run.text.get(glyph.start..glyph.end).is_some(),
                "{}..{} in {:?}",
                glyph.start,
                glyph.end,
                run.text
            );
        }
    }
}

fn assert_lays_out(contents: &[String]) {
    let mut font_system = FontSystem::new();
    for content in contents {
        assert_offsets_address_the_text(&mut font_system, content);
        lay_out_widgets(content);
    }
}

/// Installed fonts would dominate the timing: a glyph none of them has is
/// searched for in every one, for every word.
fn bundled_fonts_only() -> FontSystem {
    let mut db = fontdb::Database::new();
    for file in UI_FONT_FILES {
        db.load_font_data(file.to_vec());
    }
    FontSystem::new_with_locale_and_db("en-US".to_owned(), db)
}

#[test]
fn shaping_time_does_not_square_with_the_number_of_paragraphs() {
    let mut font_system = bundled_fonts_only();
    let attrs = AttrsList::new(&Attrs::new());
    let mut time = |unit: &str| {
        let content = unit.repeat(12_000);
        let started = Instant::now();
        ShapeLine::new(&mut font_system, &content, &attrs, Shaping::Advanced, 8);
        started.elapsed()
    };
    time("a \u{1f}");
    let one_paragraph = time("a \u{1f}");
    let many_paragraphs = time("a \u{1c}");

    assert!(
        many_paragraphs < one_paragraph * 4 + Duration::from_secs(1),
        "{many_paragraphs:?} for many paragraphs, {one_paragraph:?} for one"
    );
}

#[test]
fn bidirectional_text_lays_out_in_every_widget() {
    assert_lays_out(&mixed_direction_texts());
}

#[test]
fn text_carrying_many_direction_marks_lays_out_in_every_widget() {
    assert_lays_out(&deeply_nested_texts());
}

fn lay_out_editor(editor: &mut Editor, height: f32) {
    editor.update(
        Size::new(200.0, height),
        Font::DEFAULT,
        Pixels(14.0),
        LineHeight::default(),
        Wrapping::Word,
        &mut PlainText,
    );
}

fn caret(editor: &Editor) -> Point {
    match editor.selection() {
        Selection::Caret(point) => point,
        Selection::Range(_) => panic!("expected a caret"),
    }
}

#[test]
fn the_editor_places_a_caret_in_bidirectional_text() {
    for content in ["123 שלום", "12 مرحبا", "שלום\u{2029}abc"] {
        let mut editor = Editor::with_text(content);
        lay_out_editor(&mut editor, 100.0);
        for _ in 0..=content.chars().count() {
            caret(&editor);
            editor.perform(Action::Move(Motion::Right));
        }
    }
}

#[test]
fn deleting_with_the_caret_scrolled_out_of_view_leaves_it_in_place() {
    let draft = "line\n".repeat(20);
    for (lines_down, scroll) in [(0, 3), (10, -20)] {
        let mut editor = Editor::with_text(&draft);
        lay_out_editor(&mut editor, 60.0);
        for _ in 0..lines_down {
            editor.perform(Action::Move(Motion::Down));
            lay_out_editor(&mut editor, 60.0);
        }
        editor.perform(Action::Scroll { lines: scroll });
        lay_out_editor(&mut editor, 60.0);
        let before = caret(&editor);

        editor.perform(Action::Edit(Edit::Delete));
        lay_out_editor(&mut editor, 60.0);

        assert_eq!(caret(&editor), before);
        assert!(before.y < 0.0 || before.y >= 60.0, "{before:?} is in view");
    }
}

#[test]
fn the_app_draws_chats_holding_bidirectional_text() {
    let mut state = demo_state("text-layout");
    let content = "\u{200f}שלום\u{2029}hello";
    send_text(&mut state, content);
    for chat in &mut state.chats {
        chat.title = content.into();
        chat.last_message_preview = content.to_owned();
    }

    Simulator::with_size(
        iced::Settings::default(),
        (1200.0, 800.0),
        super::root(&state),
    )
    .into_messages()
    .for_each(drop);
}
