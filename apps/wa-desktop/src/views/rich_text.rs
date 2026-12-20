use unicode_segmentation::UnicodeSegmentation;

const LARGE_EMOJI_SIZES: [f32; 3] = [60.0, 36.0, 24.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mono: bool,
    pub quoted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment<'a> {
    Text(&'a str, TextStyle),
    Link(&'a str, TextStyle),
}

#[derive(Debug, Clone, Copy)]
enum Token<'a> {
    Link {
        start: usize,
        url: &'a str,
    },
    QuotePrefix {
        start: usize,
    },
    BulletPrefix {
        start: usize,
    },
    NumberedPrefix {
        start: usize,
        marker: &'a str,
    },
    Styled {
        start: usize,
        marker: char,
        delimiter_len: usize,
        inner: &'a str,
    },
}

impl Token<'_> {
    const fn start(self) -> usize {
        match self {
            Self::Link { start, .. }
            | Self::QuotePrefix { start }
            | Self::BulletPrefix { start }
            | Self::NumberedPrefix { start, .. }
            | Self::Styled { start, .. } => start,
        }
    }

    const fn end(self) -> usize {
        match self {
            Self::Link { start, url } => start + url.len(),
            Self::QuotePrefix { start } | Self::BulletPrefix { start } => start + 2,
            Self::NumberedPrefix { start, marker } => start + marker.len() + 1,
            Self::Styled {
                start,
                inner,
                delimiter_len,
                ..
            } => start + inner.len() + 2 * delimiter_len,
        }
    }
}

pub fn parse(input: &str) -> Vec<Segment<'_>> {
    parse_with_lists(input, true)
}

fn parse_with_lists(input: &str, lists: bool) -> Vec<Segment<'_>> {
    let mut segments = Vec::new();
    parse_styled(input, TextStyle::default(), true, lists, &mut segments);
    segments
}

/// Text snippets remove existing inline markers, but keep list prefixes as typed.
pub fn plain(input: &str) -> String {
    parse_with_lists(input, false)
        .into_iter()
        .map(|segment| match segment {
            Segment::Text(content, _) | Segment::Link(content, _) => content,
        })
        .collect()
}

fn parse_styled<'a>(
    mut input: &'a str,
    mut style: TextStyle,
    mut at_line_start: bool,
    lists: bool,
    segments: &mut Vec<Segment<'a>>,
) {
    while !input.is_empty() {
        let Some(token) = next_token(input, at_line_start, lists) else {
            push_text(input, &mut style, segments);
            break;
        };

        if token.start() > 0 {
            push_text(&input[..token.start()], &mut style, segments);
        }
        match token {
            Token::Link { url, .. } => segments.push(Segment::Link(url, style)),
            Token::QuotePrefix { .. } => style.quoted = true,
            // A non-breaking separator keeps the marker with its item on short wraps.
            Token::BulletPrefix { .. } => segments.push(Segment::Text("•\u{a0}", style)),
            Token::NumberedPrefix { marker, .. } => {
                segments.push(Segment::Text(marker, style));
                segments.push(Segment::Text("\u{a0}", style));
            }
            Token::Styled {
                marker: '`', inner, ..
            } => {
                let mut mono_style = TextStyle {
                    mono: true,
                    ..style
                };
                push_text(inner, &mut mono_style, segments);
                style.quoted = mono_style.quoted;
            }
            Token::Styled { marker, inner, .. } => {
                parse_styled(inner, styled(style, marker), false, false, segments);
            }
        }

        let end = token.end();
        at_line_start = input[..end].ends_with('\n');
        input = &input[end..];
    }
}

// A quote changes styling only to the first physical line ending. A monospace
// token may continue past it, so do not truncate the tokenizer at that boundary.
fn push_text<'a>(mut text: &'a str, style: &mut TextStyle, segments: &mut Vec<Segment<'a>>) {
    if style.quoted
        && let Some(newline) = text.find('\n')
    {
        let first_line = &text[..newline];
        let quoted = first_line.strip_suffix('\r').unwrap_or(first_line);
        if !quoted.is_empty() {
            segments.push(Segment::Text(quoted, *style));
        }
        text = &text[quoted.len()..];
        style.quoted = false;
    }
    if !text.is_empty() {
        segments.push(Segment::Text(text, *style));
    }
}

