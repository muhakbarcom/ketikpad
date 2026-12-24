//! Application state and input handling, independent of the window itself.

use crate::clipboard;
use crate::editor::{pos, Editor, Pos};
use crate::markdown;
use crate::menu::{self, item, Action, Item};
use crate::model::*;
use crate::store::Store;
use crate::view::{page_name, Hit, Part, Popup, Scene, SideDrop, View, HEADER_H, POPUP_ROWS, SIDEBAR_W, TABS_H};
use std::rc::Rc;
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::HWND,
        UI::{Input::KeyboardAndMouse::*, Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// What the open popup is for.
#[derive(Clone, Copy, PartialEq)]
enum Menu {
    /// Opened by the slash at this position.
    Slash(Pos),
    Block(usize),
    Page,
    /// Pick a page to open, in a new tab or in this one.
    Search { tab: bool },
    /// Pick a new home for this page.
    Move(usize),
    /// Pick a page to link to at the caret.
    Link,
}

/// A page as it was left, with its undo history: editor, file contents, scroll position.
type Kept = (Editor, String, f32);

/// How many pages back a tab remembers.
const HISTORY: usize = 50;

/// An open page. The one in front lives in `App` itself.
#[derive(Default)]
struct Tab {
    file: String,
    kept: Option<Kept>,
    /// Pages visited before and after this one, the nearest last.
    back: Vec<(String, Kept)>,
    forward: Vec<(String, Kept)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    Text,
    /// Pressed on a window button; it acts on release, if still over it.
    Button(Hit),
    /// Pressed on the front tab, this far from its left edge; `x` is set once it has really moved.
    Tab { from: f32, grab: f32, x: Option<f32> },
    /// Pressed on a page in the side bar; it opens on release unless it has really `moved`.
    Page { i: usize, from: (f32, f32), moved: bool, drop: Option<SideDrop> },
    /// Pressed on a block's handle; `gap` is set once it has really moved.
    Block { i: usize, from: (f32, f32), gap: Option<usize> },
}

/// Something only the window itself can do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Minimize,
    Maximize,
    Close,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Cursor {
    Arrow,
    Hand,
    Text,
}

pub struct App {
    hwnd: HWND,
    pub store: Store,
    page: usize,
    /// Never empty; the one at `tab` always holds the page at `page`.
    tabs: Vec<Tab>,
    tab: usize,
    pub ed: Editor,
    pub view: View,
    popup: Option<(Menu, Popup)>,
    drag: Drag,
    mouse: Option<(f32, f32)>,
    clicks: (u32, f32, f32, u32),
    /// Horizontal target while moving up and down through lines of different length.
    goal_x: Option<f32>,
    pub caret_on: bool,
    pub focused: bool,
    pub maximized: bool,
    pub request: Option<Request>,
    sidebar: bool,
    side_scroll: f32,
    error: Option<String>,
    saved_revision: u64,
    /// The page's file as we last read or wrote it, to notice edits by other programs.
    disk: String,
    /// What we last copied, so pasting it back keeps block types and styles.
    copied: Option<(String, Vec<Block>)>,
    system_dark: bool,
}

impl App {
    pub fn new(hwnd: HWND, store: Store, system_dark: bool) -> Result<Self> {
        let dark = store.get("theme").map_or(system_dark, |t| t == "dark");
        let page = store.get("page").and_then(|f| store.index(f)).unwrap_or(0);
        let files = store.get("tabs").unwrap_or_default().split('|').filter(|f| store.index(f).is_some());
        let mut tabs: Vec<Tab> = files.map(|f| Tab { file: f.into(), ..Default::default() }).collect();
        if tabs.is_empty() {
            tabs.push(Tab::default());
        }
        let tab = store.get("tab").and_then(|t| t.parse().ok()).unwrap_or(0).min(tabs.len() - 1);
        let mut app = Self {
            hwnd,
            page,
            tabs,
            tab,
            sidebar: store.get("sidebar") != Some("off"),
            store,
            ed: Editor::new(Vec::new()),
            view: View::new(dark)?,
            popup: None,
            drag: Drag::None,
            mouse: None,
            clicks: (0, 0.0, 0.0, 0),
            goal_x: None,
            caret_on: true,
            focused: true,
            maximized: false,
            request: None,
            side_scroll: 0.0,
            error: None,
            saved_revision: 0,
            disk: String::new(),
            copied: None,
            system_dark,
        };
        // Fall back to any other readable page, so one damaged file cannot lock the app.
        if !app.load(page) && !(0..app.store.pages.len()).any(|i| app.load(i)) {
            app.new_page(None, false);
        }
        Ok(app)
    }

    // ------------------------------------------------------------ pages

    fn load(&mut self, i: usize) -> bool {
        match self.store.read(i) {
            Ok(text) => {
                self.show(i, text, None);
                true
            }
            Err(e) => {
                self.error = Some(format!("Could not open the page: {e}"));
                false
            }
        }
    }

    /// Puts a page in the front tab. `kept` is used only if the file has not changed since.
    fn show(&mut self, i: usize, text: String, kept: Option<Kept>) {
        (self.ed, self.view.scroll) = match kept {
            Some((ed, disk, scroll)) if disk == text => (ed, scroll),
            _ => {
                let mut ed = Editor::new(markdown::from_page(&text));
                ed.move_to(pos(0, ed.len(0)), false);
                (ed, 0.0)
            }
        };
        self.saved_revision = self.ed.revision;
        self.disk = text;
        self.page = i;
        self.error = None;
        self.popup = None;
        self.goal_x = None;
        let file = self.store.pages[i].file.clone();
        self.tabs[self.tab].file = file.clone();
        self.store.set("page", file);
        self.store.reveal(i);
        self.remember_tabs();
        // Links carry the page's name into the file; write it again once it is out of date.
        let named = self.with_link_names();
        if named != self.ed.blocks && markdown::to_page(&named) != self.disk {
            self.saved_revision = self.ed.revision.wrapping_sub(1);
        }
    }

    /// The document with the current name in every link to a page.
    fn with_link_names(&self) -> Blocks {
        let mut blocks = self.ed.blocks.clone();
        for b in &mut blocks {
            let Some((file, title)) = b.link() else { continue };
            let Some(i) = self.store.index(file) else { continue };
            // A page can link to itself, whose name may have just been typed.
            let live = if i == self.page { self.ed.block(0).plain() } else { self.store.pages[i].title.clone() };
            let name = page_name(live.trim());
            if name != title {
                *b = Rc::new(Block::page_link(b.indent, file, name));
            }
        }
        blocks
    }

    fn remember_tabs(&mut self) {
        let files: Vec<&str> = self.tabs.iter().map(|t| t.file.as_str()).collect();
        self.store.set("tabs", files.join("|"));
        self.store.set("tab", self.tab);
    }

    /// Saves the open page. Saving can add a page, so this returns where page `i` is now.
    fn save_and_find(&mut self, i: usize) -> Option<usize> {
        let file = self.store.pages[i].file.clone();
        if self.save() { self.store.index(&file) } else { None }
    }

    /// Sets the front page aside, to come back to it exactly as it is. It must be saved.
    fn keep_front(&mut self) {
        self.tabs[self.tab].kept = Some(self.take_front());
    }

    fn take_front(&mut self) -> Kept {
        let ed = std::mem::replace(&mut self.ed, Editor::new(Vec::new()));
        (ed, std::mem::take(&mut self.disk), self.view.scroll)
    }

    /// Goes to a page in the front tab, leaving the current one a step back. It must be saved.
    fn visit(&mut self, i: usize) {
        match self.store.read(i) {
            Ok(text) => {
                let left = self.take_front();
                let tab = &mut self.tabs[self.tab];
                tab.back.push((tab.file.clone(), left));
                if tab.back.len() > HISTORY {
                    tab.back.remove(0);
                }
                tab.forward.clear();
                self.show(i, text, None);
            }
            Err(e) => self.error = Some(format!("Could not open the page: {e}")),
        }
    }

    /// Whether there is anywhere to go; pages deleted since do not count.
    fn can_go(&self, back: bool) -> bool {
        let tab = &self.tabs[self.tab];
        let steps = if back { &tab.back } else { &tab.forward };
        steps.iter().any(|(file, _)| self.store.index(file).is_some_and(|i| i != self.page))
    }

    fn go(&mut self, back: bool) {
        if !self.can_go(back) || !self.save() {
            return;
        }
        loop {
            let tab = &mut self.tabs[self.tab];
            let Some((file, kept)) = (if back { &mut tab.back } else { &mut tab.forward }).pop() else { return };
            let Some(i) = self.store.index(&file).filter(|&i| i != self.page) else { continue };
            let Ok(text) = self.store.read(i) else { continue };
            let left = self.take_front();
            let tab = &mut self.tabs[self.tab];
            let step = (tab.file.clone(), left);
            if back { &mut tab.forward } else { &mut tab.back }.push(step);
            return self.show(i, text, Some(kept));
        }
    }

    /// Ends the drag in progress and returns what it was.
    fn end_drag(&mut self) -> Drag {
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        if matches!(drag, Drag::Tab { x: Some(_), .. }) {
            self.remember_tabs();
        }
        drag
    }

    fn switch_tab(&mut self, n: usize) -> bool {
        if n == self.tab {
            return true;
        }
        if n >= self.tabs.len() || !self.save() {
            return false;
        }
        let read = self.store.index(&self.tabs[n].file).map(|i| (i, self.store.read(i)));
        let Some((i, Ok(text))) = read else {
            self.error = Some("Could not open that page: its file is gone or unreadable".into());
            return false;
        };
        self.keep_front();
        self.tab = n;
        let kept = self.tabs[n].kept.take();
        self.show(i, text, kept);
        true
    }

    fn open_in_new_tab(&mut self, i: usize) {
        let Some(i) = self.save_and_find(i) else { return };
        match self.store.read(i) {
            Ok(text) => {
                self.keep_front();
                self.tab += 1;
                self.tabs.insert(self.tab, Tab::default());
                self.show(i, text, None);
            }
            Err(e) => self.error = Some(format!("Could not open the page: {e}")),
        }
    }

    fn close_tab(&mut self, n: usize) {
        if self.tabs.len() == 1 {
            self.request = Some(Request::Close);
            return;
        }
        // Closing the front tab brings up its right neighbour, or else the nearest one on the left.
        if n == self.tab && !(n + 1..self.tabs.len()).chain((0..n).rev()).any(|k| self.switch_tab(k)) {
            return;
        }
        self.tabs.remove(n);
        if n < self.tab {
            self.tab -= 1;
        }
        self.remember_tabs();
    }

    pub fn dirty(&self) -> bool {
        self.ed.revision != self.saved_revision
    }

    /// Writes the page if it changed. On failure the text stays in memory and the error is shown.
    pub fn save(&mut self) -> bool {
        if !self.dirty() {
            return true;
        }
        // Another program changed the file since we read it: keep its version as a page of its own.
        if self.store.read(self.page).is_ok_and(|now| now != self.disk) {
            if let Ok(theirs) = self.store.read(self.page) {
                if let Err(e) = self.store.create(&theirs) {
                    self.error = Some(format!("Not saved: {e}"));
                    return false;
                }
                self.page += 1;
                let parent = self.store.parent(self.page);
                self.store.set_parent(0, parent);
                // Its entries point at pages by position, which has just changed.
                if matches!(self.popup, Some((Menu::Page, _))) {
                    self.popup = None;
                }
                if matches!(self.drag, Drag::Page { .. }) {
                    self.drag = Drag::None;
                }
                self.disk = theirs;
            }
        }
        let text = markdown::to_page(&self.with_link_names());
        match self.store.write(self.page, &text) {
            Ok(()) => {
                self.disk = text;
                self.saved_revision = self.ed.revision;
                self.store.pages[self.page].title = self.ed.block(0).plain().trim().to_string();
                self.error = None;
                true
            }
            Err(e) => {
                self.error = Some(format!("Not saved: {e}"));
                false
            }
        }
    }

    /// Picks up changes made by other programs while we were in the background.
    pub fn refresh_from_disk(&mut self) {
        if self.dirty() {
            return;
        }
        if self.store.read(self.page).is_ok_and(|now| now != self.disk) {
            let (caret, scroll) = (self.ed.caret, self.view.scroll);
            if self.load(self.page) {
                let title = self.ed.block(0).plain();
                self.store.pages[self.page].title = title;
                let p = self.ed.clamp(caret);
                if visible(&self.ed.blocks).contains(&p.b) {
                    self.ed.move_to(p, false);
                }
                self.view.scroll = scroll;
            }
        }
    }

    fn open_page(&mut self, i: usize) {
        if i != self.page {
            if let Some(i) = self.save_and_find(i) {
                self.visit(i);
            }
        }
    }

    /// Makes a page inside the open one, links to it at the caret, and goes there.
    fn new_linked_page(&mut self) {
        if !self.save() {
            return;
        }
        if let Err(e) = self.store.create("# \n\n") {
            self.error = Some(format!("Could not create a page: {e}"));
            return;
        }
        self.page += 1;
        self.store.set_parent(0, Some(self.page));
        let file = self.store.pages[0].file.clone();
        self.ed.insert_link(&file, "");
        if self.save() {
            if let Some(i) = self.store.index(&file) {
                self.visit(i);
            }
        }
    }

    /// Opens the page that block `b` links to.
    fn follow_link(&mut self, b: usize, tab: bool) {
        let Some((file, _)) = self.ed.block(b).link() else { return };
        match self.store.index(file) {
            Some(i) if tab => self.open_in_new_tab(i),
            Some(i) => self.open_page(i),
            None => self.error = Some("That page is no longer here; look in the trash folder".into()),
        }
    }

    /// Subpages of the open page that its text does not link to.
    fn unlinked_children(&self) -> Vec<usize> {
        let linked: Vec<&str> = self.ed.blocks.iter().filter_map(|b| b.link()).map(|l| l.0).collect();
        let mut inside = self.store.children_of(self.page);
        inside.retain(|&i| !linked.contains(&self.store.pages[i].file.as_str()));
        inside
    }

    /// Where a page dragged in the side bar would land at this point.
    fn side_drop(&self, page: usize, x: f32, y: f32) -> Option<SideDrop> {
        if !self.sidebar || x > SIDEBAR_W + 24.0 {
            return None;
        }
        let tree = self.store.tree();
        let (row, down) = self.view.side_row(y, self.side_scroll);
        let Some(over) = tree.get(row) else {
            let last = SideDrop { parent: None, before: None, row: tree.len() - 1, part: Part::Below, depth: 0 };
            return Some(last);
        };
        if self.store.subtree(page).contains(&over.page) {
            return None;
        }
        let beside = SideDrop {
            parent: self.store.parent(over.page),
            before: Some(over.page),
            row,
            part: Part::Above,
            depth: over.depth,
        };
        let next = tree.get(row + 1);
        Some(if down < 0.27 {
            beside
        } else if down < 0.73 {
            SideDrop { parent: Some(over.page), before: None, part: Part::Into, ..beside }
        } else if over.open {
            // Right below an open page is the top of what is inside it.
            let before = next.map(|n| n.page);
            SideDrop { parent: Some(over.page), before, part: Part::Below, depth: over.depth + 1, ..beside }
        } else {
            let before = next.filter(|n| n.depth == over.depth).map(|n| n.page);
            SideDrop { before, part: Part::Below, ..beside }
        })
    }

    fn drop_page(&mut self, i: usize, to: SideDrop) {
        let file = self.store.pages[i].file.clone();
        let front = self.store.pages[self.page].file.clone();
        self.store.place(i, to.parent, to.before);
        self.page = self.store.index(&front).unwrap_or(self.page);
        if let Some(i) = self.store.index(&file) {
            self.store.reveal(i);
        }
    }

    fn new_page(&mut self, parent: Option<usize>, tab: bool) {
        let parent = parent.map(|p| self.store.pages[p].file.clone());
        if !self.save() {
            return;
        }
        match self.store.create("# \n\n") {
            Ok(()) => {
                self.page += 1;
                if let Some(p) = parent.and_then(|p| self.store.index(&p)) {
                    self.store.set_parent(0, Some(p));
                } else {
                    self.side_scroll = 0.0;
                }
                if tab {
                    self.open_in_new_tab(0);
                } else {
                    self.visit(0);
                }
            }
            Err(e) => self.error = Some(format!("Could not create a page: {e}")),
        }
    }

    /// Moves a page and everything inside it to the trash folder.
    fn trash_page(&mut self, i: usize) {
        // Save first, so the copy in the trash folder is complete.
        let Some(i) = self.save_and_find(i) else { return };
        let front = self.store.pages[self.page].file.clone();
        let parent = self.store.parent(i).map(|p| self.store.pages[p].file.clone());
        let files: Vec<String> = self.store.subtree(i).iter().map(|&k| self.store.pages[k].file.clone()).collect();
        let mut error = None;
        // Innermost first, so a failure halfway never leaves subpages without their page.
        for file in files.iter().rev() {
            if let Err(e) = self.store.index(file).map_or(Ok(()), |k| self.store.trash(k)) {
                error = Some(format!("Could not delete the page: {e}"));
                break;
            }
        }
        let before = self.tabs[..self.tab].iter().filter(|t| self.store.index(&t.file).is_some()).count();
        self.tabs.retain(|t| self.store.index(&t.file).is_some());
        self.tab = before;
        if let Some(page) = self.store.index(&front) {
            self.page = page;
            self.remember_tabs();
        } else {
            // The open page is gone; make sure nothing writes it back.
            self.saved_revision = self.ed.revision;
            self.page = 0;
            if self.tabs.is_empty() {
                self.tabs.push(Tab::default());
                let next = parent.and_then(|p| self.store.index(&p)).unwrap_or(i.min(self.store.pages.len().max(1) - 1));
                if self.store.pages.is_empty() || !self.load(next) {
                    self.new_page(None, false);
                }
            } else {
                self.tab = before.min(self.tabs.len() - 1);
                let kept = self.tabs[self.tab].kept.take();
                let page = self.store.index(&self.tabs[self.tab].file).unwrap_or(0);
                match self.store.read(page) {
                    Ok(text) => self.show(page, text, kept),
                    Err(_) => self.new_page(None, false),
                }
            }
        }
        if error.is_some() {
            self.error = error;
        }
    }

    pub fn title(&self) -> String {
        format!("{} - SlashPad", page_name(&self.ed.block(0).plain()))
    }

    // ------------------------------------------------------------ popups

    fn open_menu(&mut self, menu: Menu, items: Vec<Item>, anchor: (f32, f32)) {
        let prompt = match menu {
            Menu::Search { tab: false } => "Search pages…",
            Menu::Search { tab: true } => "Open in a new tab…",
            Menu::Move(_) => "Move to…",
            Menu::Link => "Link to page…",
            _ => "",
        };
        let search = (!prompt.is_empty()).then(String::new);
        self.popup = Some((menu, Popup { items, sel: 0, scroll: 0, anchor, search, prompt }));
    }

    fn caret_anchor(&mut self) -> (f32, f32) {
        self.view.layout(&self.ed, self.sidebar);
        self.view.reveal(self.ed.caret);
        let r = self.view.caret_rect(self.ed.caret);
        (r.x - 8.0, r.y + r.h - self.view.scroll)
    }

    /// Opens one of the menus that come with a search box.
    fn open_search(&mut self, menu: Menu) {
        self.open_menu(menu, Vec::new(), (0.0, 0.0));
        self.update_search();
    }

    fn update_search(&mut self) {
        // The search reads files, so bring them up to date first.
        self.save();
        let Some((menu, p)) = &self.popup else { return };
        let (menu, query) = (*menu, p.search.clone().unwrap_or_default());
        let query = query.trim();
        let mut items = Vec::new();
        let found = self.store.search(query).into_iter().map(|(i, line)| {
            // Without a matching line to show, say where the page lives.
            let path = self.store.path(i);
            let names: Vec<&str> = path[..path.len() - 1].iter().map(|&k| page_name(&self.store.pages[k].title)).collect();
            (i, if line.is_empty() { names.join(" / ") } else { line })
        });
        let entry = |i: usize, hint: &str, action| item("\u{E7C3}", page_name(&self.store.pages[i].title), hint, action);
        if let Menu::Move(page) = menu {
            let inside = self.store.subtree(page);
            if query.is_empty() && self.store.parent(page).is_some() {
                items.push(item("\u{E74A}", "Top level", "", Action::MoveTo(None)));
            }
            let homes = found.filter(|(i, _)| !inside.contains(i) && self.store.parent(page) != Some(*i));
            items.extend(homes.map(|(i, hint)| entry(i, &hint, Action::MoveTo(Some(i)))));
        } else if menu == Menu::Link {
            items.extend(found.filter(|(i, _)| *i != self.page).map(|(i, hint)| entry(i, &hint, Action::LinkTo(i))));
        } else {
            if query.is_empty() && menu == (Menu::Search { tab: true }) {
                items.push(item("\u{E710}", "New page", "", Action::NewPage));
            }
            items.extend(found.map(|(i, hint)| entry(i, &hint, Action::OpenPage(i))));
            if !query.is_empty() {
                items.push(item("\u{E710}", &format!("New page “{query}”"), "", Action::NewPage));
            }
        }
        if let Some((_, p)) = &mut self.popup {
            (p.items, p.sel, p.scroll) = (items, 0, 0);
        }
    }

    fn open_block_menu(&mut self, i: usize, anchor: (f32, f32)) {
        let mut items = vec![
            item("\u{E74D}", "Delete", "", Action::DeleteBlock),
            item("\u{E8C8}", "Duplicate", "Ctrl+D", Action::Duplicate),
        ];
        if !self.ed.block(i).kind.is_solid() {
            let kinds = menu::blocks("").into_iter();
            let kinds = kinds.filter(|m| matches!(m.action, Action::Turn(k) if k != Kind::Divider));
            items.extend(kinds.map(|m| Item { hint: "Turn into".into(), ..m }));
        }
        self.open_menu(Menu::Block(i), items, anchor);
    }

    /// Keeps the slash menu in step with the text typed after the slash.
    fn update_slash(&mut self) {
        let Some((Menu::Slash(at), p)) = &mut self.popup else { return };
        let (at, caret) = (*at, self.ed.caret);
        let text = &self.ed.block(at.b.min(self.ed.blocks.len() - 1)).text;
        let alive = caret.b == at.b && caret.c > at.c && text.get(at.c).is_some_and(|c| c.c == '/');
        if alive {
            let query: String = text[at.c + 1..caret.c].iter().map(|c| c.c).collect();
            p.items = menu::blocks(&query);
            p.sel = 0;
            p.scroll = 0;
        }
        if !alive || p.items.is_empty() {
            self.popup = None;
        }
    }

    fn popup_move(&mut self, by: isize) {
        if let Some((_, p)) = &mut self.popup {
            if !p.items.is_empty() {
                p.sel = (p.sel as isize + by).rem_euclid(p.items.len() as isize) as usize;
                p.scroll = p.scroll.clamp((p.sel + 1).saturating_sub(POPUP_ROWS), p.sel);
            }
        }
    }

    fn popup_run(&mut self, n: usize) {
        let Some((menu, p)) = self.popup.take() else { return };
        let Some(chosen) = p.items.get(n) else { return };
        match (menu, chosen.action) {
            (Menu::Slash(at), Action::Turn(kind)) => {
                self.ed.select(at, self.ed.caret);
                self.ed.delete_selection();
                let i = self.ed.caret.b;
                // On a line that already has text, the new block goes below it.
                if !self.ed.block(i).text.is_empty() && kind != Kind::Divider {
                    self.ed.new_block_below(i);
                }
                self.ed.turn_into(self.ed.caret.b..=self.ed.caret.b, kind);
            }
            (Menu::Slash(at), action @ (Action::NewLinkedPage | Action::PickLink)) => {
                self.ed.select(at, self.ed.caret);
                self.ed.delete_selection();
                if action == Action::PickLink {
                    self.open_search(Menu::Link);
                } else {
                    self.new_linked_page();
                }
            }
            (Menu::Link, Action::LinkTo(i)) => {
                let page = &self.store.pages[i];
                self.ed.insert_link(&page.file, page_name(&page.title));
            }
            (Menu::Block(i), Action::Turn(kind)) => self.ed.turn_into(i..=i, kind),
            (Menu::Block(i), Action::Duplicate) => self.ed.duplicate(i),
            (Menu::Block(i), Action::DeleteBlock) => self.ed.delete_block(i),
            (Menu::Search { tab: true }, Action::OpenPage(i)) => self.open_in_new_tab(i),
            (_, Action::OpenPage(i)) => self.open_page(i),
            (_, Action::TrashPage(i)) => self.trash_page(i),
            (Menu::Move(i), Action::MoveTo(to)) => {
                self.store.set_parent(i, to);
                self.store.reveal(i);
            }
            (_, Action::MovePage(i)) => {
                // Bring pages up to date first; positions stay fixed while the list is open.
                if let Some(i) = self.save_and_find(i) {
                    self.open_search(Menu::Move(i));
                }
            }
            (_, Action::Subpage(i)) => self.new_page(Some(i), false),
            (_, Action::OpenInTab(i)) => self.open_in_new_tab(i),
            (_, Action::NewPage) => {
                let title = p.search.unwrap_or_default();
                self.new_page(None, menu == Menu::Search { tab: true });
                if !title.trim().is_empty() && self.error.is_none() {
                    self.ed.insert_text(title.trim());
                    self.ed.move_to(pos(1, 0), false);
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ keyboard

    pub fn on_char(&mut self, c: char) {
        if c.is_control() {
            return;
        }
        self.caret_on = true;
        self.goal_x = None;
        match &mut self.popup {
            Some((_, p)) if p.search.is_some() => {
                p.search.get_or_insert_default().push(c);
                return self.update_search();
            }
            Some((Menu::Block(_) | Menu::Page, _)) => self.popup = None,
            _ => {}
        }
        self.ed.type_char(c);
        let at = self.ed.caret;
        if c == '/' && self.popup.is_none() {
            let b = self.ed.block(at.b);
            let fresh = at.c < 2 || b.text[at.c - 2].c.is_whitespace();
            if fresh && b.kind.is_styled() && b.text[at.c - 1].s & CODE == 0 {
                let anchor = self.caret_anchor();
                self.open_menu(Menu::Slash(pos(at.b, at.c - 1)), menu::blocks(""), anchor);
            }
        } else {
            self.update_slash();
        }
        self.after_edit();
    }

    fn after_edit(&mut self) {
        self.view.layout(&self.ed, self.sidebar);
        self.view.reveal(self.ed.caret);
    }

    /// Whether typing goes to a popup's search box.
    fn searching(&self) -> bool {
        self.popup.as_ref().is_some_and(|p| p.1.search.is_some())
    }

    /// Returns whether the key was used.
    pub fn on_key(&mut self, key: VIRTUAL_KEY, m: Mods) -> bool {
        self.caret_on = true;
        if key == VK_ESCAPE && matches!(self.drag, Drag::Page { .. } | Drag::Block { .. }) {
            self.drag = Drag::None;
            return true;
        }
        if self.popup.is_some() {
            match key {
                VK_ESCAPE => self.popup = None,
                VK_UP => self.popup_move(-1),
                VK_DOWN => self.popup_move(1),
                _ if key == VK_RETURN || key == VK_TAB && !m.ctrl => {
                    let n = self.popup.as_ref().map_or(0, |p| p.1.sel);
                    self.popup_run(n);
                    self.after_edit();
                }
                VK_BACK if self.searching() => {
                    if let Some((_, Popup { search: Some(q), .. })) = &mut self.popup {
                        if m.ctrl {
                            q.clear();
                        } else {
                            q.pop();
                        }
                    }
                    self.update_search();
                }
                VK_SHIFT | VK_CONTROL | VK_MENU => {}
                _ if self.searching() => return false,
                _ => {
                    let used = self.edit_key(key, m);
                    self.update_slash();
                    return used;
                }
            }
            return true;
        }
        self.edit_key(key, m)
    }

    fn edit_key(&mut self, key: VIRTUAL_KEY, m: Mods) -> bool {
        let caret = self.ed.caret;
        if !matches!(key, VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_SHIFT) {
            self.goal_x = None;
        }
        // Ctrl+Alt is how AltGr arrives, which types characters on many keyboards.
        let ctrl = m.ctrl && !m.alt;
        match key {
            VK_LEFT | VK_RIGHT if m.alt && !m.ctrl => {
                self.go(key == VK_LEFT);
                return true;
            }
            VK_LEFT if !m.shift && !ctrl && self.ed.selection().is_some() => {
                let (a, _) = self.ed.selection().unwrap();
                self.ed.move_to(a, false);
            }
            VK_RIGHT if !m.shift && !ctrl && self.ed.selection().is_some() => {
                let (_, z) = self.ed.selection().unwrap();
                self.ed.move_to(z, false);
            }
            VK_LEFT => {
                let to = if ctrl { self.ed.word_left(caret) } else { self.ed.left(caret) };
                self.ed.move_to(to, m.shift);
            }
            VK_RIGHT if ctrl => self.ed.move_to(self.ed.word_right(caret), m.shift),
            VK_RIGHT => self.ed.move_right(m.shift),
            VK_UP | VK_DOWN if ctrl && m.shift => self.ed.move_block_by(key == VK_UP),
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT => {
                self.view.layout(&self.ed, self.sidebar);
                let x = *self.goal_x.get_or_insert(self.view.caret_rect(caret).x);
                let steps = if matches!(key, VK_UP | VK_DOWN) { 1 } else { (self.view.size.1 / 32.0) as usize };
                let mut to = caret;
                for _ in 0..steps.max(1) {
                    to = self.view.vertical(to, x, matches!(key, VK_DOWN | VK_NEXT));
                }
                self.ed.move_to(to, m.shift);
            }
            VK_HOME | VK_END => {
                self.view.layout(&self.ed, self.sidebar);
                let end = key == VK_END;
                let to = if ctrl {
                    let last = visible(&self.ed.blocks).pop().unwrap_or(0);
                    if end { pos(last, self.ed.len(last)) } else { pos(0, 0) }
                } else {
                    self.view.line_edge(caret, end)
                };
                self.ed.move_to(to, m.shift);
            }
            VK_RETURN if ctrl => {
                if !self.ed.flip(caret.b) {
                    self.ed.new_block_below(caret.b);
                }
            }
            VK_RETURN if !m.shift && self.ed.selection().is_none() && self.ed.block(caret.b).kind == Kind::Page => {
                self.follow_link(caret.b, false);
                return true;
            }
            VK_RETURN if m.shift => self.ed.soft_break(),
            VK_RETURN => self.ed.enter(),
            VK_BACK => self.ed.backspace(ctrl),
            VK_DELETE => self.ed.delete(ctrl),
            VK_TAB if !m.alt && !ctrl => self.ed.indent(m.shift),
            VK_ESCAPE => self.ed.move_to(caret, false),
            _ if ctrl => return self.shortcut(key, m.shift),
            _ => return false,
        }
        self.after_edit();
        true
    }

    fn shortcut(&mut self, key: VIRTUAL_KEY, shift: bool) -> bool {
        const TURN: [Kind; 9] = [
            Kind::Text,
            Kind::H1,
            Kind::H2,
            Kind::H3,
            Kind::Todo { done: false },
            Kind::Bullet,
            Kind::Number,
            Kind::Toggle { open: true },
            Kind::Code,
        ];
        match key {
            VK_B => self.ed.toggle_style(BOLD),
            VK_I => self.ed.toggle_style(ITALIC),
            VK_U => self.ed.toggle_style(UNDERLINE),
            VK_E => self.ed.toggle_style(CODE),
            VK_S if shift => self.ed.toggle_style(STRIKE),
            VK_S => {
                self.save();
            }
            VK_Z if shift => self.ed.redo(),
            VK_Z => self.ed.undo(),
            VK_Y => self.ed.redo(),
            VK_A => {
                // Leave the scroll position alone.
                self.ed.select_all();
                return true;
            }
            VK_C => self.copy(),
            VK_X => {
                if self.ed.selection().is_some() {
                    self.copy();
                    self.ed.delete_selection();
                }
            }
            VK_V => self.paste(shift),
            VK_D => self.ed.duplicate(self.ed.caret.b),
            VK_N => self.new_page(None, false),
            VK_K | VK_P => self.open_search(Menu::Search { tab: false }),
            VK_T => self.open_search(Menu::Search { tab: true }),
            // These leave the scroll position of the tab they bring up alone.
            VK_W => {
                self.close_tab(self.tab);
                return true;
            }
            VK_OEM_4 | VK_OEM_6 if !shift => {
                self.go(key == VK_OEM_4);
                return true;
            }
            VK_TAB => {
                let n = self.tabs.len();
                self.switch_tab((self.tab + if shift { n - 1 } else { 1 }) % n);
                return true;
            }
            _ if !shift && (VK_1.0..=VK_9.0).contains(&key.0) => {
                let n = (key.0 - VK_1.0) as usize;
                self.switch_tab(if n == 8 { self.tabs.len() - 1 } else { n });
                return true;
            }
            VK_L if shift => self.toggle_theme(),
            VK_OEM_5 => self.toggle_sidebar(),
            _ if shift && (VK_0.0..=VK_8.0).contains(&key.0) => {
                self.ed.turn_into(self.ed.selected_blocks(), TURN[(key.0 - VK_0.0) as usize]);
            }
            _ => return false,
        }
        self.after_edit();
        true
    }

    fn copy(&mut self) {
        let blocks = self.ed.copy();
        if blocks.is_empty() {
            return;
        }
        let shared: Blocks = blocks.iter().cloned().map(Rc::new).collect();
        let text = markdown::to_clipboard(&shared);
        if clipboard::write(self.hwnd, &text) {
            self.copied = Some((text, blocks));
        } else {
            self.error = Some("Could not reach the clipboard".into());
        }
    }

    fn paste(&mut self, plain: bool) {
        if let Some(text) = clipboard::read(self.hwnd) {
            self.paste_text(&text, plain);
        }
    }

    pub fn paste_text(&mut self, text: &str, plain: bool) {
        let ours = self.copied.as_ref().filter(|(t, _)| t == text && !plain);
        let raw = matches!(self.ed.block(self.ed.caret.b).kind, Kind::Code | Kind::Title);
        if let Some((_, blocks)) = ours {
            self.ed.paste(blocks.clone());
        } else if raw || !text.trim_end().contains('\n') {
            self.ed.insert_text(if raw { text } else { text.trim_end_matches('\n') });
        } else if plain {
            self.ed.paste(text.lines().map(|l| Block::new(Kind::Text, 0, l)).collect());
        } else {
            self.ed.paste(markdown::from_clipboard(text));
        }
    }

    // ------------------------------------------------------------ mouse

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = Some((x, y));
        if let Drag::Page { i, from, moved, .. } = self.drag {
            if moved || (x - from.0).abs() + (y - from.1).abs() > 5.0 {
                let max = self.view.side_scroll_max(self.store.tree().len());
                self.side_scroll = (self.side_scroll + self.view.side_edge(y) * 10.0).clamp(0.0, max);
                self.drag = Drag::Page { i, from, moved: true, drop: self.side_drop(i, x, y) };
            }
            return;
        }
        match &mut self.drag {
            Drag::Text => {
                if y < HEADER_H + 10.0 {
                    self.view.scroll_by(-14.0);
                } else if y > self.view.size.1 - 16.0 {
                    self.view.scroll_by(14.0);
                }
                let p = self.view.text_at(x, y);
                self.ed.move_to(p, true);
            }
            Drag::Block { from, gap, .. } => {
                if gap.is_some() || (x - from.0).abs() + (y - from.1).abs() > 5.0 {
                    *gap = Some(self.view.gap_at(y));
                }
            }
            Drag::Tab { from, grab, x: at } => {
                if at.is_some() || (x - *from).abs() > 5.0 {
                    let left = x - *grab;
                    *at = Some(left);
                    let to = self.view.tab_slot(left).min(self.tabs.len() - 1);
                    let tab = self.tabs.remove(self.tab);
                    self.tabs.insert(to, tab);
                    self.tab = to;
                }
            }
            Drag::Page { .. } | Drag::Button(_) | Drag::None => {}
        }
    }

    pub fn on_mouse_leave(&mut self) {
        self.mouse = None;
    }

    /// `time` is in milliseconds and only used to recognise double clicks.
    pub fn on_mouse_down(&mut self, x: f32, y: f32, m: Mods, time: u32) {
        self.mouse = Some((x, y));
        self.caret_on = true;
        self.goal_x = None;
        let (last, lx, ly, n) = self.clicks;
        let again = time.wrapping_sub(last) < 450 && (x - lx).abs() + (y - ly).abs() < 6.0;
        let n = if again { n % 3 + 1 } else { 1 };
        self.clicks = (time, x, y, n);

        let hit = self.view.hit(x, y);
        if self.popup.is_some() && !matches!(hit, Some(Hit::PopupRow(_) | Hit::Chrome)) {
            self.popup = None;
            return;
        }
        match hit {
            Some(Hit::PopupRow(i)) => {
                self.popup_run(i);
                self.after_edit();
            }
            // A click on the dimmed or bare chrome behind a popup closes it; inside the popup it does nothing.
            Some(Hit::Chrome) => {}
            Some(Hit::Page(i) | Hit::Crumb(i) | Hit::Child(i)) if m.ctrl => self.open_in_new_tab(i),
            Some(Hit::Page(i)) => self.drag = Drag::Page { i, from: (x, y), moved: false, drop: None },
            Some(Hit::Crumb(i) | Hit::Child(i)) => self.open_page(i),
            Some(Hit::Link(b)) => self.follow_link(b, m.ctrl),
            Some(Hit::PageToggle(i)) => self.store.set_open(i, !self.store.is_open(i)),
            Some(Hit::Subpage(i)) => self.new_page(Some(i), false),
            Some(Hit::Tab(n)) => {
                let grab = x - self.view.tab_left(n);
                if self.switch_tab(n) {
                    self.drag = Drag::Tab { from: x, grab, x: None };
                }
            }
            Some(Hit::Back) => self.go(true),
            Some(Hit::Forward) => self.go(false),
            Some(Hit::CloseTab(n)) => self.close_tab(n),
            Some(Hit::NewTab) => self.open_search(Menu::Search { tab: true }),
            Some(Hit::MoreCrumbs) => {
                let path = self.store.path(self.page);
                let up = path[..path.len() - 1].iter();
                let items = up.map(|&i| item("\u{E7C3}", page_name(&self.store.pages[i].title), "", Action::OpenPage(i)));
                self.open_menu(Menu::Page, items.collect(), (x, y));
            }
            Some(Hit::PageMenu(i)) => {
                let inside = match self.store.subtree(i).len() - 1 {
                    0 => String::new(),
                    1 => "with 1 subpage".into(),
                    n => format!("with {n} subpages"),
                };
                let items = vec![
                    item("\u{E710}", "Add subpage", "", Action::Subpage(i)),
                    item("\u{E8A7}", "Open in new tab", "Ctrl+click", Action::OpenInTab(i)),
                    item("\u{E8DE}", "Move to…", "", Action::MovePage(i)),
                    item("\u{E74D}", "Move to trash", &inside, Action::TrashPage(i)),
                ];
                self.open_menu(Menu::Page, items, (x, y));
            }
            Some(Hit::NewPage) => self.new_page(None, false),
            Some(Hit::Search) => self.open_search(Menu::Search { tab: false }),
            Some(Hit::Theme) => self.toggle_theme(),
            Some(Hit::Folder) => {
                let dir = self.store.dir.clone();
                shell_open(&dir.to_string_lossy());
            }
            Some(Hit::Sidebar) => self.toggle_sidebar(),
            Some(hit @ (Hit::Minimize | Hit::Maximize | Hit::Close)) => self.drag = Drag::Button(hit),
            Some(Hit::Style(bit)) => self.ed.toggle_style(bit),
            Some(Hit::Flip(i)) => {
                self.ed.flip(i);
            }
            Some(Hit::Handle(i)) => self.drag = Drag::Block { i, from: (x, y), gap: None },
            Some(Hit::Plus(i)) => {
                if self.ed.block(i).kind == Kind::Text && self.ed.block(i).text.is_empty() {
                    self.ed.move_to(pos(i, 0), false);
                } else {
                    self.ed.new_block_below(i);
                }
                self.on_char('/');
            }
            None => self.click_text(x, y, m, n),
        }
    }

    /// The two extra buttons on the side of many mice.
    pub fn on_side_button(&mut self, back: bool) {
        self.popup = None;
        self.go(back);
    }

    /// Closes a tab, or opens a page in a new one, as in web browsers.
    pub fn on_middle_click(&mut self, x: f32, y: f32) {
        match self.view.hit(x, y) {
            _ if self.popup.is_some() => {}
            Some(Hit::Tab(n) | Hit::CloseTab(n)) => self.close_tab(n),
            Some(Hit::Page(i) | Hit::Crumb(i) | Hit::Child(i)) => self.open_in_new_tab(i),
            Some(Hit::Link(b)) => self.follow_link(b, true),
            _ => {}
        }
    }

    fn click_text(&mut self, x: f32, y: f32, m: Mods, n: u32) {
        if self.view.below_last_row(y) && !m.shift {
            // Clicking the empty space under the page continues writing there.
            let last = *visible(&self.ed.blocks).last().unwrap();
            if self.ed.block(last).kind != Kind::Text || !self.ed.block(last).text.is_empty() {
                let end = self.ed.blocks.len() - 1;
                self.ed.new_block_below(end);
                while self.ed.block(self.ed.caret.b).indent > 0 {
                    self.ed.indent(true);
                }
            } else {
                self.ed.move_to(pos(last, 0), false);
            }
            return self.after_edit();
        }
        let p = self.view.text_at(x, y);
        if m.ctrl {
            let text = &self.ed.block(p.b).text;
            if let Some((a, z)) = find_urls(text).into_iter().find(|&(a, z)| (a..=z).contains(&p.c)) {
                let url: String = text[a..z].iter().map(|c| c.c).collect();
                return shell_open(&url);
            }
        }
        match n {
            2 => self.ed.select_word(p),
            3 => self.ed.select(pos(p.b, 0), pos(p.b, self.ed.len(p.b))),
            _ => {
                self.ed.move_to(p, m.shift);
                self.drag = Drag::Text;
            }
        }
    }

    pub fn on_mouse_up(&mut self) {
        match self.end_drag() {
            Drag::Block { i, gap: Some(gap), .. } => {
                let row = self.view.rows.get(gap).map(|r| r.i);
                let (to, level) = row.map_or((self.ed.blocks.len(), 0), |r| (r, self.ed.block(r).indent));
                self.ed.move_block(i, to, level);
            }
            Drag::Button(hit) if self.mouse.and_then(|(x, y)| self.view.hit(x, y)) == Some(hit) => {
                self.request = Some(match hit {
                    Hit::Minimize => Request::Minimize,
                    Hit::Maximize => Request::Maximize,
                    _ => Request::Close,
                });
            }
            Drag::Block { i, from, gap: None } => self.open_block_menu(i, from),
            Drag::Page { i, moved: false, .. } => self.open_page(i),
            Drag::Page { i, drop: Some(to), .. } => self.drop_page(i, to),
            _ => {}
        }
    }

    pub fn cancel_drag(&mut self) {
        self.end_drag();
    }

    pub fn on_wheel(&mut self, x: f32, notches: f32) {
        if let Some((_, p)) = &mut self.popup {
            let max = p.items.len().saturating_sub(POPUP_ROWS);
            p.scroll = (p.scroll as f32 - notches * 2.0).round().clamp(0.0, max as f32) as usize;
        } else if self.sidebar && x < SIDEBAR_W {
            let max = self.view.side_scroll_max(self.store.tree().len());
            self.side_scroll = (self.side_scroll - notches * 60.0).clamp(0.0, max);
        } else {
            self.view.scroll_by(-notches * 90.0);
        }
    }

    /// Whether this point should behave like a title bar: drag, double click, snap.
    pub fn is_title_bar(&self, x: f32, y: f32) -> bool {
        y < TABS_H && self.popup.is_none() && self.drag == Drag::None && self.view.hit(x, y) == Some(Hit::Chrome)
    }

    pub fn cursor(&self) -> Cursor {
        let Some((x, y)) = self.mouse else { return Cursor::Arrow };
        match (self.drag, self.view.hit(x, y)) {
            (Drag::Text, _) => Cursor::Text,
            (Drag::Block { .. }, _) => Cursor::Hand,
            (Drag::Tab { .. } | Drag::Page { moved: true, .. }, _) => Cursor::Arrow,
            (_, Some(Hit::Chrome | Hit::Minimize | Hit::Maximize | Hit::Close)) => Cursor::Arrow,
            (_, Some(_)) => Cursor::Hand,
            _ if self.popup.is_some() => Cursor::Arrow,
            _ => Cursor::Text,
        }
    }

    // ------------------------------------------------------------ appearance

    fn toggle_theme(&mut self) {
        let dark = !self.view.is_dark();
        self.view.set_dark(dark);
        self.store.set("theme", if dark { "dark" } else { "light" });
    }

    pub fn system_theme_changed(&mut self, dark: bool) {
        if self.system_dark != dark {
            self.system_dark = dark;
            if self.store.get("theme").is_none() {
                self.view.set_dark(dark);
            }
        }
    }

    fn toggle_sidebar(&mut self) {
        self.sidebar = !self.sidebar;
        self.store.set("sidebar", if self.sidebar { "on" } else { "off" });
    }

    /// Caret position in the window, for placing the input method's own window.
    pub fn caret_point(&self) -> (f32, f32) {
        let r = self.view.caret_rect(self.ed.caret);
        (r.x, r.y - self.view.scroll)
    }

    pub fn paint(&mut self) -> Result<()> {
        let children = self.unlinked_children();
        self.view.children = children.len();
        self.view.layout(&self.ed, self.sidebar);
        let tree = self.store.tree();
        self.side_scroll = self.side_scroll.min(self.view.side_scroll_max(tree.len()));
        let tabs: Vec<usize> = self.tabs.iter().map(|t| self.store.index(&t.file).unwrap_or(self.page)).collect();
        let drop = match self.drag {
            Drag::Block { i, gap: Some(g), .. } => Some((i, g)),
            _ => None,
        };
        let scene = Scene {
            ed: &self.ed,
            store: &self.store,
            page: self.page,
            tree: &tree,
            tabs: &tabs,
            tab: self.tab,
            tab_x: if let Drag::Tab { x, .. } = self.drag { x } else { None },
            back: self.can_go(true),
            forward: self.can_go(false),
            popup: self.popup.as_ref().map(|p| &p.1),
            mouse: self.mouse,
            drop,
            page_drag: match self.drag {
                Drag::Page { i, moved: true, drop, .. } => Some((i, drop)),
                _ => None,
            },
            children: &children,
            caret: self.caret_on && self.focused && !self.searching(),
            toolbar: self.ed.selection().is_some() && self.drag == Drag::None && self.popup.is_none(),
            sidebar: self.sidebar,
            maximized: self.maximized,
            side_scroll: self.side_scroll,
            error: self.error.as_deref(),
        };
        self.view.paint(&scene)
    }
}

/// Opens a web address or folder with whatever Windows uses for it.
fn shell_open(target: &str) {
    let wide: Vec<u16> = target.encode_utf16().chain([0]).collect();
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
