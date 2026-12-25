//! A reply's prose, a block at a time.

use markdown::{ParseOptions, mdast::Node};

/// The prose of a Markdown text: each paragraph, list item, heading and table cell by itself, so no noun phrase runs from
/// one into the next. Code blocks, HTML, pictures and bare addresses left out; a link or a code span is what it says.
pub fn blocks(md: &str) -> Vec<String> {
    let mut out = Vec::new();
    if baude_plaintext::too_nested(md) {
        return out;
    }
    // (read as the transcript is; one tilde is "about", not struck through)
    let options = ParseOptions { gfm_strikethrough_single_tilde: false, ..ParseOptions::gfm() };
    if let Ok(root) = markdown::to_mdast(md, &options) {
        walk(&root, &mut out);
    }
    out
}

fn walk(node: &Node, out: &mut Vec<String>) {
    match node {
        Node::Paragraph(_) | Node::Heading(_) | Node::TableCell(_) => {
            let mut text = String::new();
            for child in node.children().into_iter().flatten() {
                inline(child, &mut text);
            }
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !text.is_empty() {
                out.push(text);
            }
        }
        _ => node.children().into_iter().flatten().for_each(|child| walk(child, out)),
    }
}

fn inline(node: &Node, text: &mut String) {
    match node {
        Node::Text(t) => text.push_str(&t.value),
        Node::InlineCode(code) => text.push_str(&code.value),
        Node::Break(_) => text.push(' '),
        // (an address by itself says nothing)
        Node::Link(link) if link.children.iter().any(|c| matches!(c, Node::Text(t) if link.url.ends_with(&t.value) && t.value.contains(['.', ':']))) => {
            text.push(' ')
        }
        Node::Html(_) | Node::Image(_) | Node::ImageReference(_) | Node::FootnoteReference(_) => text.push(' '),
        _ => node.children().into_iter().flatten().for_each(|child| inline(child, text)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_read_a_block_at_a_time() {
        let md = "## The platform\n\nThe **platform** runs [the job](https://x.y/z) and `build_app`.\n\n\
                  ```\nthe code isn't prose\n```\n- an item\n- [ ] a box\n\n| col | the cell |\n|---|---|\n> a quote";
        assert_eq!(
            blocks(md),
            ["The platform", "The platform runs the job and build_app.", "an item", "a box", "col", "the cell", "a quote"]
        );
    }

    #[test]
    fn addresses_pictures_and_html_say_nothing() {
        assert_eq!(blocks("See https://x.y/the-thing\nnow. ![the map](m.png) <b>the end</b>"), ["See now. the end"]);
    }

    #[test]
    fn marks_nested_past_reading_say_nothing() {
        assert!(blocks(&(">".repeat(100_000) + " the platform")).is_empty());
    }
}
