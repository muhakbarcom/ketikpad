//! Drives the whole app the way a person would, without a window.
//!
//! Set `SLASHPAD_SHOTS` to a folder to also get a bitmap of each painted step.
//! Nothing here touches the real clipboard.

use super::*;
use std::{fs, path::PathBuf};

const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false };
const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false };
const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, alt: false };
const NONE: Mods = Mods { ctrl: false, shift: false, alt: false };

struct Rig {
    app: App,
    dir: PathBuf,
    time: u32,
}

impl Rig {
    /// A fresh app with one empty page, caret in its first line.
    fn new(name: &str) -> Self {
        let mut rig = Self::welcome(name);
        rig.app.on_key(VK_N, CTRL);
        rig.app.on_key(VK_DOWN, NONE);
        rig.paint();
        rig
    }

    fn welcome(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("slash-pad-{name}-{}", std::process::id()));
        let store = Store::open(dir.clone()).unwrap();
        let mut app = App::new(HWND::default(), store, false).unwrap();
        app.view.resize(1500, 1050, 1.5);
        app.paint().unwrap();
        Self { app, dir, time: 0 }
    }

    fn paint(&mut self) {
        self.app.paint().unwrap();
    }

    fn typing(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => drop(self.app.on_key(VK_RETURN, NONE)),
                '\t' => drop(self.app.on_key(VK_TAB, NONE)),
                c => self.app.on_char(c),
            }
        }
        self.paint();
    }

    fn key(&mut self, key: VIRTUAL_KEY, m: Mods) {
        self.app.on_key(key, m);
        self.paint();
    }

    fn click(&mut self, (x, y): (f32, f32)) {
        self.time += 1000;
        self.app.on_mouse_move(x, y);
        self.paint();
        self.app.on_mouse_down(x, y, NONE, self.time);
        self.app.on_mouse_up();
        self.paint();
    }

    /// Moves the mouse over row `i` so its handle appears.
    fn hover(&mut self, i: usize) {
        let r = self.app.view.rows.iter().find(|r| r.i == i).unwrap();
        let at = (700.0, r.y + r.h / 2.0 - self.app.view.scroll);
        self.app.on_mouse_move(at.0, at.1);
        self.paint();
    }

    fn at(&self, hit: Hit) -> (f32, f32) {
        self.app.view.find_hit(hit).unwrap_or_else(|| panic!("{hit:?} is not on screen"))
    }

    fn rows(&self) -> Vec<(Kind, u8, String)> {
        self.app.ed.blocks[1..].iter().map(|b| (b.kind, b.indent, b.plain())).collect()
    }

    fn shot(&mut self, name: &str) {
        self.paint();
        let Ok(dir) = std::env::var("SLASHPAD_SHOTS") else { return };
        let (w, h, px) = self.app.view.canvas().pixels();
        let mut out = b"BM".to_vec();
        out.extend((54 + px.len() as u32).to_le_bytes());
        out.extend([0; 4]);
        for n in [54, 40, w as u32, (-h) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            out.extend(n.to_le_bytes());
        }
        out.extend(px);
        fs::write(PathBuf::from(dir).join(format!("{name}.bmp")), out).unwrap();
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn slash_menu_filters_and_applies() {
    let mut r = Rig::new("slash");
    r.typing("/");
    assert!(r.app.popup.is_some());
    r.shot("slash");
    r.typing("todo");
    r.key(VK_RETURN, NONE);
    r.typing("buy milk\n/");
    r.key(VK_ESCAPE, NONE);
    assert!(r.app.popup.is_none());
    let todo = Kind::Todo { done: false };
    assert_eq!(r.rows(), [(todo, 0, "buy milk".into()), (todo, 0, "/".into())]);
    r.typing("zzz and/or");
    assert!(r.app.popup.is_none(), "a slash inside a word is just a slash");
}

#[test]
fn slash_on_a_written_line_adds_a_block_below() {
    let mut r = Rig::new("slash-below");
    r.typing("hello /quote\nworld");
    assert_eq!(r.rows(), [(Kind::Text, 0, "hello ".into()), (Kind::Quote, 0, "world".into())]);
}

#[test]
fn everything_is_saved_and_found_again() {
    let mut r = Rig::new("save");
    r.typing("# Plan\nship **it** now");
    r.key(VK_HOME, CTRL);
    r.typing("Launch");
    assert!(r.app.dirty());
    assert!(r.app.save());
    let text = r.app.store.read(0).unwrap();
    assert_eq!(text, "# Launch\n\n# Plan\n\nship **it** now\n");

    r.key(VK_K, CTRL);
    r.typing("ship");
    r.shot("search");
    r.key(VK_RETURN, NONE);
    assert_eq!(r.app.title(), "Launch - SlashPad");

    r.key(VK_K, CTRL);
    r.typing("welcome");
    r.key(VK_RETURN, NONE);
    assert_eq!(r.app.title(), "Welcome to SlashPad - SlashPad");
}

#[test]
fn edits_by_another_program_are_never_lost() {
    let mut r = Rig::new("conflict");
    r.typing("mine");
    r.app.save();
    // Nothing unsaved here: take over the new version.
    r.app.store.write(0, "# T\n\ntheirs\n").unwrap();
    r.app.refresh_from_disk();
    assert_eq!(r.rows()[0].2, "theirs");
    // Unsaved text here as well: keep both.
    r.key(VK_END, CTRL);
    r.typing(" and mine");
    r.app.store.write(0, "# T\n\ntheirs again\n").unwrap();
    assert!(r.app.save());
    assert_eq!(r.app.store.pages.len(), 3);
    assert!(r.app.store.read(0).unwrap().contains("theirs again"));
    assert!(r.app.store.read(1).unwrap().contains("theirs and mine"));
}

#[test]
fn deleting_the_open_page_does_not_bring_it_back() {
    let mut r = Rig::new("trash");
    r.typing("gone");
    r.app.trash_page(0);
    assert!(r.app.save());
    assert_eq!((r.app.store.pages.len(), r.app.error.as_deref()), (1, None));
    r.app.trash_page(0);
    assert_eq!((r.app.store.pages.len(), r.app.title().as_str()), (1, "Untitled - SlashPad"));
    assert_eq!(fs::read_dir(r.dir.join("trash")).unwrap().count(), 2);
}

#[test]
fn mouse_checks_boxes_opens_menus_and_drags_blocks() {
    let mut r = Rig::new("mouse");
    r.typing("[] a\nb\nc");
    r.click(r.at(Hit::Flip(1)));
    assert_eq!(r.rows()[0].0, Kind::Todo { done: true });

    r.hover(3);
    let (x, y) = r.at(Hit::Handle(3));
    r.app.on_mouse_down(x, y, NONE, 9000);
    let top = r.app.view.rows[1].y - r.app.view.scroll;
    r.app.on_mouse_move(x + 40.0, top + 2.0);
    r.shot("drag");
    r.app.on_mouse_up();
    r.paint();
    assert_eq!(r.rows().iter().map(|b| b.2.as_str()).collect::<Vec<_>>(), ["c", "a", "b"]);

    r.hover(1);
    r.click(r.at(Hit::Handle(1)));
    r.shot("block-menu");
    r.click(r.at(Hit::PopupRow(0)));
    assert_eq!(r.rows().len(), 2);

    r.hover(1);
    r.click(r.at(Hit::Plus(1)));
    assert!(r.app.popup.is_some());
    r.typing("h1\nTitle");
    assert_eq!(r.rows()[1], (Kind::H1, 0, "Title".into()));
}

#[test]
fn clicking_lands_on_the_right_character() {
    let mut r = Rig::new("click");
    r.typing("hello 👩‍💻 world and quite a bit more text so that this line has to wrap around at least once or twice, really it does need to be long");
    for c in [0, 3, 6, 9, 14, 60, 110, 130] {
        let p = pos(1, c);
        let b = r.app.view.caret_rect(p);
        r.click((b.x + 0.5, b.y + b.h / 2.0 - r.app.view.scroll));
        assert_eq!(r.app.ed.caret, p);
    }
    // Home and End stay on the wrapped line.
    r.app.ed.move_to(pos(1, 60), false);
    let line = r.app.view.caret_rect(pos(1, 60)).y;
    for k in [VK_END, VK_HOME] {
        r.key(k, NONE);
        assert_eq!(r.app.view.caret_rect(r.app.ed.caret).y, line);
    }
    assert_eq!(r.app.ed.caret.c, 0);
}

#[test]
fn arrows_walk_through_every_line_and_back() {
    let mut r = Rig::new("arrows");
    r.typing("one two three\n---ab\n```x\ny\nz");
    let mut down = vec![];
    r.key(VK_HOME, CTRL);
    for _ in 0..8 {
        r.key(VK_DOWN, NONE);
        down.push(r.app.ed.caret);
    }
    assert_eq!(down[..6], [pos(1, 0), pos(2, 0), pos(3, 0), pos(4, 0), pos(4, 2), pos(4, 4)]);
    for _ in 0..8 {
        r.key(VK_UP, NONE);
    }
    assert_eq!(r.app.ed.caret, pos(0, 0));
}

#[test]
fn pasted_markdown_becomes_blocks_unless_plain() {
    let mut r = Rig::new("paste");
    r.app.paste_text("## Head\n- one\n- two\n", false);
    assert_eq!(r.rows().iter().map(|b| b.0).collect::<Vec<_>>(), [Kind::H2, Kind::Bullet, Kind::Bullet]);
    r.key(VK_Z, CTRL);
    r.app.paste_text("## Head\n- one", true);
    assert_eq!(r.rows()[1], (Kind::Text, 0, "- one".into()));
    r.key(VK_Z, CTRL);
    r.app.paste_text("a*b*c.txt", false);
    assert_eq!(r.rows()[0].2, "a*b*c.txt");
}

#[test]
fn shortcuts_style_and_convert() {
    let mut r = Rig::new("shortcuts");
    r.typing("abc");
    r.key(VK_A, CTRL);
    r.key(VK_B, CTRL);
    assert!(r.app.ed.block(1).text.iter().all(|c| c.s == BOLD));
    r.shot("toolbar");
    r.click(r.at(Hit::Style(ITALIC)));
    assert!(r.app.ed.block(1).text.iter().all(|c| c.s == BOLD | ITALIC));
    r.key(VK_2, CTRL_SHIFT);
    assert_eq!(r.rows()[0].0, Kind::H2);
    r.key(VK_RIGHT, NONE);
    r.key(VK_LEFT, SHIFT);
    assert_eq!(r.app.ed.selection(), Some((pos(1, 2), pos(1, 3))));
}

#[test]
fn a_long_page_scrolls_with_the_caret() {
    let mut r = Rig::new("long");
    let text: String = (0..2000).map(|i| format!("line {i}\n")).collect();
    r.app.paste_text(&text, false);
    r.app.after_edit();
    assert!(r.app.view.scroll > 10_000.0);
    let start = std::time::Instant::now();
    for _ in 0..20 {
        r.typing("x");
    }
    println!("{:?} per keystroke and paint on a 2000 line page", start.elapsed() / 20);
    r.key(VK_HOME, CTRL);
    assert_eq!(r.app.view.scroll, 0.0);
}

#[test]
fn window_buttons_act_on_release_and_the_header_drags() {
    let mut r = Rig::new("caption");
    r.click(r.at(Hit::Maximize));
    assert_eq!(r.app.request.take(), Some(Request::Maximize));
    let (x, y) = r.at(Hit::Close);
    r.app.on_mouse_down(x, y, NONE, 90_000);
    r.app.on_mouse_move(500.0, 400.0);
    r.app.on_mouse_up();
    assert_eq!(r.app.request, None, "sliding off the button cancels it");
    assert!(r.app.is_title_bar(650.0, 20.0) && r.app.is_title_bar(120.0, 20.0));
    assert!(!r.app.is_title_bar(x, y) && !r.app.is_title_bar(500.0, 300.0));
    r.app.on_mouse_move(x, y);
    r.shot("caption");
}

/// Proyek / Kebun / PANEN, with PANEN open.
fn nested(name: &str) -> Rig {
    let mut r = Rig::new(name);
    r.key(VK_UP, NONE);
    r.typing("Proyek");
    for title in ["Kebun", "PANEN"] {
        r.app.new_page(Some(r.app.page), false);
        r.typing(title);
    }
    r.app.save();
    r.paint();
    r
}

fn names(r: &Rig, pages: Vec<usize>) -> Vec<String> {
    pages.into_iter().map(|i| r.app.store.pages[i].title.clone()).collect()
}

#[test]
fn breadcrumb_leads_back_up_and_pages_can_move() {
    let mut r = nested("crumbs");
    assert_eq!(names(&r, r.app.store.path(r.app.page)), ["Proyek", "Kebun", "PANEN"]);
    r.shot("crumbs");
    r.click(r.at(Hit::Crumb(1)));
    assert_eq!(r.app.title(), "Kebun - SlashPad");

    // Collapse and expand in the side bar.
    let rows = r.app.store.tree().len();
    r.click(r.at(Hit::Page(2)));
    r.click(r.at(Hit::PageToggle(2)));
    assert_eq!(r.app.store.tree().len(), rows - 2);
    r.click(r.at(Hit::PageToggle(2)));

    // Move PANEN out to the top level, then into the welcome page.
    for (keys, path) in [("", vec!["PANEN"]), ("welcome", vec!["Welcome to SlashPad", "PANEN"])] {
        r.click(r.at(Hit::Page(0)));
        r.click(r.at(Hit::PageMenu(0)));
        r.shot("page-menu");
        r.click(r.at(Hit::PopupRow(2)));
        r.typing(keys);
        r.key(VK_RETURN, NONE);
        assert_eq!(names(&r, r.app.store.path(0)), path);
    }
    // A page cannot be offered itself or its own subpages as a home.
    r.app.open_search(Menu::Move(2));
    let offered: Vec<_> = r.app.popup.as_ref().unwrap().1.items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(offered, ["PANEN", "Welcome to SlashPad"]);
}

#[test]
fn subpages_are_linked_from_the_text() {
    let mut r = Rig::new("links");
    r.key(VK_UP, NONE);
    r.typing("Home\nfirst\n/page\n");
    assert_eq!(r.app.title(), "Untitled - SlashPad", "a new linked page opens at once");
    r.typing("Child");
    let child = r.app.store.pages[r.app.page].file.clone();
    r.key(VK_LEFT, Mods { ctrl: false, shift: false, alt: true });
    assert_eq!(r.app.title(), "Home - SlashPad");
    assert!(r.app.dirty(), "the link still has the page's old name");
    r.app.save();
    assert_eq!(r.app.store.read(r.app.page).unwrap(), format!("# Home\n\nfirst\n\n[Child]({child})\n\n<br>\n"));
    assert!(r.app.unlinked_children().is_empty());

    // A subpage made in the side bar shows below the text without touching the file.
    let home = r.app.page;
    r.app.new_page(Some(home), false);
    r.typing("Loose");
    r.click(r.at(Hit::Crumb(home + 1)));
    let loose = r.app.unlinked_children();
    assert_eq!((names(&r, loose.clone()), r.app.dirty()), (vec!["Loose".to_string()], false));
    r.key(VK_END, CTRL);
    r.typing("/link");
    r.shot("slash-link");
    r.key(VK_RETURN, NONE);
    r.shot("pick-link");
    r.typing("welcome\n");
    assert_eq!(r.rows().iter().filter(|b| b.0 == Kind::Page).count(), 2);
    r.shot("links");
    r.click(r.at(Hit::Child(loose[0])));
    assert_eq!(r.app.title(), "Loose - SlashPad");
    r.click(r.at(Hit::Back));

    // Click, middle click and Enter all follow a link.
    r.click(r.at(Hit::Link(2)));
    assert_eq!(r.app.title(), "Child - SlashPad");
    r.click(r.at(Hit::Back));
    r.app.ed.move_to(pos(3, 0), false);
    r.key(VK_RETURN, NONE);
    assert_eq!(r.app.title(), "Welcome to SlashPad - SlashPad");
    r.click(r.at(Hit::Back));
    let (x, y) = r.at(Hit::Link(2));
    r.app.on_middle_click(x, y);
    r.paint();
    assert_eq!((r.app.tabs.len(), r.app.title().as_str()), (2, "Child - SlashPad"));

    // Deleting the page leaves its name in the link.
    r.app.trash_page(r.app.page);
    r.paint();
    assert_eq!(r.app.title(), "Home - SlashPad");
    r.click(r.at(Hit::Link(2)));
    assert!(r.app.popup.is_some(), "it offers to bring the page back");
    r.key(VK_ESCAPE, NONE);
    assert_eq!(r.app.ed.block(2).link(), Some((child.as_str(), "Child")));
    r.shot("deleted-link");
}

#[test]
fn pages_are_dragged_into_place_in_the_side_bar() {
    let mut r = nested("side-drag");
    let tree = |r: &Rig| -> Vec<String> {
        r.app.store.tree().iter().map(|b| format!("{}{}", b.depth, r.app.store.pages[b.page].title)).collect()
    };
    let drag = |r: &mut Rig, from: &str, to: &str, down: f32| {
        let find = |r: &Rig, t: &str| r.at(Hit::Page(r.app.store.pages.iter().position(|p| p.title == t).unwrap()));
        let ((x, y), (_, ty)) = (find(r, from), find(r, to));
        r.app.on_mouse_down(x, y, NONE, 70_000);
        r.app.on_mouse_move(x + 8.0, ty + down);
        r.shot(&format!("side-drag-{down}"));
        r.app.on_mouse_up();
        r.paint();
    };
    assert_eq!(tree(&r), ["0Proyek", "1Kebun", "2PANEN", "0Welcome to SlashPad"]);
    drag(&mut r, "Welcome to SlashPad", "Proyek", 0.0);
    assert_eq!(tree(&r), ["0Proyek", "1Kebun", "2PANEN", "1Welcome to SlashPad"]);
    drag(&mut r, "Welcome to SlashPad", "Proyek", -12.0);
    assert_eq!(tree(&r), ["0Welcome to SlashPad", "0Proyek", "1Kebun", "2PANEN"]);
    drag(&mut r, "PANEN", "Proyek", 12.0);
    assert_eq!(tree(&r), ["0Welcome to SlashPad", "0Proyek", "1PANEN", "1Kebun"]);
    drag(&mut r, "Proyek", "Kebun", 0.0);
    assert_eq!(tree(&r).len(), 4, "a page cannot go into its own subpage");
    drag(&mut r, "PANEN", "Kebun", 200.0);
    assert_eq!(tree(&r), ["0Welcome to SlashPad", "0Proyek", "1Kebun", "0PANEN"]);
    // The open page is still the same one, and a plain click still opens.
    assert_eq!((r.app.title().as_str(), r.app.store.pages[r.app.page].title.as_str()), ("PANEN - SlashPad", "PANEN"));
    r.typing("!");
    r.app.save();
    let again = Store::open(r.dir.clone()).unwrap();
    assert_eq!(again.tree().iter().map(|b| again.pages[b.page].title.as_str()).collect::<Vec<_>>()[3], "PANEN!");
    r.click(r.at(Hit::Page(r.app.store.tree()[0].page)));
    assert_eq!(r.app.title(), "Welcome to SlashPad - SlashPad");
}

#[test]
fn narrow_windows_shorten_the_breadcrumb() {
    let mut r = nested("narrow");
    r.typing(" with quite a long title for such a small window");
    r.app.view.resize(840, 600, 1.5);
    r.shot("narrow");
    r.click(r.at(Hit::MoreCrumbs));
    r.click(r.at(Hit::PopupRow(0)));
    assert_eq!(r.app.title(), "Proyek - SlashPad");
}

#[test]
fn tabs_keep_their_place_and_undo_history() {
    let mut r = nested("tabs");
    r.key(VK_END, CTRL);
    r.typing("first");
    let caret = r.app.ed.caret;

    r.key(VK_T, CTRL);
    r.shot("new-tab");
    r.typing("welcome");
    r.key(VK_RETURN, NONE);
    assert_eq!((r.app.tabs.len(), r.app.tab, r.app.title().as_str()), (2, 1, "Welcome to SlashPad - SlashPad"));
    r.shot("tabs");
    r.key(VK_TAB, CTRL);
    assert_eq!((r.app.tab, r.app.ed.caret, r.rows()[0].2.as_str()), (0, caret, "first"));
    r.key(VK_Z, CTRL);
    assert_eq!(r.rows()[0].2, "", "undo still works after coming back");
    r.key(VK_Y, CTRL);

    // A file changed elsewhere wins over what the tab remembers.
    r.key(VK_2, CTRL);
    let i = r.app.store.index(&r.app.tabs[0].file).unwrap();
    r.app.store.write(i, "# PANEN\n\nchanged\n").unwrap();
    r.key(VK_1, CTRL);
    assert_eq!(r.rows()[0].2, "changed");

    // Middle click opens, the tab's own button closes, and everything is there after a restart.
    let (x, y) = r.at(Hit::Crumb(2));
    r.app.on_middle_click(x, y);
    r.paint();
    assert_eq!((r.app.tabs.len(), r.app.tab, r.app.title().as_str()), (3, 1, "Proyek - SlashPad"));
    let again = App::new(HWND::default(), Store::open(r.dir.clone()).unwrap(), false).unwrap();
    assert_eq!((again.tabs.len(), again.tab, again.title().as_str()), (3, 1, "Proyek - SlashPad"));
    r.click(r.at(Hit::CloseTab(1)));
    assert_eq!((r.app.tabs.len(), r.app.title().as_str()), (2, "Welcome to SlashPad - SlashPad"));
    r.click(r.at(Hit::Tab(0)));
    r.key(VK_W, CTRL);
    assert_eq!((r.app.tabs.len(), r.app.request), (1, None));
    r.key(VK_W, CTRL);
    assert_eq!(r.app.request, Some(Request::Close));
}

#[test]
fn a_tab_behind_closes_without_coming_to_the_front() {
    let mut r = nested("close-behind");
    r.app.open_in_new_tab(3);
    r.paint();
    let (x, y) = r.at(Hit::Tab(0));
    assert!(r.app.view.find_hit(Hit::CloseTab(0)).is_none());
    r.app.on_mouse_move(x, y);
    r.paint();
    r.click(r.at(Hit::CloseTab(0)));
    assert_eq!((r.app.tabs.len(), r.app.tab, r.app.title().as_str()), (1, 0, "Welcome to SlashPad - SlashPad"));
}

#[test]
fn back_and_forward_retrace_the_steps_of_each_tab() {
    const ALT: Mods = Mods { ctrl: false, shift: false, alt: true };
    let mut r = nested("history");
    r.key(VK_END, CTRL);
    r.typing("text");
    let caret = r.app.ed.caret;
    r.click(r.at(Hit::Crumb(1)));
    r.click(r.at(Hit::Crumb(2)));
    assert!(r.app.view.find_hit(Hit::Forward).is_none());
    r.click(r.at(Hit::Back));
    r.shot("history");
    assert_eq!(r.app.title(), "Kebun - SlashPad");
    r.key(VK_LEFT, ALT);
    assert_eq!((r.app.title().as_str(), r.app.ed.caret), ("PANEN - SlashPad", caret));
    r.key(VK_Z, CTRL);
    assert_eq!(r.rows()[0].2, "", "undo still works after coming back");

    // Another tab has its own history, and pages deleted since are skipped.
    r.app.open_in_new_tab(3);
    r.paint();
    assert!(r.app.view.find_hit(Hit::Back).is_none() && r.app.view.find_hit(Hit::Forward).is_none());
    r.key(VK_1, CTRL);
    r.app.on_side_button(false);
    r.app.on_side_button(false);
    assert_eq!(r.app.title(), "Proyek - SlashPad");
    r.app.trash_page(1);
    r.paint();
    assert!(r.app.view.find_hit(Hit::Back).is_some(), "the pages it was made from are still there");

    // Going somewhere new forgets the way forward.
    r.click(r.at(Hit::Back));
    assert!(r.app.view.find_hit(Hit::Forward).is_some());
    r.key(VK_N, CTRL);
    assert!(r.app.view.find_hit(Hit::Forward).is_none());
}

#[test]
fn tabs_can_be_dragged_into_another_order() {
    let mut r = nested("tab-drag");
    r.app.open_in_new_tab(1);
    r.app.open_in_new_tab(2);
    r.paint();
    let order = |r: &Rig| names(r, r.app.tabs.iter().map(|t| r.app.store.index(&t.file).unwrap()).collect());
    assert_eq!(order(&r), ["PANEN", "Kebun", "Proyek"]);
    let (x, y) = r.at(Hit::Tab(0));
    r.app.on_mouse_down(x, y, NONE, 50_000);
    r.app.on_mouse_move(x + 3.0, y);
    assert_eq!(order(&r), ["PANEN", "Kebun", "Proyek"], "a shaky click moves nothing");
    r.app.on_mouse_move(x + 170.0, y + 90.0);
    r.shot("tab-drag");
    assert_eq!((order(&r), r.app.tab), (vec!["Kebun".into(), "PANEN".into(), "Proyek".into()], 1));
    r.app.on_mouse_move(5000.0, y);
    r.paint();
    r.app.on_mouse_up();
    r.paint();
    assert_eq!((order(&r), r.app.title().as_str()), (vec!["Kebun".into(), "Proyek".into(), "PANEN".into()], "PANEN - SlashPad"));
    let again = App::new(HWND::default(), Store::open(r.dir.clone()).unwrap(), false).unwrap();
    assert_eq!((again.tabs[2].file.as_str(), again.tab), (r.app.tabs[2].file.as_str(), 2));
}

#[test]
fn dragging_past_the_edge_reaches_hidden_tabs() {
    let mut r = Rig::new("tab-drag-far");
    for i in 0..20 {
        r.app.open_in_new_tab(i % 2);
    }
    r.paint();
    let (x, y) = r.at(Hit::Tab(20));
    r.app.on_mouse_down(x, y, NONE, 50_000);
    for _ in 0..30 {
        r.app.on_mouse_move(150.0, y);
        r.paint();
        r.at(Hit::Tab(r.app.tab));
    }
    r.app.on_mouse_up();
    assert_eq!((r.app.tab, r.app.tabs.len()), (0, 21));
}

#[test]
fn many_tabs_always_show_the_front_one() {
    let mut r = Rig::new("many-tabs");
    for i in 0..30 {
        r.app.open_in_new_tab(i % 2);
        r.paint();
        r.at(Hit::Tab(r.app.tab));
        r.at(Hit::NewTab);
    }
    r.shot("many-tabs");
    r.key(VK_1, CTRL);
    r.at(Hit::Tab(0));
}

#[test]
fn deleting_a_page_takes_its_subpages_and_their_tabs() {
    let mut r = nested("trash-tree");
    r.app.open_in_new_tab(3);
    r.app.open_in_new_tab(1);
    r.typing("!");
    r.app.trash_page(2);
    r.paint();
    assert_eq!((r.app.store.pages.len(), r.app.tabs.len(), r.app.tab), (1, 1, 0));
    assert_eq!(r.app.title(), "Welcome to SlashPad - SlashPad");
    assert!(r.app.save());
    assert_eq!(fs::read_dir(r.dir.join("trash")).unwrap().count(), 3);
    assert_eq!((r.app.store.pages.len(), r.app.error.as_deref()), (1, None));
}

#[test]
fn gallery() {
    let mut r = Rig::welcome("gallery");
    r.hover(5);
    r.shot("welcome-light");
    r.key(VK_L, CTRL_SHIFT);
    r.shot("welcome-dark");

    r.key(VK_N, CTRL);
    r.shot("empty-dark");
    r.typing("Kitchen sink\n# Heading 1\nSome text with **bold**, *italic*, ~~gone~~, `code` and https://example.com here.\n");
    r.typing("## Heading 2\n1. first\n\tnested\n\tdeeper\n");
    r.key(VK_TAB, SHIFT);
    r.key(VK_TAB, SHIFT);
    r.typing("second\n\n- bullet\n\tinner\n\tinnermost\n\n\n\n\" A quote\n! Careful with this one\n> Toggle\ninside\n\n```fn main() {\n");
    r.typing("  println!(\"hi\");\n}");
    r.key(VK_RETURN, CTRL);
    r.typing("---end");
    r.shot("blocks-dark");
    r.key(VK_L, CTRL_SHIFT);
    r.app.view.scroll_by(-10_000.0);
    r.app.ed.select(pos(2, 5), pos(5, 3));
    r.shot("blocks-light");
}

#[test]
fn gallery_of_nested_pages() {
    let mut r = Rig::new("gallery-pages");
    r.key(VK_UP, NONE);
    r.typing("Projects\nEverything in progress, one page each.\n");
    let root = r.app.store.pages[r.app.page].file.clone();
    for (title, text) in [
        ("Ideas", "- Weekend hike\nPodcast about old maps"),
        ("Reading list", "[] The Rust Book\nDesigning Data-Intensive Applications"),
        ("Website relaunch", "Goal: a **faster** and *simpler* site by March.\n## This week\n[] Pick the photos\nWrite the about page\nTest on a slow phone\n\n! Launch day is **Thursday**\n/page\n"),
    ] {
        let i = r.app.store.index(&root).unwrap();
        r.app.new_page(Some(i), false);
        r.typing(&format!("{title}\n{text}"));
    }
    r.typing("Meeting notes");
    r.app.go(true);
    r.paint();
    r.click(r.at(Hit::Flip(4)));
    let find = |r: &Rig, t: &str| r.app.store.pages.iter().position(|p| p.title == t).unwrap();
    r.app.open_in_new_tab(find(&r, "Reading list"));
    r.app.open_in_new_tab(find(&r, "Ideas"));
    r.key(VK_1, CTRL);
    r.app.on_mouse_move(900.0, 660.0);
    r.app.caret_on = false;
    r.shot("pages-light");
    r.key(VK_L, CTRL_SHIFT);
    r.app.caret_on = false;
    r.shot("pages-dark");
}

/// The page's text as it is in the file.
fn on_disk(r: &mut Rig) -> String {
    assert!(r.app.save());
    r.app.store.read(r.app.page).unwrap()
}

fn found(r: &Rig) -> (usize, String) {
    let text = r.app.ed.selection().map(|(a, z)| r.app.ed.block(a.b).plain().chars().skip(a.c).take(z.c - a.c).collect());
    (r.app.found().len(), text.unwrap_or_default())
}

#[test]
fn words_become_links_and_stop_being_links() {
    let mut r = Rig::new("make-links");
    r.typing("Read the manual today");
    r.app.ed.select(pos(1, 9), pos(1, 15));
    r.paint();
    r.shot("link-toolbar");
    r.click(r.at(Hit::MakeLink));
    r.typing("nonsense");
    assert!(r.app.popup.as_ref().unwrap().1.items.is_empty());
    r.key(VK_BACK, CTRL);
    r.typing("example.com/guide");
    r.shot("link-box");
    r.key(VK_RETURN, NONE);
    r.typing("s");
    assert!(on_disk(&mut r).contains("Read the [manual](https://example.com/guide)s today"), "typing goes on after the link");

    // With the caret inside it, the same key opens the link's own menu.
    r.app.ed.move_to(pos(1, 12), false);
    r.typing("n");
    assert!(on_disk(&mut r).contains("[mannual]("));
    r.key(VK_K, CTRL);
    let titles = |r: &Rig| r.app.popup.as_ref().unwrap().1.items.iter().map(|i| i.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(&r), ["Open link", "Remove link"]);
    r.shot("link-menu");
    r.key(VK_DOWN, NONE);
    r.key(VK_RETURN, NONE);
    assert!(on_disk(&mut r).contains("Read the mannuals today"));
    r.key(VK_Z, CTRL);
    assert!(on_disk(&mut r).contains("[mannual]("));

    // Without anything selected it still finds pages.
    r.app.ed.move_to(pos(1, 2), false);
    r.key(VK_K, CTRL);
    assert!(r.app.popup.as_ref().is_some_and(|p| p.0 == Menu::Search { tab: false }));
}

#[test]
fn pasted_and_typed_addresses_make_links() {
    let mut r = Rig::new("links-paste");
    r.typing("see here");
    r.app.ed.select(pos(1, 4), pos(1, 8));
    r.app.paste_text("https://a.b/c\n", false);
    r.typing(" and [there](https://d.e) and [a](b)");
    r.app.paste_text(" or [this](https://f.g)", false);
    let line = "see [here](https://a.b/c) and [there](https://d.e) and [a](b) or [this](https://f.g)";
    assert_eq!(on_disk(&mut r).lines().last(), Some(line));
    // Over an address, or as plain text, it is just text.
    r.app.ed.select(pos(1, 0), pos(1, 3));
    r.app.paste_text("https://x.y", true);
    r.app.ed.select(pos(1, 0), pos(1, 11));
    r.app.paste_text("https://z.y", false);
    assert!(on_disk(&mut r).contains("\nhttps://z.y [here]"));
    r.app.on_mouse_move(0.0, 0.0);
    let row = r.app.view.rows.iter().find(|row| row.i == 1).unwrap();
    let y = row.y + row.h / 2.0 - r.app.view.scroll;
    let x = r.app.view.caret_rect(pos(1, 14)).x;
    r.app.on_mouse_move(x, y);
    r.shot("link-address");
}

#[test]
fn finding_steps_through_matches_and_around_the_ends() {
    let mut r = Rig::new("find");
    r.typing("One fish\n> Two\nhidden FISH\n");
    let toggle = 2;
    r.app.ed.flip(toggle);
    r.app.ed.move_to(pos(0, 0), false);
    r.typing("Fishing");
    r.app.ed.move_to(pos(1, 0), false);
    r.key(VK_F, CTRL);
    r.typing("fis");
    assert_eq!((found(&r), r.app.ed.caret), ((3, "fis".into()), pos(1, 7)));
    r.typing("h");
    r.shot("find");
    r.key(VK_RETURN, NONE);
    assert_eq!((found(&r), r.app.ed.caret.b), ((3, "FISH".into()), 3));
    assert!(visible(&r.app.ed.blocks).contains(&3), "the toggle around it opens");
    r.key(VK_F3, NONE);
    assert_eq!(r.app.ed.caret.b, 0);
    r.key(VK_F3, SHIFT);
    assert_eq!(r.app.ed.caret.b, 3);
    r.click(r.at(Hit::FindStep(true)));
    assert_eq!(r.app.ed.caret.b, 1);
    r.typing("zz");
    assert_eq!(found(&r), (0, String::new()));
    r.shot("find-none");
    r.key(VK_BACK, NONE);
    r.key(VK_BACK, NONE);
    assert_eq!(found(&r), (3, "fish".into()));

    // Clicking the page goes back to writing; Escape closes the bar.
    r.app.on_key(VK_ESCAPE, NONE);
    r.paint();
    assert!(r.app.find.is_none());
    assert_eq!(r.rows()[0].2, "One fish", "typing in the bar never reaches the page");
}

#[test]
fn replacing_one_or_all_is_one_step_to_undo() {
    let mut r = Rig::new("replace");
    r.typing("cat **cat** Cat\ncatcat");
    r.app.ed.move_to(pos(1, 0), false);
    r.key(VK_H, CTRL);
    r.typing("cat");
    r.key(VK_TAB, NONE);
    r.typing("horse");
    r.shot("replace");
    r.key(VK_RETURN, NONE);
    assert_eq!((r.rows()[0].2.as_str(), found(&r).0), ("horse cat Cat", 4));
    r.click(r.at(Hit::Replace(true)));
    assert_eq!((r.rows()[0].2.as_str(), r.rows()[1].2.as_str()), ("horse horse horse", "horsehorse"));
    assert_eq!(r.app.ed.caret, pos(2, 10));
    assert!(on_disk(&mut r).contains("horse **horse** horse"), "formatting stays");
    r.key(VK_Z, CTRL);
    assert_eq!(r.rows()[1].2, "catcat");
    // Text that contains what was searched for is not replaced again and again.
    r.key(VK_A, CTRL);
    r.typing("catcat");
    r.click(r.at(Hit::Replace(true)));
    assert_eq!(r.rows()[1].2, "catcatcatcat");
    r.app.view.resize(560 * 3 / 2, 700, 1.5);
    r.shot("replace-narrow");
}

#[test]
fn find_starts_from_the_selection_and_follows_the_page() {
    let mut r = Rig::new("find-selection");
    r.typing("alpha beta\n");
    for _ in 0..60 {
        r.typing("filler\n");
    }
    r.typing("beta");
    r.app.ed.select(pos(1, 6), pos(1, 10));
    r.key(VK_F, CTRL);
    assert_eq!(found(&r), (2, "beta".into()));
    r.key(VK_RETURN, NONE);
    let y = r.app.view.caret_rect(r.app.ed.caret).y - r.app.view.scroll;
    assert!(y > r.app.view.top() && y < r.app.view.size.1, "a match far away scrolls into view");
    r.shot("find-far");
    // A new page is for writing in, even with the bar still open.
    r.key(VK_N, CTRL);
    r.typing("beta");
    assert_eq!((r.app.title().as_str(), found(&r).0), ("beta - SlashPad", 1));
}

#[test]
fn deleted_pages_can_be_restored_or_removed_for_good() {
    let mut r = Rig::new("restore");
    r.key(VK_UP, NONE);
    r.typing("Garden\nplans /page\nTomatoes\nwater daily");
    r.app.go(true);
    let garden = r.app.page;
    r.app.trash_page(garden);
    r.paint();
    assert_eq!((r.app.store.pages.len(), r.app.error.as_deref()), (1, None));

    let titles = |r: &Rig| r.app.popup.as_ref().unwrap().1.items.iter().map(|i| (i.title.clone(), i.hint.clone())).collect::<Vec<_>>();
    r.click(r.at(Hit::Trash));
    assert_eq!(titles(&r)[0], ("Garden".into(), "today with 1 subpage".into()));
    assert_eq!(titles(&r).len(), 3);
    r.shot("trash");
    r.typing("water");
    assert_eq!(titles(&r), [("Tomatoes".into(), "water daily".into())]);
    r.key(VK_BACK, CTRL);
    r.key(VK_RETURN, NONE);
    r.shot("trash-page");
    r.key(VK_RETURN, NONE);
    assert_eq!((r.app.title().as_str(), r.app.store.pages.len()), ("Garden - SlashPad", 3));
    assert_eq!(r.app.store.subtree(r.app.page).len(), 2);

    // A link to a deleted page offers to bring it back.
    let tomatoes = r.app.store.pages.iter().position(|p| p.title == "Tomatoes").unwrap();
    r.app.trash_page(tomatoes);
    r.paint();
    let link = r.app.ed.blocks.iter().position(|b| b.kind == Kind::Page).unwrap();
    r.click(r.at(Hit::Link(link)));
    assert_eq!(titles(&r)[0].0, "Restore “Tomatoes”");
    r.key(VK_DOWN, NONE);
    r.key(VK_RETURN, NONE);
    r.shot("trash-forever");
    assert_eq!(titles(&r)[0].0, "Cancel", "the safe answer comes first");
    r.key(VK_RETURN, NONE);
    assert_eq!(r.app.store.trashed().len(), 1);

    r.click(r.at(Hit::Trash));
    r.key(VK_UP, NONE);
    r.key(VK_RETURN, NONE);
    r.key(VK_DOWN, NONE);
    r.key(VK_RETURN, NONE);
    assert!(r.app.store.trashed().is_empty() && titles(&r).is_empty());
    r.shot("trash-empty");
    r.key(VK_ESCAPE, NONE);
    r.click(r.at(Hit::Link(link)));
    assert!(r.app.popup.is_none() && r.app.error.is_some());
}

const NEWER: &str = "# Changelog\n\n## 99.0.0\n\n- **Tables**: type `/table` to add one.\n- Faster start.\n\n## 0.0.1\n\n- Old news.\n";

#[test]
fn a_new_version_is_announced_and_its_changes_shown() {
    let mut r = Rig::new("updates");
    assert!(!r.app.updates.pretend(Ok(NEWER)));
    r.paint();
    r.shot("update-side");
    // Knowing about it already, opening the panel asks nobody.
    r.click(r.at(Hit::Updates));
    let p = r.app.panel().unwrap();
    assert_eq!((p.title.as_str(), p.button), ("SlashPad 99.0.0 is available", Some("Update now")));
    let notes: Vec<String> = p.notes.iter().map(|b| b.plain()).collect();
    assert_eq!(notes, ["99.0.0", "Tables: type /table to add one.", "Faster start."]);
    r.shot("update-available");

    r.app.updates.state = State::Downloading(42);
    r.paint();
    r.shot("update-downloading");
    assert_eq!(r.app.panel().unwrap().button, None);
    r.app.updates.pretend_download(Err("The download was interrupted"));
    assert!(r.app.panel().unwrap().bad && r.app.panel().unwrap().button == Some("Try again"));
    r.paint();
    r.shot("update-failed");

    // Nothing typed or clicked here reaches the page.
    r.typing("x");
    r.click(r.at(Hit::AutoCheck));
    assert_eq!((r.app.store.get("updates"), r.app.panel().unwrap().auto), (Some("off"), false));
    r.click(r.at(Hit::AutoCheck));
    r.key(VK_ESCAPE, NONE);
    assert!(r.app.panel.is_none() && r.rows()[0].2.is_empty());
}

#[test]
fn checks_nobody_asked_for_stay_quiet() {
    let mut r = Rig::new("updates-quiet");
    r.app.updates.state = State::Checking;
    assert!(r.app.updates.pretend(Ok(update::CHANGELOG)));
    assert_eq!((r.app.updates.state.clone(), r.app.updates.found()), (State::Latest, None));
    r.app.store.set("checked", update::now());
    r.app.check_daily();
    assert_eq!(r.app.updates.state, State::Latest, "one check a day is enough");
    r.app.store.set("checked", 5);
    r.app.store.set("updates", "off");
    r.app.check_daily();
    assert_eq!(r.app.updates.state, State::Latest, "and none when turned off");
}

#[test]
fn updating_saves_swaps_the_exe_and_greets_afterwards() {
    let mut r = Rig::new("updates-install");
    let exe = r.dir.join("SlashPad.exe");
    fs::write(&exe, "running").unwrap();
    r.app.updates.exe = exe.clone();
    r.app.updates.pretend(Ok(NEWER));
    r.typing("not saved yet");
    // Without the file the old exe stays and the app keeps running.
    r.app.updates.state = State::Ready;
    r.app.updates_changed();
    assert!(matches!(r.app.updates.state, State::Failed(_)) && !r.app.restart);
    assert_eq!(fs::read_to_string(&exe).unwrap(), "running");

    fs::write(r.dir.join("SlashPad.exe.new"), "new").unwrap();
    r.app.updates.state = State::Ready;
    r.app.updates_changed();
    assert!(r.app.restart && r.app.request == Some(Request::Close) && !r.app.dirty());
    assert_eq!(fs::read_to_string(&exe).unwrap(), "new");

    // The next start shows what is new, once, and only if it really is that version.
    assert_eq!(r.app.store.get("updated"), Some("99.0.0"));
    let start = |r: &Rig| App::new(HWND::default(), Store::open(r.dir.clone()).unwrap(), false).unwrap();
    assert!(start(&r).panel.is_none());
    r.app.store.set("updated", "");
    r.app.store.set("updated", update::VERSION);
    r.app = start(&r);
    r.app.view.resize(1500, 1050, 1.5);
    assert_eq!((r.app.updates.state.clone(), r.app.panel), (State::Updated, Some(0.0)));
    r.paint();
    r.shot("update-done");
    r.app.toggle_theme();
    r.app.view.resize(560 * 3 / 2, 360 * 3 / 2, 1.5);
    r.paint();
    r.app.on_wheel(300.0, -2.0);
    assert!(r.app.panel > Some(50.0), "a small window can be scrolled");
    r.shot("update-small");
    assert!(start(&r).panel.is_none());
}

/// Writes a small landscape as a bitmap file.
fn landscape(path: &std::path::Path, w: i32, h: i32) {
    let mut out = b"BM".to_vec();
    out.extend((54 + w as u32 * h as u32 * 4).to_le_bytes());
    out.extend([0; 4]);
    for n in [54, 40, w as u32, (-h) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        out.extend(n.to_le_bytes());
    }
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let hill = |at: f32, tall: f32, f: f32| v > at - tall * (u * f + at * 9.0).sin();
            let sun = (u - 0.74).hypot((v - 0.32) * h as f32 / w as f32) < 0.06;
            let [r, g, b] = if hill(0.86, 0.05, 5.0) {
                [46, 74, 82]
            } else if hill(0.7, 0.09, 7.0) {
                [84, 120, 122]
            } else if hill(0.56, 0.1, 4.0) {
                [146, 172, 160]
            } else if sun {
                [255, 246, 214]
            } else {
                [(250.0 - 20.0 * v) as u8, (200.0 + 30.0 * v) as u8, (160.0 + 50.0 * v) as u8]
            };
            out.extend([b, g, r, 255]);
        }
    }
    fs::write(path, out).unwrap();
}