const fn styled(style: TextStyle, marker: char) -> TextStyle {
    match marker {
        '*' => TextStyle {
            bold: true,
            ..style
        },
        '_' => TextStyle {
            italic: true,
            ..style
        },
        '~' => TextStyle {
            strike: true,
            ..style
        },
        _ => style,
    }
}

fn next_token(input: &str, at_line_start: bool, lists: bool) -> Option<Token<'_>> {
    input.char_indices().find_map(|(start, ch)| {
        let rest = &input[start..];
        if (matches!(ch, '>' | '-' | '*') || lists && ch.is_ascii_digit())
            && (input[..start].ends_with('\n') || (start == 0 && at_line_start))
        {
            if ch == '>'
                && let Some(body) = rest.strip_prefix("> ")
                && !body
                    .split_once('\n')
                    .map_or(body, |(line, _)| line)
                    .trim()
                    .is_empty()
            {
                return Some(Token::QuotePrefix { start });
            }
            // Only the documented marker and one ASCII space before item text.
            // Empty, indented, or multiply spaced prefixes remain literal.
            if lists
                && matches!(ch, '-' | '*')
                && rest.as_bytes().get(1) == Some(&b' ')
                && rest[2..]
                    .chars()
                    .next()
                    .is_some_and(|ch| !ch.is_whitespace())
            {
                return Some(Token::BulletPrefix { start });
            }
            if lists
                && ch.is_ascii_digit()
                && let Some(marker) = numbered_marker(rest)
            {
                return Some(Token::NumberedPrefix { start, marker });
            }
        }
        let boundary = input[..start]
            .chars()
            .next_back()
            .is_none_or(|prev| !prev.is_alphanumeric() && !(ch == '`' && prev == '`'));
        if !boundary {
            return None;
        }
        if let Some(url) = link_at(&input[start..]) {
            return Some(Token::Link { start, url });
        }
        styled_at(&input[start..], ch).map(|(inner, delimiter_len)| Token::Styled {
            start,
            marker: ch,
            delimiter_len,
            inner,
        })
    })
}

// Keep the author's digits, without parsing or automatically renumbering them.
fn numbered_marker(rest: &str) -> Option<&str> {
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let item = rest[digits..].strip_prefix(". ")?;
    (digits > 0 && item.chars().next().is_some_and(|ch| !ch.is_whitespace()))
        .then_some(&rest[..digits + 1])
}

fn link_at(rest: &str) -> Option<&str> {
    let prefix = ["https://", "http://", "www."]
        .into_iter()
        .find(|prefix| rest.starts_with(prefix))?;
    let raw = rest.split(char::is_whitespace).next()?;
    let url = raw.trim_end_matches(['.', ',', ':', ';', '!', '?', ')', ']', '"', '\'']);
    (url.len() > prefix.len()).then_some(url)
}

fn styled_at(rest: &str, marker: char) -> Option<(&str, usize)> {
    if !matches!(marker, '*' | '_' | '~' | '`') {
        return None;
    }
    if marker == '`'
        && let Some(body) = rest.strip_prefix("```")
    {
        return fenced_monospace(body).map(|inner| (inner, 3));
    }
    let body = &rest[1..];
    if body
        .chars()
        .next()
        .is_none_or(|first| first.is_whitespace() || first == marker)
    {
        return None;
    }
    body.match_indices(marker).find_map(|(end, _)| {
        let inner = &body[..end];
        let after = &body[end + 1..];
        let closes = !inner.ends_with(char::is_whitespace)
            && !inner.contains('\n')
            && (marker != '`' || (!inner.ends_with('`') && !after.starts_with('`')))
            && after
                .chars()
                .next()
                .is_none_or(|next| !next.is_alphanumeric());
        closes.then_some((inner, 1))
    })
}

/// A triple-backtick fence is a single token, not a run of inline delimiters.
fn fenced_monospace(body: &str) -> Option<&str> {
    if body.starts_with('`') {
        return None;
    }
    body.match_indices("```").find_map(|(end, _)| {
        let inner = &body[..end];
        let after = &body[end + 3..];
        let closes = !inner.is_empty()
            && !inner.ends_with('`')
            && after
                .chars()
                .next()
                .is_none_or(|next| next != '`' && !next.is_alphanumeric());
        closes.then_some(inner)
    })
}

