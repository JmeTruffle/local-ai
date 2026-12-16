//! Local auto-title of a conversation: no inference, only the first line of
//! the first user message without Markdown markers.

pub const DEFAULT_TITLE: &str = "Новый чат";
const MAX_CHARS: usize = 60;

pub fn auto_title(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("```") && !line.starts_with("~~~"))
        .unwrap_or_default();
    let plain = strip_markdown(line);
    let words: Vec<&str> = plain.split_whitespace().collect();
    if words.is_empty() {
        return DEFAULT_TITLE.to_owned();
    }
    shorten(&words)
}

/// Removes block markers at the start (headings, quotes, list bullets and
/// numbers), inline emphasis/code characters and link targets.
fn strip_markdown(line: &str) -> String {
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start();
        let next = trimmed
            .strip_prefix('#')
            .or_else(|| trimmed.strip_prefix('>'))
            .or_else(|| trimmed.strip_prefix("- "))
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
            .or_else(|| strip_ordered_marker(trimmed));
        match next {
            Some(next) => rest = next,
            None => break,
        }
    }
    let mut out = String::with_capacity(rest.len());
    let mut chars = rest.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' | '_' | '`' | '~' | '[' => {}
            // "[text](target)": keep the text, drop the target.
            ']' if chars.peek() == Some(&'(') => {
                for skipped in chars.by_ref() {
                    if skipped == ')' {
                        break;
                    }
                }
            }
            ']' => {}
            _ => out.push(c),
        }
    }
    out
}

fn strip_ordered_marker(line: &str) -> Option<&str> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    line[digits..]
        .strip_prefix(". ")
        .or_else(|| line[digits..].strip_prefix(") "))
}

/// Joins whole words up to `MAX_CHARS` characters; a single longer word is cut.
fn shorten(words: &[&str]) -> String {
    let mut title = String::new();
    let mut length = 0;
    for word in words {
        let word_len = word.chars().count();
        let extra = if title.is_empty() {
            word_len
        } else {
            word_len + 1
        };
        if length + extra > MAX_CHARS {
            if title.is_empty() {
                title = word.chars().take(MAX_CHARS - 1).collect();
            }
            title.push('…');
            return title;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
        length += extra;
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_first_meaningful_line_without_markdown() {
        assert_eq!(
            auto_title("\n\n## **React** и `TypeScript`\nвторая строка"),
            "React и TypeScript"
        );
        assert_eq!(auto_title("```ts\nconst a = 1;\n```"), "const a = 1;");
        assert_eq!(
            auto_title("> 1. см. [доку](https://example.test/x) _срочно_"),
            "см. доку срочно"
        );
    }

    #[test]
    fn cuts_on_word_boundary_within_limit() {
        let title = auto_title(&"слово ".repeat(30));
        assert!(title.chars().count() <= MAX_CHARS);
        assert!(title.ends_with("слово…"));
        let long_word = auto_title(&"я".repeat(100));
        assert_eq!(long_word.chars().count(), MAX_CHARS);
    }

    #[test]
    fn empty_or_markup_only_text_gets_default_title() {
        assert_eq!(auto_title("   \n\t"), DEFAULT_TITLE);
        assert_eq!(auto_title("### ***"), DEFAULT_TITLE);
    }
}