#[test]
fn tables_are_made_filled_and_reshaped() {
    let mut r = Rig::new("table");
    r.typing("/table\nName\tRole\tCity\tAyu\tDesign\tBandung\tBudi\t");
    assert_eq!(r.rows()[0], (Kind::Table, 0, "Name\tRole\tCity\nAyu\tDesign\tBandung\nBudi\t\t".into()));
    // Up and down stay in the column, and leave the table at its ends.
    r.typing("Rust");
    r.key(VK_UP, NONE);
    r.typing("!");
    assert!(r.rows()[0].2.contains("Desi!gn\t"), "{:?}", r.rows()[0]);
    for _ in 0..2 {
        r.key(VK_DOWN, NONE);
    }
    assert_eq!(r.app.ed.caret, pos(2, 0));
    r.key(VK_UP, NONE);
    assert_eq!(r.app.ed.cell(r.app.ed.caret).unwrap().row, 2);
    r.key(VK_END, NONE);
    r.hover(1);
    r.shot("table");
    r.click(r.at(Hit::AddColumn(1)));
    r.typing("Since");
    r.hover(1);
    r.click(r.at(Hit::AddRow(1)));
    r.typing("Citra");
    assert_eq!(r.rows()[0].2, "Name\tRole\tCity\tSince\nAyu\tDesi!gn\tBandung\t\nBudi\tRust\t\t\nCitra\t\t\t");
    r.hover(1);
    r.click(r.at(Hit::Handle(1)));
    r.shot("table-menu");
    let items = &r.app.popup.as_ref().unwrap().1.items;
    let row = items.iter().position(|i| i.title == "Delete row").unwrap();
    r.app.popup_run(row);
    assert!(!on_disk(&mut r).contains("Citra"));
    r.typing("\n");
    assert_eq!(r.app.ed.caret, pos(2, 0));
    r.key(VK_Z, CTRL);
    assert!(on_disk(&mut r).contains("| Citra |  |  |  |\n"));
    // Clicking lands in the cell under the mouse, and a double click stays inside it.
    let (area, scroll) = (r.app.view.caret_rect(pos(1, 1)), r.app.view.scroll);
    let at = (area.x, area.y - scroll + 5.0);
    r.click(at);
    r.app.on_mouse_down(at.0, at.1, NONE, r.time + 100);
    r.app.on_mouse_up();
    assert_eq!(r.app.ed.selection(), Some((pos(1, 0), pos(1, 4))));
}

