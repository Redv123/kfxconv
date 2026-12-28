//! What a `font-family` stack asks for.

/// The face a stack prefers: its first entry, unquoted.
pub fn preferred_font_face(stack: &str) -> &str {
    stack
        .split(',')
        .next()
        .unwrap_or(stack)
        .trim()
        .trim_matches('"')
}

/// A stack with no padding around its separators — `a, b` becomes `a,b`.
pub fn compact_font_stack(stack: &str) -> String {
    stack
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferred_face_is_the_first_entry() {
        assert_eq!(preferred_font_face("booksming, serif"), "booksming");
        assert_eq!(preferred_font_face("\"標楷體\", serif"), "標楷體");
        assert_eq!(preferred_font_face("serif"), "serif");
    }

    #[test]
    fn compacting_keeps_spaces_inside_names() {
        assert_eq!(
            compact_font_stack("default, times new roman, serif"),
            "default,times new roman,serif"
        );
        assert_eq!(compact_font_stack("serif"), "serif");
        assert_eq!(compact_font_stack("a,  ,b"), "a,b");
    }
}
