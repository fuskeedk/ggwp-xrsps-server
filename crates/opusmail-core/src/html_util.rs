/// Sanitize untrusted HTML for safe display and derive plain text.
pub fn sanitize_html(html: &str) -> String {
    ammonia::clean(html)
}

/// Convert HTML to readable plain text (used when a message has no text/plain part).
pub fn html_to_plain(html: &str) -> String {
    html2text::from_read(html.as_bytes(), 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_script_tags() {
        let dirty = r#"<p>Hello<script>alert('x')</script><b>world</b></p>"#;
        let clean = sanitize_html(dirty);
        assert!(!clean.to_lowercase().contains("script"));
        assert!(clean.contains("Hello"));
        assert!(clean.contains("world"));
    }

    #[test]
    fn html_to_plain_keeps_text() {
        let plain = html_to_plain("<p>Hi <strong>there</strong></p>");
        assert!(plain.to_lowercase().contains("hi"));
        assert!(plain.to_lowercase().contains("there"));
    }
}