#[test]
fn spreadsheet_cells_become_a_table() {
    let mut r = Rig::new("sheet");
    r.app.paste_text("Item\tPrice\nTea\t3\n", false);
    assert_eq!((r.rows()[0].0, r.rows()[0].2.as_str()), (Kind::Table, "Item\tPrice\nTea\t3"));
    r.app.ed.move_to(pos(1, 15), false);
    r.app.paste_text("12\t13\n14\t15\n", false);
    assert_eq!(r.rows()[0].2, "Item\tPrice\t\nTea\t12\t13\n\t14\t15");
    r.key(VK_A, CTRL);
    r.app.paste_text("one\ntwo", true);
    r.paint();
}

#[test]
fn wide_tables_and_long_words_stay_on_the_page() {
    let mut r = Rig::new("wide-table");
    let long = "A sentence that is long enough to need more than one line in its cell";
    r.app.paste_text(&format!("# x\n\n| One | {long} | Three | {long} |\n| - | :-: | --: | - |\n| {} | b | 12.50 | **d** `e` |\n\nend", "w".repeat(80)), false);
    r.shot("wide-table");
    let i = r.app.ed.blocks.iter().position(|b| b.kind == Kind::Table).unwrap();
    // Every line of every cell can be walked through, down and up again.
    r.app.ed.move_to(pos(i, 0), false);
    let mut steps = 0;
    while r.app.ed.caret.b == i {
        r.key(VK_DOWN, NONE);
        steps += 1;
        assert!(steps < 50);
    }
    assert!(steps > 4, "{steps}");
    r.app.view.resize(900, 700, 1.5);
    r.shot("narrow-table");
}

