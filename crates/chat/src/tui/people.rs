//! Completion and display use only pinned profiles. Typing never sends a lookup.
use chat_client::Client;
use chat_protocol::{Id, MAX_TEXT};
use std::ops::Range;

#[derive(Debug)]
pub struct Person {
    pub id: Id,
    pub name: String,
    pub display: String,
    pub member: bool,
    pub invited: bool,
    pub own: bool,
}

#[cfg(test)]
impl Person {
    pub fn member(name: &str, display: &str) -> Self {
        Self {
            id: Id::new(),
            name: name.into(),
            display: display.into(),
            member: true,
            invited: false,
            own: false,
        }
    }
}

pub fn known(client: &Client, room: Option<Id>) -> Vec<Person> {
    let current = room.and_then(|id| client.rooms().get(&id)).map(|v| &v.room);
    let mut people: Vec<_> = client
        .contacts()
        .iter()
        .map(|(&id, contact)| Person {
            id,
            name: contact.name().to_string(),
            display: contact.display().to_string(),
            member: current.is_some_and(|r| r.members.contains_key(&id)),
            invited: current.is_some_and(|r| r.invitations.contains_key(&id)),
            own: id == client.user(),
        })
        .collect();
    people.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    people
}

fn username_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"._-".contains(&b)
}

fn boundary(prefix: &str) -> bool {
    prefix
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_ascii_alphanumeric() && !"_./-+@\\".contains(c))
}

/// Find the complete token, including the untyped suffix after the cursor.
pub fn token(text: &str, cursor: usize) -> Option<Range<usize>> {
    // A display name can use non-Latin letters. Only the inserted handle
    // and the existing handle suffix have to be ASCII.
    let bytes = text.as_bytes();
    let mut start = cursor;
    for (i, ch) in text.get(..cursor)?.char_indices().rev().take(65) {
        if !ch.is_alphanumeric() && !"._-".contains(ch) {
            break;
        }
        start = i;
    }
    if start == 0 || bytes[start - 1] != b'@' || !boundary(&text[..start - 1]) {
        return None;
    }
    let mut end = cursor;
    while end < bytes.len() && username_byte(bytes[end]) && end - cursor <= 64 {
        end += 1;
    }
    if text[start..end].chars().count() > 64 {
        return None;
    }
    Some(start - 1..end)
}

#[derive(Debug)]
pub struct Mention {
    pub display: Range<usize>,
    pub handle: Range<usize>,
}

/// Byte ranges refer to the displayed text. Keep the signed text unmodified
/// and never expand a substring of an email or an unknown username.
pub fn expand(text: String, people: &[Person]) -> (String, Vec<Mention>) {
    expand_if(text, people, |p| p.member)
}

pub fn expand_if(
    text: String,
    people: &[Person],
    member: impl Fn(&Person) -> bool,
) -> (String, Vec<Mention>) {
    if people.is_empty() || !text.contains('@') {
        return (text, vec![]);
    }
    let mut out = String::new();
    let mut mentions = Vec::new();
    let mut previous = 0;
    let mut in_code = false;
    for (i, ch) in text.match_indices(['@', '\u{60}']) {
        if ch == "\u{60}" {
            in_code = !in_code;
            continue;
        }
        if in_code || !boundary(&text[..i]) {
            continue;
        }
        let tail = &text[i + 1..];
        let n = tail
            .bytes()
            .take(65)
            .take_while(|b| username_byte(*b))
            .count();
        if n == 0 || n > 64 {
            continue;
        }
        let lookup = |name: &str| {
            people
                .binary_search_by(|p| p.name.as_str().cmp(name))
                .ok()
                .map(|at| &people[at])
        };
        let word = &tail[..n];
        let Some(p) = lookup(word)
            .or_else(|| word.strip_suffix('.').and_then(lookup))
            .filter(|p| member(p))
        else {
            continue;
        };
        if mentions.len() >= 4096
            || out.len() + text.len() - previous + p.display.len() + 1 > 2 * MAX_TEXT
        {
            break;
        }
        out.push_str(&text[previous..i]);
        let start = out.len();
        out.push_str(&p.display);
        let display = start..out.len();
        out.push(' ');
        let start = out.len();
        previous = i + 1 + p.name.len();
        out.push_str(&text[i..previous]);
        mentions.push(Mention {
            display,
            handle: start..out.len(),
        });
    }
    if mentions.is_empty() {
        return (text, mentions);
    }
    out.push_str(&text[previous..]);
    (out, mentions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_mentions_keep_mail_code_and_unknown_handles_intact() {
        let people = [Person::member("Li._-", "小李")];
        let original = "hi @Li._-! @li._- @Li._-plus a@Li._- \u{60}@Li._-\u{60} @Li._-.";
        let (text, ranges) = expand(original.into(), &people);
        assert_eq!(
            text,
            "hi 小李 @Li._-! @li._- @Li._-plus a@Li._- \u{60}@Li._-\u{60} 小李 @Li._-."
        );
        assert_eq!(ranges.len(), 2);
        assert_eq!(&text[ranges[1].handle.clone()], "@Li._-");
        assert_eq!(token("see @Li._- later", 6), Some(4..10));
        assert!(token("a@li", 4).is_none());
    }
}
