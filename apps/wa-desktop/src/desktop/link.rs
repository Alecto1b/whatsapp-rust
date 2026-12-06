use crate::model::ChatId;
use url::Url;

/// E.164 caps international numbers at 15 digits.
const MAX_DIGITS: usize = 15;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneLink(String);

impl PhoneLink {
    pub fn digits(&self) -> &str {
        &self.0
    }

    pub fn chat_id(&self) -> ChatId {
        ChatId::from(format!("{}@s.whatsapp.net", self.0))
    }
}

/// What a launch asks the running instance to do, one line on the instance socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchRequest {
    Show,
    OpenChat(PhoneLink),
}

impl LaunchRequest {
    pub fn from_arg(arg: Option<&str>) -> Self {
        let Some(arg) = arg else {
            return Self::Show;
        };
        parse_link(arg).map_or_else(
            || {
                log::warn!("ignoring a link that names no phone number: {arg}");
                Self::Show
            },
            Self::OpenChat,
        )
    }

    pub fn to_line(&self) -> String {
        match self {
            Self::Show => "show".to_string(),
            Self::OpenChat(phone) => format!("open {}", phone.digits()),
        }
    }

    pub fn from_line(line: &str) -> Option<Self> {
        match line.trim().split_once(' ') {
            None if line.trim() == "show" => Some(Self::Show),
            Some(("open", digits)) => phone(digits).map(Self::OpenChat),
            _ => None,
        }
    }
}

/// Accepts `whatsapp://send?phone=`, `https://wa.me/<number>` and
/// `https://api.whatsapp.com/send?phone=`, the links WhatsApp itself hands out.
pub fn parse_link(arg: &str) -> Option<PhoneLink> {
    let url = Url::parse(arg).ok()?;
    let query_phone = || {
        url.query_pairs()
            .find(|(key, _)| key == "phone")
            .map(|(_, value)| value.into_owned())
    };
    let raw = match (url.scheme(), url.host_str()?) {
        ("whatsapp", "send") => query_phone(),
        ("https" | "http", "wa.me" | "www.wa.me") => url
            .path_segments()
            .and_then(|mut segments| segments.next())
            .map(str::to_string),
        ("https" | "http", "api.whatsapp.com") if url.path() == "/send" => query_phone(),
        _ => None,
    }?;
    phone(&raw)
}

fn phone(raw: &str) -> Option<PhoneLink> {
    let digits: String = raw
        .chars()
        .filter(|c| !matches!(c, '+' | ' ' | '-' | '(' | ')' | '.'))
        .collect();
    let valid = !digits.is_empty()
        && digits.len() <= MAX_DIGITS
        && digits.bytes().all(|b| b.is_ascii_digit());
    valid.then_some(PhoneLink(digits))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digits(arg: &str) -> Option<String> {
        parse_link(arg).map(|phone| phone.digits().to_string())
    }

    #[test]
    fn chat_links_yield_the_number_they_name() {
        let number = Some("15550101234".to_string());
        assert_eq!(digits("whatsapp://send?phone=15550101234"), number);
        assert_eq!(
            digits("whatsapp://send?text=hi&phone=%2B1%20555-010-1234"),
            number
        );
        assert_eq!(digits("https://wa.me/15550101234"), number);
        assert_eq!(digits("https://wa.me/15550101234?text=hello"), number);
        assert_eq!(
            digits("https://api.whatsapp.com/send?phone=15550101234"),
            number
        );
        assert_eq!(
            parse_link("https://wa.me/15550101234").map(|phone| phone.chat_id()),
            Some(ChatId::from("15550101234@s.whatsapp.net"))
        );
    }

    #[test]
    fn links_without_a_usable_number_are_rejected() {
        assert_eq!(digits("whatsapp://send?text=hi"), None);
        assert_eq!(digits("whatsapp://send?phone="), None);
        assert_eq!(digits("https://wa.me/"), None);
        assert_eq!(digits("https://wa.me/message/ABCDEF"), None);
        assert_eq!(digits("https://wa.me/1234567890123456"), None);
        assert_eq!(digits("https://example.com/15550101234"), None);
        assert_eq!(digits("whatsapp://chat?phone=15550101234"), None);
        assert_eq!(digits("not a link"), None);
    }

    #[test]
    fn requests_survive_the_socket_line_and_bad_lines_are_dropped() {
        let open = LaunchRequest::from_arg(Some("https://wa.me/15550101234"));
        assert!(matches!(&open, LaunchRequest::OpenChat(phone) if phone.digits() == "15550101234"));
        for request in [LaunchRequest::Show, open] {
            assert_eq!(LaunchRequest::from_line(&request.to_line()), Some(request));
        }
        assert_eq!(
            LaunchRequest::from_arg(Some("https://wa.me/")),
            LaunchRequest::Show
        );
        assert_eq!(LaunchRequest::from_line("open 12ab"), None);
        assert_eq!(LaunchRequest::from_line("quit"), None);
    }
}