#[test]
fn pictures_are_kept_shown_resized_and_described() {
    let mut r = Rig::new("picture");
    let from = r.dir.join("from.bmp");
    landscape(&from, 1200, 675);
    r.typing("before");
    r.app.add_files(&[from.clone(), r.dir.join("settings.txt")]);
    assert!(r.app.error.as_ref().unwrap().contains("settings.txt"), "{:?}", r.app.error);
    r.app.error = None;
    let file = r.app.ed.block(2).image().unwrap().0.to_string();
    assert!(r.dir.join(&file).exists());
    r.paint();
    r.typing("after");
    let area = r.app.view.picture_area(2).unwrap();
    assert!((area.h - area.w * 675.0 / 1200.0).abs() < 0.1);
    // Drag the right edge inwards.
    let (x, y) = r.at(Hit::Resize(2));
    r.app.on_mouse_move(x, y);
    r.app.on_mouse_down(x, y, NONE, 90_000);
    for step in 1..=20 {
        r.app.on_mouse_move(x - step as f32 * 10.0, y);
        r.paint();
    }
    r.app.on_mouse_up();
    assert_eq!(r.app.ed.block(2).image().unwrap().1, (area.w - 200.0).round() as u32);
    r.hover(2);
    r.click(r.at(Hit::Handle(2)));
    let ask = r.app.popup.as_ref().unwrap().1.items.iter().position(|i| i.action == Action::AskAbout).unwrap();
    r.app.popup_run(ask);
    r.typing("Hills | at dusk\n");
    r.shot("picture");
    let text = on_disk(&mut r);
    assert!(text.contains(&format!("\n![Hills | at dusk|{}]({file})\n", (area.w - 200.0).round())), "{text}");
    // Selected and deleted like a line, and back again.
    r.click(r.at(Hit::Picture(2)));
    r.key(VK_DELETE, NONE);
    assert_eq!(r.rows().len(), 3);
    assert!(r.app.ed.blocks.iter().all(|b| b.kind != Kind::Image));
    r.key(VK_Z, CTRL);
    assert_eq!(r.app.ed.block(2).kind, Kind::Image);
    fs::remove_file(r.dir.join(&file)).unwrap();
    r.app.view.folder = r.dir.join("elsewhere");
    r.app.ed.set_about(2, "");
    r.app.view.set_dark(true);
    r.app.refresh_from_disk();
    r.shot("picture-dark");
}

