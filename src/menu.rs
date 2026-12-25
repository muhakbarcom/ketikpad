//! Commands offered by the slash menu, the block menu and the page search.

use crate::model::Kind;
use crate::table::TableOp;

/// Keys on offer for opening the small window from any app.
pub const HOTKEYS: [&str; 4] = ["Ctrl+Alt+N", "Ctrl+Alt+Space", "Ctrl+Shift+Space", "Alt+Shift+N"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Turn(Kind),
    Duplicate,
    DeleteBlock,
    OpenPage(usize),
    TrashPage(usize),
    NewPage,
    Subpage(usize),
    OpenInTab(usize),
    /// Ask where this page should go.
    MovePage(usize),
    /// Move it there; `None` is the top level.
    MoveTo(Option<usize>),
    /// Make a page inside this one and link to it here.
    NewLinkedPage,
    /// Ask which page to link to.
    PickLink,
    LinkTo(usize),
    /// Ask for a picture file.
    PickPicture,
    OpenPicture,
    /// Ask for the words below a picture, or take them from the search box.
    AskAbout,
    SetAbout,
    OwnSize,
    Table(TableOp),
    /// Link the selected text to the address in the search box, or to nowhere.
    SetLink,
    Unlink,
    OpenLink,
    /// These count within the list of deleted pages.
    Deleted(usize),
    Restore(usize),
    /// Ask whether to delete it for good; `None` is everything in the trash.
    AskPurge(Option<usize>),
    Purge(Option<usize>),
    /// Switch between the small window and the full one.
    Small,
    OnTop,
    /// Ask which keys open the small window from any app.
    AskHotkey,
    /// Start with Windows, or no longer.
    Autostart,
    /// Counts within `HOTKEYS`; `None` turns it off.
    Hotkey(Option<usize>),
    Cancel,
}

#[derive(Clone, Debug)]
pub struct Item {
    /// Short text drawn in the icon tile.
    pub icon: &'static str,
    pub title: String,
    /// Right-aligned hint, usually the shortcut that does the same thing.
    pub hint: String,
    pub action: Action,
}

pub fn item(icon: &'static str, title: &str, hint: &str, action: Action) -> Item {
    Item { icon, title: title.into(), hint: hint.into(), action }
}

type Entry = (&'static str, &'static str, &'static str, Action, &'static str);

/// icon, title, shortcut, what it does, extra search words
const BLOCKS: [Entry; 16] = [
    ("Aa", "Text", "", Action::Turn(Kind::Text), "paragraph plain teks"),
    ("H1", "Heading 1", "#", Action::Turn(Kind::H1), "h1 title big judul"),
    ("H2", "Heading 2", "##", Action::Turn(Kind::H2), "h2 judul"),
    ("H3", "Heading 3", "###", Action::Turn(Kind::H3), "h3 judul"),
    ("\u{E8FD}", "Bulleted list", "-", Action::Turn(Kind::Bullet), "ul point daftar"),
    ("1.", "Numbered list", "1.", Action::Turn(Kind::Number), "ol daftar"),
    ("\u{E73A}", "To-do list", "[]", Action::Turn(Kind::Todo { done: false }), "task checkbox check tugas"),
    ("\u{E76C}", "Toggle list", ">", Action::Turn(Kind::Toggle { open: true }), "collapse fold"),
    ("❝", "Quote", "\"", Action::Turn(Kind::Quote), "blockquote kutipan"),
    ("💡", "Callout", "!", Action::Turn(Kind::Callout), "note info catatan"),
    ("\u{E943}", "Code", "```", Action::Turn(Kind::Code), "snippet kode"),
    ("—", "Divider", "---", Action::Turn(Kind::Divider), "line hr separator garis"),
    ("\u{E80A}", "Table", "", Action::Turn(Kind::Table), "grid spreadsheet rows columns tabel"),
    ("\u{EB9F}", "Image", "", Action::PickPicture, "picture photo gambar foto"),
    ("\u{E7C3}", "Page", "", Action::NewLinkedPage, "subpage new halaman subhalaman"),
    ("\u{E71B}", "Link to page", "", Action::PickLink, "existing tautan halaman"),
];

/// Block types matching what was typed after the slash, best match first.
pub fn blocks(query: &str) -> Vec<Item> {
    let q = query.trim().to_lowercase();
    let mut hits: Vec<(usize, &Entry)> = BLOCKS
        .iter()
        .filter_map(|e| {
            let title = e.1.to_lowercase();
            let squashed: String = title.chars().filter(|c| c.is_alphanumeric()).collect();
            let rank = if title.starts_with(&q) || squashed.starts_with(&q) {
                0
            } else if e.4.split(' ').chain(title.split([' ', '-'])).any(|w| w.starts_with(&q)) {
                1
            } else if title.contains(&q) {
                2
            } else {
                return None;
            };
            Some((rank, e))
        })
        .collect();
    hits.sort_by_key(|h| h.0);
    hits.into_iter().map(|(_, e)| item(e.0, e.1, e.2, e.3)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_search_finds_the_obvious_thing_first() {
        for (q, title) in
            [("h2", "Heading 2"), ("todo", "To-do list"), ("co", "Code"), ("num", "Numbered list"), ("judul", "Heading 1"), ("page", "Page"), ("link", "Link to page"), ("tab", "Table"), ("gambar", "Image")]
        {
            assert_eq!(blocks(q)[0].title, title, "{q}");
        }
        assert_eq!(blocks("").len(), 16);
        assert!(blocks("zzz").is_empty());
    }
}
