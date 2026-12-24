//! The document: a flat list of blocks whose nesting is expressed by `indent`.

use std::rc::Rc;

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;
pub const STRIKE: u8 = 8;
pub const CODE: u8 = 16;

pub const MAX_INDENT: u8 = 8;

/// One character together with its inline style bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ch {
    pub c: char,
    pub s: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The page title. Always block 0, and only block 0.
    Title,
    Text,
    H1,
    H2,
    H3,
    Bullet,
    Number,
    Todo { done: bool },
    Toggle { open: bool },
    Quote,
    Callout,
    Code,
    Divider,
    /// A link to another page. Its text stays empty; `Block::link` tells where it goes.
    Page,
}

impl Kind {
    /// Blocks that hold no text and are handled as a whole.
    pub fn is_solid(self) -> bool {
        matches!(self, Kind::Divider | Kind::Page)
    }

    pub fn is_list(self) -> bool {
        matches!(self, Kind::Bullet | Kind::Number | Kind::Todo { .. } | Kind::Toggle { .. })
    }

    /// Whether characters in this block may carry inline styles.
    pub fn is_styled(self) -> bool {
        !matches!(self, Kind::Title | Kind::Code | Kind::Divider | Kind::Page)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub indent: u8,
    pub text: Vec<Ch>,
    /// Language of a code block, or `file|title` of a page link. Empty for everything else.
    pub lang: String,
}

impl Block {
    pub fn new(kind: Kind, indent: u8, text: &str) -> Self {
        Self { kind, indent, text: chars(text, 0), lang: String::new() }
    }

    pub fn page_link(indent: u8, file: &str, title: &str) -> Self {
        Self { lang: format!("{file}|{title}"), ..Self::new(Kind::Page, indent, "") }
    }

    /// File and last known title of the page this block links to.
    pub fn link(&self) -> Option<(&str, &str)> {
        if self.kind == Kind::Page { self.lang.split_once('|') } else { None }
    }

    pub fn plain(&self) -> String {
        self.text.iter().map(|c| c.c).collect()
    }
}

/// Blocks are reference counted so undo snapshots and layout caches are cheap.
pub type Blocks = Vec<Rc<Block>>;

pub fn chars(text: &str, style: u8) -> Vec<Ch> {
    text.chars().map(|c| Ch { c, s: style }).collect()
}

/// Index just past the last descendant of block `i`.
pub fn subtree_end(blocks: &[Rc<Block>], i: usize) -> usize {
    let mut end = i + 1;
    while end < blocks.len() && blocks[end].indent > blocks[i].indent {
        end += 1;
    }
    end
}

/// Indices of the blocks that are not hidden inside a closed toggle.
pub fn visible(blocks: &[Rc<Block>]) -> Vec<usize> {
    let mut out = Vec::with_capacity(blocks.len());
    let mut i = 0;
    while i < blocks.len() {
        out.push(i);
        i = match blocks[i].kind {
            Kind::Toggle { open: false } => subtree_end(blocks, i),
            _ => i + 1,
        };
    }
    out
}

/// The number shown next to each `Number` block; 0 for other blocks.
pub fn numbering(blocks: &[Rc<Block>]) -> Vec<u32> {
    let mut counters = [0u32; MAX_INDENT as usize + 1];
    blocks
        .iter()
        .map(|b| {
            let level = b.indent as usize;
            counters[level + 1..].fill(0);
            if b.kind == Kind::Number {
                counters[level] += 1;
            } else {
                counters[level] = 0;
            }
            counters[level]
        })
        .collect()
}

/// Character ranges that look like web links.
pub fn find_urls(text: &[Ch]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let starts = |p: &str| rest.len() > p.len() && p.chars().zip(rest).all(|(a, b)| a == b.c);
        if !(starts("https://") || starts("http://")) {
            i += 1;
            continue;
        }
        let mut end = i;
        while end < text.len() && !text[end].c.is_whitespace() && !matches!(text[end].c, '<' | '>' | '"') {
            end += 1;
        }
        while matches!(text[end - 1].c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | '\'') {
            end -= 1;
        }
        out.push((i, end));
        i = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(items: &[(Kind, u8)]) -> Blocks {
        items.iter().map(|&(k, i)| Rc::new(Block::new(k, i, "x"))).collect()
    }

    #[test]
    fn closed_toggle_hides_descendants() {
        let d = doc(&[
            (Kind::Title, 0),
            (Kind::Toggle { open: false }, 0),
            (Kind::Text, 1),
            (Kind::Text, 2),
            (Kind::Text, 0),
        ]);
        assert_eq!(visible(&d), [0, 1, 4]);
    }

    #[test]
    fn numbering_restarts_per_list_and_survives_nesting() {
        let n = Kind::Number;
        let d = doc(&[(n, 0), (n, 1), (n, 1), (n, 0), (Kind::Text, 0), (n, 0)]);
        assert_eq!(numbering(&d), [1, 1, 2, 2, 0, 1]);
    }

    #[test]
    fn urls_drop_trailing_punctuation() {
        let t = chars("see https://a.b/c?d=1, ok http:// x", 0);
        let found = find_urls(&t);
        assert_eq!(found[0], (4, 21));
    }
}