#[test]
fn pictures_go_when_no_page_shows_them() {
    let mut r = Rig::new("picture-purge");
    let from = r.dir.join("from.bmp");
    landscape(&from, 40, 30);
    r.app.add_files(&[from.clone(), from]);
    let files: Vec<String> = r.app.ed.blocks.iter().filter_map(|b| b.image()).map(|i| i.0.to_string()).collect();
    assert_eq!(files.len(), 2);
    assert!(r.app.save());
    // Another page shows the second one too.
    r.key(VK_N, CTRL);
    r.key(VK_DOWN, NONE);
    r.app.ed.insert_picture(&files[1]);
    assert!(r.app.save());
    r.app.trash_page(1);
    r.app.open_search(Menu::Trash);
    assert!(r.dir.join(&files[0]).exists());
    r.app.purge(None);
    assert_eq!((r.dir.join(&files[0]).exists(), r.dir.join(&files[1]).exists()), (false, true));
}

/// Rests the mouse somewhere and returns what the tooltip says.
fn tip_at(r: &mut Rig, (x, y): (f32, f32)) -> Option<&'static str> {
    r.app.on_mouse_leave();
    r.app.on_mouse_move(x, y);
    r.paint();
    for _ in 0..3 {
        if std::mem::take(&mut r.app.tip_wait) {
            r.app.show_tip();
        }
        r.paint();
    }
    r.app.view.said
}

