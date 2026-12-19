use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Deserialize, Serialize, Default)]
pub struct Story {
    pub title: String,
    /// Story body. For obsidian-linked stories this is not stored in the json file;
    /// it is loaded from / saved to the markdown file at `path` instead.
    #[serde(default)]
    pub text: String,
    /// Path to a linked obsidian markdown file, relative to SPAM_DIR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Directory (relative to $HOME) holding images for an obsidian-linked story.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets_path: Option<String>,
    #[serde(default)]
    entries: HashMap<String, String>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    instruction: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    pub images: Vec<String>,
}

impl Story {
    pub(crate) fn new(title: String) -> Self {
        Self {
            title,
            ..Self::default()
        }
    }

    pub(crate) fn new_linked(title: String, path: String) -> Self {
        Self {
            title,
            path: Some(path),
            ..Self::default()
        }
    }
}

/// Splits leading YAML frontmatter (`---` ... `---`) off a markdown document.
/// Returns `(frontmatter, body)`; frontmatter is empty if there is none.
pub fn split_frontmatter(s: &str) -> (&str, &str) {
    let Some(first_end) = s.find('\n') else {
        return ("", s);
    };
    if s[..first_end].trim_end() != "---" {
        return ("", s);
    }
    let mut pos = first_end + 1;
    loop {
        let end = s[pos..].find('\n').map(|i| pos + i);
        let line = &s[pos..end.unwrap_or(s.len())];
        if line.trim_end() == "---" {
            return s.split_at(end.map(|e| e + 1).unwrap_or(s.len()));
        }
        match end {
            Some(e) => pos = e + 1,
            None => return ("", s),
        }
    }
}

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp"];

fn is_image_name(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

pub struct TrailingImage<'a> {
    /// File name of the embedded image (no `|width`, no directories).
    pub name: &'a str,
    /// The raw `![[...]]` embed as written in the markdown.
    pub raw: &'a str,
}

/// Splits a run of whitespace-separated `![[image.ext|width]]` embeds off the end of a
/// markdown body. Returns `(body, trailing block incl. leading whitespace, embeds in order)`.
pub fn split_trailing_images(s: &str) -> (&str, &str, Vec<TrailingImage<'_>>) {
    let mut end = s.len();
    let mut images = Vec::new();
    loop {
        let trimmed = s[..end].trim_end();
        let Some(before) = trimmed.strip_suffix("]]") else {
            break;
        };
        let Some(start) = before.rfind("![[") else {
            break;
        };
        let inner = &before[start + 3..];
        if inner.contains(['[', ']', '\n']) {
            break;
        }
        let target = inner.split('|').next().unwrap_or_default().trim();
        let name = target.rsplit('/').next().unwrap_or_default();
        if !is_image_name(name) {
            break;
        }
        images.push(TrailingImage {
            name,
            raw: &trimmed[start..],
        });
        end = start;
    }
    if images.is_empty() {
        return (s, "", images);
    }
    images.reverse();
    let body = s[..end].trim_end();
    (body, &s[body.len()..], images)
}

/// Extracts the editable text of a linked markdown file (no frontmatter, no trailing
/// image embeds) and the names of the trailing images.
pub fn md_to_text(md: &str) -> (String, Vec<String>) {
    let (body, _, images) = split_trailing_images(split_frontmatter(md).1);
    (
        body.to_string(),
        images.into_iter().map(|i| i.name.to_string()).collect(),
    )
}

/// Builds new markdown file contents from edited `text`, keeping the frontmatter and
/// trailing image embeds currently in `existing_md`.
pub fn text_to_md(existing_md: &str, text: &str) -> String {
    let (frontmatter, rest) = split_frontmatter(existing_md);
    let (_, block, _) = split_trailing_images(rest);
    if block.is_empty() {
        format!("{frontmatter}{text}")
    } else {
        format!("{frontmatter}{}{block}", text.trim_end())
    }
}

/// Removes embeds of `name` from the trailing image block. None if it wasn't there.
pub fn remove_trailing_image(md: &str, name: &str) -> Option<String> {
    let (frontmatter, rest) = split_frontmatter(md);
    let (body, block, images) = split_trailing_images(rest);
    if !images.iter().any(|i| i.name == name) {
        return None;
    }
    let remaining: Vec<&str> = images
        .iter()
        .filter(|i| i.name != name)
        .map(|i| i.raw)
        .collect();
    if remaining.is_empty() {
        return Some(format!("{frontmatter}{body}"));
    }
    let lead = &block[..block.find("![[").unwrap_or(0)];
    Some(format!("{frontmatter}{body}{lead}{}", remaining.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_images() {
        let md = "---\na: b\n---\nstory ![[mid.png]] text\n\n![[a.png|300]]  \n\n![[dir/b.JPG]]\n";
        let (text, names) = md_to_text(md);
        assert_eq!(text, "story ![[mid.png]] text");
        assert_eq!(names, vec!["a.png", "b.JPG"]);

        // Editor text round-trips without growing whitespace.
        let written = text_to_md(md, "story ![[mid.png]] text\n");
        assert_eq!(written, md);

        // Non-image embeds stop the scan.
        assert_eq!(
            md_to_text("x\n![[a.png]]\n![[note]]").1,
            Vec::<String>::new()
        );
        assert_eq!(md_to_text("x\n![[note]]\n![[a.png]]").1, vec!["a.png"]);
        assert_eq!(
            md_to_text("![[a.png]]"),
            (String::new(), vec!["a.png".to_string()])
        );
        assert_eq!(text_to_md("plain", "new\n"), "new\n");

        assert_eq!(
            remove_trailing_image(md, "a.png").unwrap(),
            "---\na: b\n---\nstory ![[mid.png]] text\n\n![[dir/b.JPG]]"
        );
        assert_eq!(
            remove_trailing_image("x\n![[a.png]]", "a.png").unwrap(),
            "x"
        );
        assert!(remove_trailing_image(md, "mid.png").is_none());
    }

    #[test]
    fn frontmatter() {
        assert_eq!(split_frontmatter("hello"), ("", "hello"));
        assert_eq!(
            split_frontmatter("---\na: b\n---\nbody"),
            ("---\na: b\n---\n", "body")
        );
        assert_eq!(split_frontmatter("---\na: b\n---"), ("---\na: b\n---", ""));
        assert_eq!(
            split_frontmatter("---\nunterminated"),
            ("", "---\nunterminated")
        );
        assert_eq!(
            split_frontmatter("text\n---\nmore"),
            ("", "text\n---\nmore")
        );
        assert_eq!(
            split_frontmatter("---\r\na: b\r\n---\r\nbody"),
            ("---\r\na: b\r\n---\r\n", "body")
        );
    }
}
