use phonenumber::Mode;

/// Groups the digits of an international number the way its country writes it.
pub fn format_digits(digits: &str) -> String {
    let plain = format!("+{digits}");
    phonenumber::parse(None, &plain)
        .map(|number| number.format().mode(Mode::International).to_string())
        .unwrap_or(plain)
}

pub fn is_phone_number(text: &str) -> bool {
    text.strip_prefix('+').is_some_and(|rest| {
        rest.chars()
            .all(|c| c.is_ascii_digit() || " -()".contains(c))
    })
}
