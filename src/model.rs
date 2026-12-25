//! The document: a flat list of blocks whose nesting is expressed by `indent`.

use std::{cell::RefCell, rc::Rc};

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;
pub const STRIKE: u8 = 8;
pub const CODE: u8 = 16;

pub const MAX_INDENT: u8 = 8;

/// One character together with its inline style bits and link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ch {
    pub c: char,
    pub s: u8,
    /// Where the text leads: 0 for nowhere, else see `link_to` and `address`.
    pub l: u32,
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
    /// A picture kept next to the pages. Its text stays empty; see `Block::image`.
    Image,
    /// See the `table` module.
    Table,
}

impl Kind {
    /// Blocks that hold no text and are handled as a whole.
    pub fn is_solid(self) -> bool {
        matches!(self, Kind::Divider | Kind::Page | Kind::Image)
    }

    pub fn is_list(self) -> bool {
        matches!(self, Kind::Bullet | Kind::Number | Kind::Todo { .. } | Kind::Toggle { .. })
    }

    /// Whether characters in this block may carry inline styles.
    pub fn is_styled(self) -> bool {
        !matches!(self, Kind::Title | Kind::Code | Kind::Divider | Kind::Page | Kind::Image)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub indent: u8,
    pub text: Vec<Ch>,
    /// Language of a code block, `file|title` of a page link, `file|width|description` of a picture,
    /// or the alignment of a table's columns. Empty for everything else.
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

    /// `width` is 0 for a picture shown at its own size.
    pub fn picture(indent: u8, file: &str, width: u32, about: &str) -> Self {
        Self { lang: format!("{file}|{width}|{about}"), ..Self::new(Kind::Image, indent, "") }
    }

    /// File, width and description of a picture.
    pub fn image(&self) -> Option<(&str, u32, &str)> {
        let mut parts = self.lang.splitn(3, '|').filter(|_| self.kind == Kind::Image);
        Some((parts.next()?, parts.next()?.parse().ok()?, parts.next()?))
    }

    pub fn plain(&self) -> String {
        self.text.iter().map(|c| c.c).collect()
    }
}

/// Blocks are reference counted so undo snapshots and layout caches are cheap.
pub type Blocks = Vec<Rc<Block>>;

pub fn chars(text: &str, style: u8) -> Vec<Ch> {
    text.chars().map(|c| Ch { c, s: style, l: 0 }).collect()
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

thread_local! {
    /// Every address in use. Characters refer to them by position, so they stay small and `Copy`,
    /// and equal addresses always get equal numbers.
    static ADDRESSES: RefCell<Vec<Rc<str>>> = const { RefCell::new(Vec::new()) };
}

/// The number that makes a character link to this address.
pub fn link_to(url: &str) -> u32 {
    ADDRESSES.with_borrow_mut(|all| {
        let at = all.iter().position(|a| **a == *url).unwrap_or_else(|| {
            all.push(url.into());
            all.len() - 1
        });
        at as u32 + 1
    })
}

pub fn address(link: u32) -> Rc<str> {
    ADDRESSES.with_borrow(|all| all[link as usize - 1].clone())
}

/// Whether this names a picture inside our own folder. Anything else is left alone, so a page
/// from elsewhere cannot make us reach out to a server or to other parts of the disk.
pub fn is_picture_file(path: &str) -> bool {
    const TYPES: [&str; 8] = ["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff"];
    let known = path.rsplit_once('.').is_some_and(|(name, t)| !name.is_empty() && TYPES.contains(&t.to_ascii_lowercase().as_str()));
    known
        && !path.contains(['\\', ':', '*', '?', '"', '<', '>', '|', '#'])
        && !path.contains(char::is_control)
        && path.split('/').all(|part| !part.is_empty() && !part.starts_with('.') && part.trim() == part)
}

/// Whether this is a complete address that is safe to hand to the browser or mail program.
pub fn is_url(text: &str) -> bool {
    let scheme = ["https://", "http://", "mailto:"].into_iter().find(|s| text.get(..s.len()).is_some_and(|t| t.eq_ignore_ascii_case(s)));
    scheme.is_some_and(|s| text.len() > s.len())
        && !text.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '\\'))
}

/// Completes what someone typed as an address: `example.com` becomes `https://example.com`.
pub fn web_address(text: &str) -> Option<String> {
    let text = text.trim();
    let host = text.split(['/', '?', '#']).next().unwrap_or_default();
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    let full = if is_url(text) {
        text.to_string()
    } else if !name.contains('.') || name.starts_with('.') || name.ends_with('.') || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    } else if name.contains('@') {
        format!("mailto:{text}")
    } else {
        format!("https://{text}")
    };
    is_url(&full).then_some(full)
}

/// Everything in the text that can be opened, in order: linked words and bare web addresses.
pub fn links(text: &[Ch]) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    for (a, z) in find_urls(text) {
        let z = a + text[a..z].iter().take_while(|c| c.l == 0).count();
        if z > a {
            out.push((a, z, text[a..z].iter().map(|c| c.c).collect()));
        }
    }
    let mut a = 0;
    while a < text.len() {
        let l = text[a].l;
        let z = a + text[a..].iter().take_while(|c| c.l == l).count();
        if l != 0 {
            out.push((a, z, address(l).to_string()));
        }
        a = z;
    }
    out.sort_by_key(|l| l.0);
    out
}

/// Character ranges that look like web links.
fn find_urls(text: &[Ch]) -> Vec<(usize, usize)> {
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

    #[test]
    fn typed_addresses_are_completed_and_odd_ones_refused() {
        for (typed, full) in [
            (" example.com/a?b=c ", "https://example.com/a?b=c"),
            ("HTTP://x", "HTTP://x"),
            ("me@example.com", "mailto:me@example.com"),
            ("example.com:8080/x", "https://example.com:8080/x"),
        ] {
            assert_eq!(web_address(typed).as_deref(), Some(full));
        }
        for bad in ["", "word", "two words.com", "javascript:alert(1.2)", "file:///c:/a.exe", "C:\\a.exe", "https://", "a.", "http://a\"b"] {
            assert_eq!(web_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn linked_words_and_bare_addresses_do_not_overlap() {
        let mut t = chars("https://a.b and here", 0);
        (9..11).chain(16..20).for_each(|i| t[i].l = link_to("https://c.d"));
        let found = links(&t);
        let c = || "https://c.d".to_string();
        assert_eq!(found, [(0, 9, "https://a".into()), (9, 11, c()), (16, 20, c())]);
    }
}
