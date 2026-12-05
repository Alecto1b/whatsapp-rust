use unicode_segmentation::UnicodeSegmentation;

const LARGE_EMOJI_SIZES: [f32; 3] = [60.0, 36.0, 24.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mono: bool,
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
    Styled {
        start: usize,
        marker: char,
        inner: &'a str,
    },
}

impl Token<'_> {
    const fn start(self) -> usize {
        match self {
            Self::Link { start, .. } | Self::Styled { start, .. } => start,
        }
    }

    const fn end(self) -> usize {
        match self {
            Self::Link { start, url } => start + url.len(),
            Self::Styled { start, inner, .. } => start + inner.len() + 2,
        }
    }
}

pub fn parse(input: &str) -> Vec<Segment<'_>> {
    parse_styled(input, TextStyle::default())
}

/// The text as read, with the formatting markers removed.
pub fn plain(input: &str) -> String {
    parse(input)
        .into_iter()
        .map(|segment| match segment {
            Segment::Text(content, _) | Segment::Link(content, _) => content,
        })
        .collect()
}

fn parse_styled(input: &str, style: TextStyle) -> Vec<Segment<'_>> {
    if input.is_empty() {
        return Vec::new();
    }
    let Some(token) = next_token(input) else {
        return vec![Segment::Text(input, style)];
    };

    let before = (token.start() > 0).then(|| Segment::Text(&input[..token.start()], style));
    let middle = match token {
        Token::Link { url, .. } => vec![Segment::Link(url, style)],
        Token::Styled {
            marker: '`', inner, ..
        } => vec![Segment::Text(
            inner,
            TextStyle {
                mono: true,
                ..style
            },
        )],
        Token::Styled { marker, inner, .. } => parse_styled(inner, styled(style, marker)),
    };

    before
        .into_iter()
        .chain(middle)
        .chain(parse_styled(&input[token.end()..], style))
        .collect()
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

fn next_token(input: &str) -> Option<Token<'_>> {
    input.char_indices().find_map(|(start, ch)| {
        let boundary = input[..start]
            .chars()
            .next_back()
            .is_none_or(|prev| !prev.is_alphanumeric());
        if !boundary {
            return None;
        }
        if let Some(url) = link_at(&input[start..]) {
            return Some(Token::Link { start, url });
        }
        styled_at(&input[start..], ch).map(|inner| Token::Styled {
            start,
            marker: ch,
            inner,
        })
    })
}

fn link_at(rest: &str) -> Option<&str> {
    let prefix = ["https://", "http://", "www."]
        .into_iter()
        .find(|prefix| rest.starts_with(prefix))?;
    let raw = rest.split(char::is_whitespace).next()?;
    let url = raw.trim_end_matches(['.', ',', ':', ';', '!', '?', ')', ']', '"', '\'']);
    (url.len() > prefix.len()).then_some(url)
}

fn styled_at(rest: &str, marker: char) -> Option<&str> {
    if !matches!(marker, '*' | '_' | '~' | '`') {
        return None;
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
        let closes = !inner.ends_with(char::is_whitespace)
            && !inner.contains('\n')
            && body[end + 1..]
                .chars()
                .next()
                .is_none_or(|next| !next.is_alphanumeric());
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
}