#[test]
fn every_icon_says_what_it_does() {
    let mut r = Rig::new("tips");
    r.typing("some words");
    let (x, y) = r.at(Hit::Trash);
    r.app.on_mouse_move(x, y);
    r.paint();
    assert_eq!(r.app.view.said, None, "not before the mouse has rested");
    let all = [
        (Hit::Trash, "Trash"),
        (Hit::Quick, "Quick notes"),
        (Hit::Folder, "Open the folder with your pages"),
        (Hit::Theme, "Dark mode"),
        (Hit::Updates, "Check for updates"),
        (Hit::Sidebar, "Hide side bar"),
        (Hit::NewTab, "New tab"),
        (Hit::Minimize, "Minimize"),
        (Hit::Close, "Close"),
    ];
    for (hit, text) in all {
        let at = r.at(hit);
        assert_eq!(tip_at(&mut r, at), Some(text), "{hit:?}");
    }
    r.shot("tip-close");
    let at = r.at(Hit::Folder);
    tip_at(&mut r, at);
    r.shot("tip-folder");
    r.key(VK_SHIFT, NONE);
    assert_eq!(r.app.view.said, None, "a key puts it away");
    r.hover(1);
    for hit in [Hit::Plus(1), Hit::Handle(1)] {
        let at = r.at(hit);
        assert!(tip_at(&mut r, at).is_some(), "{hit:?}");
    }
    let i = r.app.page;
    let row = r.at(Hit::Page(i));
    tip_at(&mut r, row);
    for hit in [Hit::Subpage(i), Hit::PageMenu(i)] {
        let at = r.at(hit);
        assert!(tip_at(&mut r, at).is_some(), "{hit:?}");
        r.app.on_mouse_move(row.0, row.1);
        r.paint();
    }
    r.key(VK_A, CTRL);
    for hit in [Hit::Style(BOLD), Hit::Style(ITALIC), Hit::Style(UNDERLINE), Hit::Style(STRIKE), Hit::Style(CODE), Hit::MakeLink] {
        let at = r.at(hit);
        assert!(tip_at(&mut r, at).is_some(), "{hit:?}");
    }
    r.shot("tip-toolbar");
    r.key(VK_F, CTRL);
    for hit in [Hit::FindStep(true), Hit::FindStep(false), Hit::FindMore, Hit::FindClose] {
        let at = r.at(hit);
        assert!(tip_at(&mut r, at).is_some(), "{hit:?}");
    }
}