pub fn link_target(url: &str) -> String {
    if url.starts_with("www.") {
        format!("https://{url}")
    } else {
        url.to_string()
    }
}

/// The size WhatsApp Web draws a message made of one to three emojis and nothing else.
pub fn large_emoji_size(input: &str) -> Option<f32> {
    let graphemes: Vec<&str> = input
        .graphemes(true)
        .take(LARGE_EMOJI_SIZES.len() + 1)
        .collect();
    graphemes
        .iter()
        .all(|grapheme| emojis::get(grapheme).is_some())
        .then(|| graphemes.len().checked_sub(1))
        .flatten()
        .and_then(|index| LARGE_EMOJI_SIZES.get(index).copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: TextStyle = TextStyle {
        bold: false,
        italic: false,
        strike: false,
        mono: false,
        quoted: false,
    };

    #[test]
    fn markers_style_whole_words_and_nest() {
        let bold = TextStyle {
            bold: true,
            ..PLAIN
        };
        let bold_italic = TextStyle {
            italic: true,
            ..bold
        };
        assert_eq!(
            parse("a *big _deal_* now"),
            vec![
                Segment::Text("a ", PLAIN),
                Segment::Text("big ", bold),
                Segment::Text("deal", bold_italic),
                Segment::Text(" now", PLAIN),
            ]
        );
    }

    #[test]
    fn triple_backticks_style_the_full_body_without_leaking_delimiters() {
        let mono = TextStyle {
            mono: true,
            ..PLAIN
        };
        let input = "try ```let n = 2;``` now";
        assert_eq!(
            parse(input),
            vec![
                Segment::Text("try ", PLAIN),
                Segment::Text("let n = 2;", mono),
                Segment::Text(" now", PLAIN),
            ]
        );
        assert_eq!(plain(input), "try let n = 2; now");
        assert_eq!(parse("`x`"), vec![Segment::Text("x", mono)]);
    }

    #[test]
    fn triple_backticks_keep_multiline_code_and_inline_symbols_literal() {
        let mono = TextStyle {
            mono: true,
            ..PLAIN
        };
        let code = "\n*star* + `inner`\nhttps://example.invalid\n";
        let input = format!("```{code}```");
        assert_eq!(parse(&input), vec![Segment::Text(code, mono)]);
        assert_eq!(plain(&input), code);
    }

    #[test]
    fn malformed_backtick_runs_do_not_become_single_tick_tokens() {
        for input in [
            "```open`",
            "``x``",
            "````x````",
            "```x``",
            "```x````",
            "````x```",
        ] {
            assert_eq!(parse(input), vec![Segment::Text(input, PLAIN)], "{input}");
            assert_eq!(plain(input), input);
        }
    }

    #[test]
    fn line_prefix_quotes_only_its_own_nonempty_line() {
        let quote = TextStyle {
            quoted: true,
            ..PLAIN
        };
        let bold_quote = TextStyle {
            bold: true,
            ..quote
        };
        let input = "before\n> *Review* https://example.invalid\r\n> Later\nafter";
        assert_eq!(
            parse(input),
            vec![
                Segment::Text("before\n", PLAIN),
                Segment::Text("Review", bold_quote),
                Segment::Text(" ", quote),
                Segment::Link("https://example.invalid", quote),
                Segment::Text("\r\n", PLAIN),
                Segment::Text("Later", quote),
                Segment::Text("\nafter", PLAIN),
            ]
        );
        assert_eq!(
            plain(input),
            "before\nReview https://example.invalid\r\nLater\nafter"
        );
        assert_eq!(
            parse("> Review on Friday"),
            vec![Segment::Text("Review on Friday", quote)]
        );
    }

    #[test]
    fn quote_like_text_midline_escaped_and_in_code_stays_literal() {
        let mono = TextStyle {
            mono: true,
            ..PLAIN
        };
        for input in ["6 > 2", "\\> literal", " > indented", "> ", ">\ttab"] {
            assert_eq!(parse(input), vec![Segment::Text(input, PLAIN)], "{input}");
            assert_eq!(plain(input), input);
        }
        for (input, body) in [
            ("`> inline`", "> inline"),
            ("```\n> multiline\n```", "\n> multiline\n"),
        ] {
            assert_eq!(parse(input), vec![Segment::Text(body, mono)], "{input}");
            assert_eq!(plain(input), body);
        }
        assert_eq!(plain("*bold* > midline"), "bold > midline");
        assert_eq!(plain("*> bold literal*"), "> bold literal");
    }

    #[test]
    fn quotes_do_not_cut_off_multiline_monospace() {
        let mono = TextStyle {
            mono: true,
            ..PLAIN
        };
        let quoted_mono = TextStyle {
            quoted: true,
            ..mono
        };
        let input = "> ```first\r\n> second```\nordinary";
        assert_eq!(
            parse(input),
            vec![
                Segment::Text("first", quoted_mono),
                Segment::Text("\r\n> second", mono),
                Segment::Text("\nordinary", PLAIN),
            ]
        );
        assert_eq!(plain(input), "first\r\n> second\nordinary");
        assert_eq!(
            parse("> `> literal`"),
            vec![Segment::Text("> literal", quoted_mono)]
        );
    }

    #[test]
    fn previews_drop_markers_but_keep_the_words() {
        assert_eq!(
            plain("*bold* _it_ `a_b` snake_case"),
            "bold it a_b snake_case"
        );
    }

    #[test]
    fn identifiers_and_arithmetic_stay_literal() {
        for input in ["snake_case_name", "2*3*4 = 24", "a * b * c", "~ approx"] {
            assert_eq!(parse(input), vec![Segment::Text(input, PLAIN)], "{input}");
        }
    }

    #[test]
    fn links_keep_underscores_and_drop_trailing_punctuation() {
        assert_eq!(
            parse("see www.example.com/a_b_c."),
            vec![
                Segment::Text("see ", PLAIN),
                Segment::Link("www.example.com/a_b_c", PLAIN),
                Segment::Text(".", PLAIN),
            ]
        );
        assert_eq!(
            link_target("www.example.com"),
            "https://www.example.com".to_string()
        );
    }

    #[test]
    fn only_a_few_emojis_alone_are_shown_large_and_fewer_are_larger() {
        let sizes = ["🎉", "👍❤️", "👍❤️😂"].map(large_emoji_size);
        assert!(sizes.iter().all(Option::is_some), "{sizes:?}");
        assert!(sizes[0] > sizes[1] && sizes[1] > sizes[2], "{sizes:?}");
        for plain_size in ["👍 ❤️", "👍 ok", "🎉🎉🎉🎉", "123", ""] {
            assert_eq!(large_emoji_size(plain_size), None, "{plain_size}");
        }
    }

    #[test]
    fn message_bubble_renders_each_documented_bullet_at_a_physical_line_start() {
        let input = "initial\n- Satu\r\n* 二\n\n- 🟢\n* final";
        assert_eq!(
            rendered(input),
            "initial\n•\u{a0}Satu\r\n•\u{a0}二\n\n•\u{a0}🟢\n•\u{a0}final"
        );

        assert_eq!(rendered("* First"), "•\u{a0}First");
        assert_eq!(rendered("- Last"), "•\u{a0}Last");
    }

    #[test]
    fn bullet_items_keep_inline_text_styles_and_links() {
        let bold = TextStyle {
            bold: true,
            ..PLAIN
        };
        let italic = TextStyle {
            italic: true,
            ..PLAIN
        };
        assert_eq!(
            parse("* *Review* _later_ https://example.invalid"),
            vec![
                Segment::Text("•\u{a0}", PLAIN),
                Segment::Text("Review", bold),
                Segment::Text(" ", PLAIN),
                Segment::Text("later", italic),
                Segment::Text(" ", PLAIN),
                Segment::Link("https://example.invalid", PLAIN),
            ]
        );
        assert_eq!(plain("- *Review*\r\n* _later_"), "- Review\r\n* later");
    }

    #[test]
    fn no_bullet_rendering_for_literal_or_undocumented_prefixes() {
        for literal in [
            "example - word",
            "5 * 4",
            "\\- escaped\n\\* escaped",
            " - indented\n\t* indented",
            "-word\n*word",
            "-\n*",
            "- \n* \r\nend",
            "-\ttab",
            "-  extra space\n* \ttab after the separator",
            "– en dash",
        ] {
            assert_eq!(rendered(literal), literal, "{literal:?}");
        }
        assert_eq!(rendered("*bold*"), "bold");
    }

    #[test]
    fn list_like_text_does_not_nest_in_quotes_or_monospace() {
        let quoted = TextStyle {
            quoted: true,
            ..PLAIN
        };
        let mono = TextStyle {
            mono: true,
            ..PLAIN
        };
        assert_eq!(
            parse("> - quoted\n* > literal"),
            vec![
                Segment::Text("- quoted", quoted),
                Segment::Text("\n", PLAIN),
                Segment::Text("•\u{a0}", PLAIN),
                Segment::Text("> literal", PLAIN),
            ]
        );
        assert_eq!(
            parse("\x60\x60\x60\n- literal\n* literal\n\x60\x60\x60\n- item"),
            vec![
                Segment::Text("\n- literal\n* literal\n", mono),
                Segment::Text("\n", PLAIN),
                Segment::Text("•\u{a0}", PLAIN),
                Segment::Text("item", PLAIN),
            ]
        );
        assert_eq!(
            parse("\x60* literal\x60"),
            vec![Segment::Text("* literal", mono)]
        );
        assert_eq!(rendered("- * text"), "•\u{a0}* text");
    }

    #[test]
    fn each_physical_line_keeps_its_authored_number_with_the_item() {
        let raw = "Before\n7. Bring an adapter\r\n13. 看笔记\n\n11. 🟢\nDone";
        assert_eq!(
            rendered(raw),
            "Before\n7.\u{a0}Bring an adapter\r\n13.\u{a0}看笔记\n\n11.\u{a0}🟢\nDone"
        );
        assert_eq!(plain(raw), raw);
        assert_eq!(rendered("3. First"), "3.\u{a0}First");
    }

    #[test]
    fn numbered_list_body_keeps_inline_styles_links_and_plain_prefixes() {
        let bold = TextStyle {
            bold: true,
            ..PLAIN
        };
        let raw = "17. *Review* https://example.invalid";
        assert_eq!(
            parse(raw),
            vec![
                Segment::Text("17.", PLAIN),
                Segment::Text("\u{a0}", PLAIN),
                Segment::Text("Review", bold),
                Segment::Text(" ", PLAIN),
                Segment::Link("https://example.invalid", PLAIN),
            ]
        );
        assert_eq!(plain(raw), "17. Review https://example.invalid");
    }

    #[test]
    fn inline_numbers_decimals_empty_and_ambiguous_prefixes_stay_literal() {
        for raw in [
            "progress 1. pending",
            "1.5 remaining\n3.14 is pi",
            " 1. indented\n\t2. indented",
            "\\1. escaped",
            "1. \n2.\r\n3. \r\n4.\ttext\n5.  text",
            "１. fullwidth\n1) other marker\n+1. signed",
        ] {
            assert_eq!(rendered(raw), raw, "{raw:?}");
            assert_eq!(plain(raw), raw, "{raw:?}");
        }
    }

    #[test]
    fn code_and_quotes_keep_literal_numbers_before_resuming_list_parsing() {
        let raw = "\x601. inline\x60\n\x60\x60\x60\n2. fenced\n\x60\x60\x60\n> 3. quoted\n- bullet\n8. item";
        assert_eq!(
            rendered(raw),
            "1. inline\n\n2. fenced\n\n3. quoted\n•\u{a0}bullet\n8.\u{a0}item"
        );
        assert_eq!(
            plain(raw),
            "1. inline\n\n2. fenced\n\n3. quoted\n- bullet\n8. item"
        );
    }

    fn rendered(input: &str) -> String {
        parse(input)
            .into_iter()
            .map(|segment| match segment {
                Segment::Text(content, _) | Segment::Link(content, _) => content,
            })
            .collect()
    }
}
