//! Text layout helpers that don't depend on a font library.

/// Greedy word wrap. `measure` returns the width of a string in the caller's units.
/// A single word wider than `max_width` gets a line to itself rather than being split.
pub fn wrap(text: &str, max_width: f32, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
            continue;
        }
        let candidate = format!("{current} {word}");
        if measure(&candidate) <= max_width {
            current = candidate;
        } else {
            lines.push(std::mem::replace(&mut current, word.to_string()));
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    // One unit per character keeps the expectations readable.
    fn chars(s: &str) -> f32 {
        s.chars().count() as f32
    }

    #[test]
    fn short_text_stays_on_one_line() {
        assert_eq!(wrap("hello world", 20.0, chars), vec!["hello world"]);
    }

    #[test]
    fn wraps_at_word_boundaries() {
        assert_eq!(
            wrap("the quick brown fox jumps", 11.0, chars),
            vec!["the quick", "brown fox", "jumps"]
        );
    }

    #[test]
    fn long_word_gets_its_own_line() {
        assert_eq!(
            wrap("a supercalifragilistic b", 5.0, chars),
            vec!["a", "supercalifragilistic", "b"]
        );
    }

    #[test]
    fn collapses_whitespace_and_handles_empty() {
        assert_eq!(wrap("  a   b  ", 10.0, chars), vec!["a b"]);
        assert!(wrap("   ", 10.0, chars).is_empty());
    }
}
