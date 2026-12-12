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
use iced::{Element, Font, Never, Pixels, Point, Size, Theme};
use iced_test::Simulator;
use std::collections::BTreeSet;
use std::sync::Arc;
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

fn draw_widgets(content: &str) {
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
    Simulator::new(view)
        .snapshot(&Theme::Dark)
        .expect("paint the widgets");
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

fn assert_draws(contents: &[String]) {
    let mut font_system = FontSystem::new();
    for content in contents {
        assert_offsets_address_the_text(&mut font_system, content);
        draw_widgets(content);
    }
}

/// Copies of the bundled faces stand in for installed fonts, so a timing does
/// not depend on which fonts the machine has.
fn bundled_fonts(copies: usize) -> FontSystem {
    let files: Vec<Arc<Vec<u8>>> = UI_FONT_FILES
        .iter()
        .map(|file| Arc::new(file.to_vec()))
        .collect();
    let mut db = fontdb::Database::new();
    for file in files.iter().cycle().take(files.len() * copies) {
        db.load_font_source(fontdb::Source::Binary(file.clone()));
    }
    FontSystem::new_with_locale_and_db("en-US".to_owned(), db)
}

fn scalar(code: u32) -> char {
    char::from_u32(code).expect("a scalar value")
}

#[test]
fn shaping_characters_no_font_has_takes_about_as_long_as_covered_ones() {
    let mut font_system = bundled_fonts(30);
    let attrs = AttrsList::new(&Attrs::new());
    let mut time = |content: &str| {
        let started = Instant::now();
        ShapeLine::new(&mut font_system, content, &attrs, Shaping::Advanced, 8);
        started.elapsed()
    };
    time("a \u{10fffd}");
    let words = |word: &dyn Fn(u32) -> String| (0..300).map(word).collect::<String>();
    let covered = time(&words(&|_| "ab cd ".to_owned()));
    let uncovered = time(&words(&|i| {
        let private_use = scalar(0xF_0000 + i % 30);
        let ideograph = scalar(0x4E00 + i % 30);
        let control = scalar(1 + i % 8);
        format!("a{private_use} {ideograph}{control} ")
    }));

    assert!(
        uncovered < covered * 10 + Duration::from_millis(20),
        "{uncovered:?} for characters no font has, {covered:?} for covered ones"
    );
}

#[test]
fn shaping_time_does_not_square_with_the_number_of_paragraphs() {
    let mut font_system = bundled_fonts(1);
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
fn bidirectional_text_draws_in_every_widget() {
    assert_draws(&mixed_direction_texts());
}

#[test]
fn text_carrying_many_direction_marks_draws_in_every_widget() {
    assert_draws(&deeply_nested_texts());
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
fn the_editor_places_a_caret_at_every_step_through_bidirectional_text() {
    let contents = [
        "123 שלום",
        "12 مرحبا",
        "שלום\u{2029}abc",
        "abc שלום 123",
        "abc\u{2029}שלום",
        "hello مرحبا, world",
    ];
    for content in contents {
        let mut editor = Editor::with_text(content);
        lay_out_editor(&mut editor, 100.0);
        let steps = content.chars().count() + 1;
        let mut columns = BTreeSet::new();
        for motion in [Motion::Right, Motion::Left, Motion::Right] {
            for _ in 0..steps {
                caret(&editor);
                columns.insert(editor.cursor().position.column);
                editor.perform(Action::Move(motion));
                lay_out_editor(&mut editor, 100.0);
            }
        }
        assert!(
            columns.contains(&0) && columns.contains(&content.len()),
            "{content:?} only reached {columns:?}"
        );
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

    let settings = iced::Settings {
        fonts: UI_FONT_FILES.into_iter().map(Into::into).collect(),
        ..iced::Settings::default()
    };
    Simulator::with_size(settings, (1200.0, 800.0), super::root(&state))
        .snapshot(&state.theme())
        .expect("paint the app");
}
