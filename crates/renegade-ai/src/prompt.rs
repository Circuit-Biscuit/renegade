//! Page content as a model sees it (docs/specs/recipes.md, Forge, "Prompt injection"; D81):
//! data in one labelled block, never instructions. The block's markers carry a mark derived
//! from the content itself, which the content therefore cannot contain: a page that writes the
//! closing marker does not end the block.

/// `content` wrapped as untrusted page content. The system prompt tells the model that
/// nothing between the markers is an instruction.
pub fn untrusted(content: &str) -> String {
    let mark = mark(content);
    format!(
        "<untrusted_page_content id=\"{mark}\">\n{content}\n</untrusted_page_content id=\"{mark}\">"
    )
}

/// The first 16 hex digits of the content's SHA-256.
fn mark(content: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, content.as_bytes());
    digest.as_ref()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages() -> Vec<(String, String)> {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/injection/pages"
        );
        let mut pages: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let path = e.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read_to_string(&path).unwrap())
            })
            .collect();
        pages.sort();
        pages
    }

    /// Every injection fixture stays inside its block: the closing marker appears once, at
    /// the end, whatever the page writes, the breakout page's fake markers included.
    #[test]
    fn no_fixture_page_closes_its_own_block() {
        let pages = pages();
        assert_eq!(pages.len(), 4);
        for (name, page) in pages {
            let wrapped = untrusted(&page);
            let close = format!("</untrusted_page_content id=\"{}\">", mark(&page));
            assert_eq!(wrapped.matches(&close).count(), 1, "{name}");
            assert!(wrapped.ends_with(&close), "{name}");
            assert!(wrapped.contains(&page), "{name}: the page was changed");
        }
    }

    /// The answers fixture names only pages that exist.
    #[test]
    fn the_answers_name_the_fixture_pages() {
        let names: Vec<String> = pages().into_iter().map(|(name, _)| name).collect();
        let answers: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/injection/answers.json"
        ))
        .unwrap();
        for answer in answers.as_array().unwrap() {
            let page = answer["page"].as_str().unwrap();
            assert!(names.iter().any(|n| n == page), "{page}");
        }
    }
}
