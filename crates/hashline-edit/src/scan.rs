//! Prefix scanners shared by the hashline parser and prefix normalizer.

pub(crate) fn digits(s: &str) -> Option<(&str, &str)> {
    let len = s.bytes().take_while(u8::is_ascii_digit).count();
    (len > 0).then(|| s.split_at(len))
}

pub(crate) fn space(s: &str) -> Option<&str> {
    let rest = s.trim_start();
    (rest.len() < s.len()).then_some(rest)
}

pub(crate) fn keyword<'a>(s: &'a str, word: &str) -> Option<&'a str> {
    let (head, rest) = s.split_at_checked(word.len())?;
    head.eq_ignore_ascii_case(word).then_some(rest)
}

pub(crate) fn is_word(c: char) -> bool {
    c.is_alphanumeric()
        || c == '_'
        || matches!(
            c,
            '\u{200c}'
                | '\u{200d}'
                | '\u{24b6}'..='\u{24e9}'
                | '\u{1f130}'..='\u{1f149}'
                | '\u{1f150}'..='\u{1f169}'
                | '\u{1f170}'..='\u{1f189}'
        )
}

pub(crate) fn ends_word(s: &str) -> bool {
    !s.chars().next().is_some_and(is_word)
}

#[expect(dead_code, reason = "Retained from upstream oh-my-pi scan module")]
pub(crate) fn starts_word(s: &str) -> bool {
    !s.chars().next_back().is_some_and(is_word)
}