#[test]
fn gallery_of_tables_and_pictures() {
    let mut r = Rig::welcome("gallery-table");
    r.key(VK_N, CTRL);
    r.typing("Weekend trip");
    r.key(VK_DOWN, NONE);
    let from = r.dir.join("from.bmp");
    landscape(&from, 1500, 560);
    r.app.add_files(&[from]);
    r.typing("Three days in the hills, by train.");
    r.app.ed.set_about(1, "The view from the hut");
    let table = "\n\n| Day | Plan | Cost |\n| --- | --- | ---: |\n| Friday | Train at **17:40**, dinner near the station | 45 |\n| Saturday | Hike to the lake, [map](https://example.com/map) | 20 |\n| Sunday | Market, then home | 35 |\n";
    let blocks = markdown::from_page(&format!("# x{table}")).into_iter().skip(1).map(|b| (*b).clone()).collect();
    r.typing("\n");
    r.app.ed.paste(blocks);
    r.app.on_mouse_leave();
    r.shot("table-light");
    r.key(VK_L, CTRL_SHIFT);
    r.shot("table-dark");
}

fn daily_pages(r: &Rig) -> Vec<(String, Option<String>)> {
    let s = &r.app.store;
    let named = |i: usize| s.pages[i].title.clone();
    (0..s.pages.len()).filter(|&i| s.pages[i].file.contains("-daily-")).map(|i| (named(i), s.parent(i).map(named))).collect()
}

#[test]
fn today_has_one_page() {
    let mut r = Rig::new("today");
    r.typing("before");
    let old = r.app.store.pages[r.app.page].file.clone();
    r.click(r.at(Hit::Today));
    assert_eq!(daily_pages(&r), [(date().1, Some("Daily notes".into()))]);
    r.typing("first");
    r.key(VK_J, CTRL);
    r.typing("second");
    r.shot("today");
    assert_eq!(r.rows().iter().map(|r| r.2.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    // Renaming it does not make a second one.
    r.key(VK_HOME, CTRL);
    r.typing("My day ");
    r.key(VK_LEFT, Mods { alt: true, ..NONE });
    assert_eq!(r.app.store.pages[r.app.page].file, old);
    assert_eq!(r.rows()[0].2, "before");
    r.key(VK_J, CTRL);
    assert_eq!(daily_pages(&r).len(), 1);
    assert!(r.app.title().starts_with("My day "));
    // One in the trash is not used again.
    r.app.trash_page(r.app.page);
    r.key(VK_J, CTRL);
    assert_eq!(daily_pages(&r), [(date().1, Some("Daily notes".into()))]);
}

#[test]
fn small_window_writes_to_today_and_returns() {
    let mut r = Rig::new("small");
    r.typing("work in progress");
    let front = r.app.store.pages[r.app.page].file.clone();
    r.key(VK_M, CTRL);
    assert_eq!(r.app.request.take(), Some(Request::Small));
    r.app.enter_small();
    r.app.view.resize(630, 690, 1.5);
    r.paint();
    r.typing("[] call the bank\nbuy milk");
    r.shot("small");
    assert_eq!(r.app.tabs.len(), 2);
    assert!(r.app.on_top());
    r.click(r.at(Hit::Pin));
    assert!(!r.app.on_top());
    r.click(r.at(Hit::Pin));
    for (hit, text) in [(Hit::Pin, "Stop keeping on top"), (Hit::Expand, "Open the full window"), (Hit::Close, "Put away")] {
        let at = r.at(hit);
        assert_eq!(tip_at(&mut r, at), Some(text));
    }
    let (x, y) = (100.0, 10.0);
    assert!(r.app.is_title_bar(x, y) && !r.app.is_title_bar(x, 60.0));
    r.key(VK_OEM_5, CTRL);
    assert_eq!(r.app.view.find_hit(Hit::Trash), None, "no side bar here");
    r.click(r.at(Hit::Expand));
    assert_eq!(r.app.request.take(), Some(Request::Expand));
    r.key(VK_ESCAPE, NONE);
    assert_eq!(r.app.request.take(), Some(Request::Close));
    assert!(r.app.leave_small(false));
    r.app.view.resize(1500, 1050, 1.5);
    r.paint();
    assert_eq!((r.app.tabs.len(), &r.app.store.pages[r.app.page].file), (1, &front));
    assert_eq!(r.rows()[0].2, "work in progress");
    assert!(!r.app.on_top());
    // Coming back adds below what is there.
    r.app.enter_small();
    r.typing("again");
    assert_eq!(r.rows().iter().map(|r| r.2.as_str()).collect::<Vec<_>>(), ["call the bank", "buy milk", "again"]);
    assert!(r.app.leave_small(true));
    r.paint();
    assert_eq!((r.app.tabs.len(), r.rows().len()), (2, 3), "the full window keeps the page");
}

#[test]
fn quick_menu_changes_the_settings() {
    let mut r = Rig::new("quick");
    r.click(r.at(Hit::Quick));
    r.shot("quick-menu");
    r.click(r.at(Hit::PopupRow(1)));
    r.shot("quick-keys");
    assert_eq!(r.app.hotkey(), None);
    r.click(r.at(Hit::PopupRow(1)));
    assert_eq!(r.app.hotkey(), Some(0));
    r.click(r.at(Hit::Quick));
    assert_eq!(r.app.view.find_hit(Hit::PopupRow(3)), None, "only offered where it can work");
    r.key(VK_ESCAPE, NONE);
    r.app.autostart = Some(false);
    r.click(r.at(Hit::Quick));
    r.shot("quick-start");
    r.click(r.at(Hit::PopupRow(2)));
    assert_eq!(r.app.request.take(), Some(Request::Autostart));
    r.app.hotkey_taken(1, Some(0));
    assert_eq!(r.app.hotkey(), Some(0), "keeps the keys that worked");
    r.app.hotkey_taken(0, None);
    assert_eq!(r.app.hotkey(), None);
    r.click(r.at(Hit::Quick));
    r.click(r.at(Hit::PopupRow(2)));
    assert!(r.app.on_top());
}
