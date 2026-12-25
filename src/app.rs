//! Application state and input handling, independent of the window itself.

use crate::clipboard::{self, Pictures};
use crate::editor::{pos, Editor, Pos};
use crate::markdown;
use crate::menu::{self, item, Action, Item, HOTKEYS};
use crate::model::*;
use crate::picture;
use crate::store::{Store, Trashed};
use crate::table::{self, TableOp};
use crate::update::{self, State, Updater};
use crate::view::{page_name, Find, Hit, Panel, Part, Popup, Scene, SideDrop, View, PICTURE_MIN, POPUP_ROWS, SIDEBAR_W};
use std::{fs, path::PathBuf, rc::Rc, time::SystemTime};
use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::SystemInformation::GetLocalTime,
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
    /// Type an address for the selected text to link to.
    Url,
    /// Type what is written below this picture.
    About(usize),
    /// Look through deleted pages.
    Trash,
    /// The small window and how to get to it.
    Quick,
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
    /// Pressed on the right edge of a picture that was this wide; `w` is set once it has really changed.
    Resize { i: usize, from: f32, was: f32, w: Option<f32> },
    /// Pressed on a block's handle; `gap` is set once it has really moved.
    Block { i: usize, from: (f32, f32), gap: Option<usize> },
}

/// Something only the window itself can do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    Minimize,
    Maximize,
    Close,
    /// Ask for picture files and hand them to `add_files`.
    PickPictures,
    /// Go to the small window, or from there to the full one with this page.
    Small,
    Expand,
    Autostart,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Cursor {
    Arrow,
    Hand,
    Text,
    /// Something that can be made wider.
    Wide,
}

/// What to return to after the small window.
struct Small {
    /// The page that was in front.
    back: String,
    /// Today's page, if it got a tab only for this.
    opened: Option<String>,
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
    find: Option<Find>,
    pub updates: Updater,
    /// Whether the panel about versions is open, and how far it is scrolled.
    panel: Option<f32>,
    /// Start the newly installed exe once this one has closed.
    pub restart: bool,
    /// The trash as it was last listed; menu entries count within it.
    trashed: Vec<Trashed>,
    drag: Drag,
    mouse: Option<(f32, f32)>,
    /// What the mouse is on, and whether it has been there long enough to be told what it is.
    resting: Option<Hit>,
    tip: bool,
    /// The window should call `show_tip` after a moment.
    pub tip_wait: bool,
    clicks: (u32, f32, f32, u32),
    /// Horizontal target while moving up and down through lines of different length.
    goal_x: Option<f32>,
    pub caret_on: bool,
    pub focused: bool,
    pub maximized: bool,
    pub request: Option<Request>,
    /// Whether Windows starts the app; `None` if this copy cannot offer that. Kept by the window.
    pub autostart: Option<bool>,
    /// Set while the window is the small one.
    small: Option<Small>,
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
            find: None,
            updates: Updater::new(hwnd),
            panel: None,
            restart: false,
            trashed: Vec::new(),
            drag: Drag::None,
            mouse: None,
            resting: None,
            tip: false,
            tip_wait: false,
            clicks: (0, 0.0, 0.0, 0),
            goal_x: None,
            caret_on: true,
            focused: true,
            maximized: false,
            request: None,
            autostart: None,
            small: None,
            side_scroll: 0.0,
            error: None,
            saved_revision: 0,
            disk: String::new(),
            copied: None,
            system_dark,
        };
        app.view.folder = app.store.dir.clone();
        // Fall back to any other readable page, so one damaged file cannot lock the app.
        if !app.load(page) && !(0..app.store.pages.len()).any(|i| app.load(i)) {
            app.new_page(None, false);
        }
        if app.store.get("updated").is_some_and(|v| !v.is_empty()) {
            // Greet the new version once, with what is new in it.
            if app.store.get("updated") == Some(update::VERSION) {
                app.updates.state = State::Updated;
                app.panel = Some(0.0);
            }
            app.store.set("updated", "");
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
        if let Some(f) = &mut self.find {
            f.focus = false;
        }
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
        self.view.resizing = None;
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
        self.view.forget_missing();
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

    // ------------------------------------------------------------ daily notes and the small window

    /// Where today's page is, making it first if there is none.
    fn today(&mut self) -> Option<usize> {
        if !self.save() {
            return None;
        }
        let front = self.store.pages[self.page].file.clone();
        let (day, title) = date();
        let found = self.store.daily(&day, &title);
        // Making pages moves the others.
        self.page = self.store.index(&front).unwrap_or(self.page);
        found.map_err(|e| self.error = Some(format!("Could not create a page: {e}"))).ok()
    }

    /// Opens today's page, ready to write below what is there.
    fn open_today(&mut self, tab: bool) {
        let Some(i) = self.today() else { return };
        if tab && i != self.page {
            self.open_in_new_tab(i);
        } else {
            self.open_page(i);
        }
        if self.error.is_none() {
            self.write_below();
        }
    }

    /// Puts the caret in an empty line at the end of the page.
    fn write_below(&mut self) {
        let last = *visible(&self.ed.blocks).last().unwrap();
        if last == 0 || self.ed.block(last).kind != Kind::Text || !self.ed.block(last).text.is_empty() {
            let end = self.ed.blocks.len() - 1;
            self.ed.new_block_below(end);
            while self.ed.block(self.ed.caret.b).indent > 0 {
                self.ed.indent(true);
            }
        } else {
            self.ed.move_to(pos(last, 0), false);
        }
        self.after_edit();
    }

    pub fn is_small(&self) -> bool {
        self.small.is_some()
    }

    /// Turns the window into a small one with today's page.
    pub fn enter_small(&mut self) {
        self.popup = None;
        self.panel = None;
        self.drag = Drag::None;
        self.view.resizing = None;
        self.mouse = None;
        self.close_find();
        if self.small.is_none() {
            self.small = Some(Small { back: self.tabs[self.tab].file.clone(), opened: None });
            self.view.small = true;
        }
        let Some(i) = self.today() else { return };
        let file = self.store.pages[i].file.clone();
        if let Some(n) = self.tabs.iter().position(|t| t.file == file) {
            self.switch_tab(n);
        } else {
            self.open_in_new_tab(i);
            if let Some(small) = &mut self.small {
                small.opened = Some(file.clone());
            }
        }
        if self.tabs[self.tab].file == file {
            self.write_below();
        }
    }

    /// Back to the full window: with the page it had before, or with this one if it is to `stay`.
    /// Returns false, changing nothing, while there is text that cannot be saved.
    pub fn leave_small(&mut self, stay: bool) -> bool {
        if !stay && !self.save() {
            return false;
        }
        let Some(small) = self.small.take() else { return true };
        self.view.small = false;
        self.popup = None;
        self.drag = Drag::None;
        self.mouse = None;
        if !stay {
            if let Some(n) = self.tabs.iter().position(|t| t.file == small.back) {
                self.switch_tab(n);
            }
            let opened = self.tabs.iter().position(|t| Some(&t.file) == small.opened.as_ref());
            if let Some(n) = opened.filter(|&n| n != self.tab) {
                self.close_tab(n);
            }
        }
        true
    }

    /// The small window stays above others unless told not to; the full one only when asked.
    pub fn on_top(&self) -> bool {
        if self.is_small() { self.store.get("small_top") != Some("off") } else { self.store.get("top") == Some("on") }
    }

    fn toggle_on_top(&mut self) {
        let on = if self.on_top() { "off" } else { "on" };
        self.store.set(if self.is_small() { "small_top" } else { "top" }, on);
    }

    /// Which of `HOTKEYS` opens the small window from any app.
    pub fn hotkey(&self) -> Option<usize> {
        HOTKEYS.iter().position(|k| Some(*k) == self.store.get("hotkey"))
    }

    /// Another app has these keys, so the choice goes back to what it was.
    pub fn hotkey_taken(&mut self, n: usize, back: Option<usize>) {
        self.store.set("hotkey", back.map_or("", |n| HOTKEYS[n]));
        self.error = Some(format!("{} is already used by another app", HOTKEYS[n]));
    }

    pub fn autostart_failed(&mut self, e: impl std::fmt::Display) {
        self.error = Some(format!("Could not change what Windows starts: {e}"));
    }

    fn open_quick(&mut self) {
        let key = self.hotkey().map_or("Off", |n| HOTKEYS[n]);
        let top = if self.on_top() { "On" } else { "Off" };
        let mut items = vec![
            item("\u{E8A7}", "Small window", "Ctrl+M", Action::Small),
            item("\u{E765}", "Open it from any app", key, Action::AskHotkey),
            item("\u{E718}", "Keep on top", top, Action::OnTop),
        ];
        // Without the keys there would be nothing to wait for next to the clock.
        if let (Some(on), Some(_)) = (self.autostart, self.hotkey()) {
            items.insert(2, item("\u{E7E8}", "Start with Windows", if on { "On" } else { "Off" }, Action::Autostart));
        }
        self.open_menu(Menu::Quick, items, (106.0, self.view.size.1 - 12.0));
    }

    fn open_hotkeys(&mut self) {
        let now = self.hotkey();
        let icon = |n: Option<usize>| if n == now { "\u{E73E}" } else { "" };
        let mut items = vec![item(icon(None), "Off", "", Action::Hotkey(None))];
        items.extend((0..HOTKEYS.len()).map(|n| item(icon(Some(n)), HOTKEYS[n], "", Action::Hotkey(Some(n)))));
        self.open_menu(Menu::Quick, items, (106.0, self.view.size.1 - 12.0));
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
            None => {
                let file = file.to_string();
                self.trashed = self.store.trashed();
                match self.trashed.iter().position(|t| t.file == file) {
                    Some(n) => self.open_deleted(n),
                    None => self.error = Some("That page no longer exists".into()),
                }
            }
        }
    }

    // ------------------------------------------------------------ trash

    /// Offers what can be done with a deleted page.
    fn open_deleted(&mut self, n: usize) {
        let title = page_name(&self.trashed[n].title);
        let inside = with_subpages(self.trashed[n].inside);
        let items = vec![
            item("\u{E7A7}", &format!("Restore “{title}”"), &inside, Action::Restore(n)),
            item("\u{E74D}", "Delete forever…", "", Action::AskPurge(Some(n))),
        ];
        self.open_centered(items);
    }

    fn ask_purge(&mut self, n: Option<usize>) {
        let what = match n {
            Some(n) => format!("Delete “{}” forever", page_name(&self.trashed[n].title)),
            None => "Delete everything forever".into(),
        };
        let count = match n {
            Some(n) => with_subpages(self.trashed[n].inside),
            None if self.trashed.len() == 1 => "1 page".into(),
            None => format!("{} pages", self.trashed.len()),
        };
        let items = vec![item("\u{E711}", "Cancel", "", Action::Cancel), item("\u{E74D}", &what, &count, Action::Purge(n))];
        self.open_centered(items);
    }

    /// Opens a short menu where the search box would be.
    fn open_centered(&mut self, items: Vec<Item>) {
        let (w, h) = self.view.size;
        self.open_menu(Menu::Page, items, ((w - 284.0) / 2.0, h * 0.14));
    }

    fn restore(&mut self, n: usize) {
        if !self.save() {
            return;
        }
        let front = self.store.pages[self.page].file.clone();
        let restored = self.store.restore(&self.trashed, n);
        self.page = self.store.index(&front).unwrap_or(self.page);
        match restored {
            Ok(file) => {
                if let Some(i) = self.store.index(&file) {
                    self.open_page(i);
                }
            }
            Err(e) => self.error = Some(format!("Could not restore the page: {e}")),
        }
    }

    fn purge(&mut self, n: Option<usize>) {
        // What is on screen may show a picture that is otherwise only on a page about to go.
        if !self.save() {
            return;
        }
        let done = self.store.purge(&self.trashed, n);
        self.open_search(Menu::Trash);
        if let Err(e) = done {
            self.error = Some(format!("Could not delete everything: {e}"));
        }
    }

    // ------------------------------------------------------------ updates

    /// Looks for a new version once a day, unless that is turned off.
    pub fn check_daily(&mut self) {
        if self.panel.is_none() && self.store.get("updates") != Some("off") {
            let last = self.store.get("checked").and_then(|t| t.parse().ok());
            self.updates.check_daily(last);
        }
    }

    /// Takes in news about a check or download.
    pub fn updates_changed(&mut self) {
        if self.updates.poll() {
            self.store.set("checked", update::now());
        }
        // Everything is ready: save, put the new exe in place and start it.
        if self.updates.state == State::Ready {
            if !self.save() {
                self.updates.state = State::Failed("Your page could not be saved, so nothing was updated".into());
            } else if self.updates.swap() {
                let version = self.updates.found().map_or(String::new(), |f| f.0.clone());
                self.store.set("updated", version);
                self.restart = true;
                self.request = Some(Request::Close);
            }
        }
    }

    fn open_updates(&mut self) {
        self.popup = None;
        self.panel = Some(0.0);
        if self.updates.found().is_none() {
            self.updates.check();
        }
    }

    /// The main button of the panel.
    fn update_step(&mut self) {
        if self.updates.found().is_some() {
            self.updates.download();
        } else {
            self.updates.check();
        }
    }

    fn panel(&self) -> Option<Panel> {
        let scroll = self.panel?;
        let mut notes = update::CHANGELOG.to_string();
        let mut title = format!("SlashPad {}", update::VERSION);
        let mut button = Some("Check for updates");
        let mut progress = None;
        if let Some((version, new)) = self.updates.found() {
            title = format!("SlashPad {version} is available");
            notes = new.clone();
            button = Some("Update now");
        }
        let status = match &self.updates.state {
            State::Idle => String::new(),
            State::Checking => "Checking for updates…".into(),
            State::Latest => "You have the latest version".into(),
            State::Available => format!("You have {}. SlashPad restarts to finish.", update::VERSION),
            State::Downloading(percent) => {
                progress = Some(*percent);
                format!("Downloading… {percent}%")
            }
            State::Ready => "Restarting…".into(),
            State::Failed(e) => {
                button = Some("Try again");
                e.clone()
            }
            State::Updated => "Updated. Here is what is new.".into(),
        };
        if self.updates.busy() {
            button = None;
        }
        // The heading of the file itself says nothing here.
        let page = markdown::from_page(&format!("# \n\n{}", notes.trim_start_matches("# Changelog")));
        let small = |b: Rc<Block>| {
            let mut b = Rc::unwrap_or_clone(b);
            if matches!(b.kind, Kind::H1 | Kind::H2) {
                b.kind = Kind::H3;
            }
            Rc::new(b)
        };
        Some(Panel {
            title,
            status,
            bad: matches!(self.updates.state, State::Failed(_)),
            button,
            progress,
            notes: page.into_iter().skip(1).filter(|b| !b.text.is_empty()).map(small).collect(),
            scroll,
            auto: self.store.get("updates") != Some("off"),
        })
    }

    fn scroll_panel(&mut self, by: f32) {
        if let Some(at) = &mut self.panel {
            *at = (*at + by).clamp(0.0, self.view.panel_max());
        }
    }

    // ------------------------------------------------------------ find and replace

    fn finding(&self) -> bool {
        self.find.as_ref().is_some_and(|f| f.focus)
    }

    fn open_find(&mut self, more: bool) {
        let picked = self.ed.selection().filter(|(a, z)| a.b == z.b && !self.finding());
        let picked = picked.map(|(a, z)| self.ed.block(a.b).text[a.c..z.c].iter().map(|c| c.c).collect::<String>());
        let f = self.find.get_or_insert_default();
        if let Some(text) = picked.filter(|t| !t.contains(['\n', '\t', table::BREAK])) {
            f.query = text;
        }
        f.more |= more;
        (f.focus, f.in_with, f.all) = (true, false, true);
        self.view.bar = f.height();
    }

    fn close_find(&mut self) {
        self.find = None;
        self.view.bar = 0.0;
    }

    fn found(&self) -> Vec<(usize, usize, usize)> {
        self.find.as_ref().map_or(Vec::new(), |f| self.ed.find(&f.query))
    }

    fn show_found(&mut self, (i, a, z): (usize, usize, usize)) {
        self.ed.show(pos(i, a), pos(i, z));
        self.goal_x = None;
        self.view.layout(&self.ed, self.side());
        self.view.center(self.ed.caret);
    }

    /// Follows the search text while it is being typed, from where the last match began.
    fn find_changed(&mut self) {
        let from = self.ed.caret.min(self.ed.anchor);
        let found = self.found();
        match found.iter().find(|h| pos(h.0, h.1) >= from).or(found.first()) {
            Some(&hit) => self.show_found(hit),
            None => self.ed.move_to(from, false),
        }
    }

    /// Goes to the next match or the one before, around the ends of the page.
    fn find_step(&mut self, back: bool) {
        let (a, z) = (self.ed.caret.min(self.ed.anchor), self.ed.caret.max(self.ed.anchor));
        let found = self.found();
        let hit = if back {
            found.iter().rev().find(|h| pos(h.0, h.2) <= a).or(found.last())
        } else {
            found.iter().find(|h| pos(h.0, h.1) >= z).or(found.first())
        };
        if let Some(&hit) = hit {
            self.show_found(hit);
        }
    }

    fn replace(&mut self, all: bool) {
        let Some(with) = self.find.as_ref().map(|f| f.with.clone()) else { return };
        let found = self.found();
        if all {
            self.ed.replace(&found, &with);
            return self.after_edit();
        }
        let here = self.ed.selection();
        if let Some(&hit) = found.iter().find(|h| here == Some((pos(h.0, h.1), pos(h.0, h.2)))) {
            self.ed.replace(&[hit], &with);
            self.after_edit();
        }
        self.find_step(false);
    }

    /// Changes the text field of the find bar that is in use.
    fn find_edit(&mut self, change: impl FnOnce(&mut String)) {
        let Some(f) = &mut self.find else { return };
        if f.all {
            f.field().clear();
            f.all = false;
        }
        change(f.field());
        if !f.in_with {
            self.find_changed();
        }
    }

    fn find_key(&mut self, key: VIRTUAL_KEY, m: Mods) -> bool {
        let ctrl = m.ctrl && !m.alt;
        let Some(f) = &mut self.find else { return false };
        match key {
            VK_ESCAPE => self.close_find(),
            VK_RETURN if f.in_with => self.replace(false),
            VK_RETURN | VK_F3 => self.find_step(m.shift),
            VK_TAB if !ctrl => {
                f.in_with = f.more && !f.in_with;
                f.all = true;
            }
            VK_BACK => {
                let whole = f.all || ctrl;
                self.find_edit(|t| t.truncate(if whole { 0 } else { t.char_indices().last().map_or(0, |c| c.0) }));
            }
            VK_DELETE if f.all => self.find_edit(|_| {}),
            VK_LEFT | VK_RIGHT if m.alt && !m.ctrl => return self.edit_key(key, m),
            VK_LEFT | VK_RIGHT | VK_HOME | VK_END => f.all = false,
            VK_A if ctrl => f.all = true,
            VK_V if ctrl => {
                if let Some(text) = self.clipboard_line() {
                    self.find_edit(|t| t.push_str(&text));
                }
            }
            VK_K if ctrl => self.open_search(Menu::Search { tab: false }),
            // These would change the page behind the field.
            VK_B | VK_C | VK_D | VK_E | VK_I | VK_U | VK_X if ctrl => {}
            _ if ctrl && m.shift && ((VK_0.0..=VK_8.0).contains(&key.0) || key == VK_S) => {}
            _ if ctrl && !matches!(key, VK_UP | VK_DOWN | VK_DELETE | VK_PRIOR | VK_NEXT) => return self.edit_key(key, m),
            _ => return false,
        }
        true
    }

    /// Clipboard text for a field that holds a single line.
    fn clipboard_line(&self) -> Option<String> {
        clipboard::read(self.hwnd).map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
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
        if !self.side() || x > SIDEBAR_W + 24.0 {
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
        let now = SystemTime::now();
        // Innermost first, so a failure halfway never leaves subpages without their page.
        for file in files.iter().rev() {
            if let Err(e) = self.store.index(file).map_or(Ok(()), |k| self.store.trash(k, now)) {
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
            Menu::Url => "Paste or type a web address…",
            Menu::About(_) => "Describe this picture…",
            Menu::Trash => "Search deleted pages…",
            _ => "",
        };
        let empty = match menu {
            Menu::Url => "An address looks like example.com",
            Menu::Trash => "No deleted pages here",
            _ => "No pages found",
        };
        let search = (!prompt.is_empty()).then(String::new);
        self.popup = Some((menu, Popup { items, sel: 0, scroll: 0, anchor, search, prompt, empty }));
    }

    fn caret_anchor(&mut self) -> (f32, f32) {
        self.view.layout(&self.ed, self.side());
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
        if matches!(menu, Menu::Url | Menu::Trash | Menu::About(_)) {
            let items = match menu {
                Menu::Url => self.link_items(query),
                Menu::About(_) if query.is_empty() => vec![item("\u{E711}", "No description", "", Action::SetAbout)],
                Menu::About(_) => vec![item("\u{E73E}", "Show below the picture", "", Action::SetAbout)],
                _ => self.trash_items(query),
            };
            if let Some((_, p)) = &mut self.popup {
                (p.items, p.sel, p.scroll) = (items, 0, 0);
            }
            return;
        }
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

    fn link_items(&self, query: &str) -> Vec<Item> {
        let mut items = Vec::new();
        if let Some(url) = web_address(query) {
            items.push(item("\u{E71B}", "Link to", &url, Action::SetLink));
        } else if let Some(url) = self.ed.selected_link().filter(|_| query.is_empty()) {
            items.push(item("\u{E8A7}", "Open link", &url, Action::OpenLink));
            items.push(item("\u{E711}", "Remove link", "", Action::Unlink));
        }
        items
    }

    fn trash_items(&mut self, query: &str) -> Vec<Item> {
        self.trashed = self.store.trashed();
        let q = query.to_lowercase();
        let mut items = Vec::new();
        for (n, t) in self.trashed.iter().enumerate() {
            let named = !t.title.is_empty() && t.title.to_lowercase().contains(&q);
            let mut hint = [ago(t.when), with_subpages(t.inside)].join(" ").trim().to_string();
            if !named {
                // Tell pages apart by their text when the name does not help.
                let blocks = self.store.read_trashed(&t.file).map(|s| markdown::from_page(&s)).unwrap_or_default();
                let mut lines = blocks.iter().skip(1).map(|b| b.plain().replace(['\n', '\t', table::BREAK], " ")).filter(|l| !l.trim().is_empty());
                match lines.find(|l| l.to_lowercase().contains(&q)) {
                    Some(line) => hint = line,
                    None if q.is_empty() => {}
                    None => continue,
                }
            }
            items.push(item("\u{E7C3}", page_name(&t.title), &hint, Action::Deleted(n)));
        }
        if query.is_empty() && !items.is_empty() {
            items.push(item("\u{E74D}", "Empty the trash…", "", Action::AskPurge(None)));
        }
        items
    }

    fn open_block_menu(&mut self, i: usize, anchor: (f32, f32)) {
        let mut items = vec![
            item("\u{E74D}", "Delete", "", Action::DeleteBlock),
            item("\u{E8C8}", "Duplicate", "Ctrl+D", Action::Duplicate),
        ];
        if let Some((file, width, _)) = self.ed.block(i).image() {
            items.push(item("\u{E70F}", "Edit description…", "", Action::AskAbout));
            if picture::size(&self.store.dir.join(file)).is_some() {
                items.push(item("\u{E8A7}", "Open picture", "Double-click", Action::OpenPicture));
            }
            if width > 0 {
                items.push(item("\u{E740}", "Original size", "", Action::OwnSize));
            }
        }
        if self.ed.block(i).kind == Kind::Table {
            // These are about the cell with the caret, so without one only growing makes sense.
            if let Some(cell) = self.ed.cell(self.ed.caret).filter(|_| self.ed.caret.b == i) {
                items.extend([
                    item("\u{E74A}", "Insert row above", "", Action::Table(TableOp::RowAbove)),
                    item("\u{E74B}", "Insert row below", "", Action::Table(TableOp::RowBelow)),
                    item("\u{E72B}", "Insert column left", "", Action::Table(TableOp::ColumnLeft)),
                    item("\u{E72A}", "Insert column right", "", Action::Table(TableOp::ColumnRight)),
                    item("\u{E738}", "Delete row", "", Action::Table(TableOp::DeleteRow)),
                    item("\u{E738}", "Delete column", "", Action::Table(TableOp::DeleteColumn)),
                ]);
                let now = self.ed.block(i).lang.chars().nth(cell.col);
                for (icon, title, to) in [("\u{E8E4}", "Align left", 'l'), ("\u{E8E3}", "Align center", 'c'), ("\u{E8E2}", "Align right", 'r')] {
                    items.push(item(icon, title, if now == Some(to) { "✓" } else { "" }, Action::Table(TableOp::Align(to))));
                }
            }
            items.push(item("Aa", "Text", "Turn into", Action::Turn(Kind::Text)));
        } else if !self.ed.block(i).kind.is_solid() {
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
            (Menu::Slash(at), Action::PickPicture) => {
                self.ed.select(at, self.ed.caret);
                self.ed.delete_selection();
                self.request = Some(Request::PickPictures);
            }
            (Menu::Block(i), Action::AskAbout) => {
                let about = self.ed.block(i).image().map_or(String::new(), |p| p.2.to_string());
                self.open_search(Menu::About(i));
                if let Some((_, p)) = &mut self.popup {
                    p.search = Some(about);
                }
                self.update_search();
            }
            (Menu::About(i), Action::SetAbout) => {
                let about = p.search.unwrap_or_default().trim().to_string();
                self.ed.set_about(i, &about);
            }
            (Menu::Block(i), Action::OpenPicture) => self.open_picture(i),
            (Menu::Block(i), Action::OwnSize) => self.ed.set_width(i, 0),
            (Menu::Block(i), Action::Table(op)) => self.ed.table_op(i, op),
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
            (Menu::Url, Action::SetLink) => {
                let url = p.search.as_deref().and_then(web_address);
                self.ed.set_link(url.as_deref());
            }
            (Menu::Url, Action::Unlink) => self.ed.set_link(None),
            (Menu::Url, Action::OpenLink) => {
                if let Some(url) = self.ed.selected_link() {
                    shell_open(&url);
                }
            }
            (_, Action::Small) => self.request = Some(Request::Small),
            (_, Action::Autostart) => self.request = Some(Request::Autostart),
            (_, Action::OnTop) => self.toggle_on_top(),
            (_, Action::AskHotkey) => self.open_hotkeys(),
            (_, Action::Hotkey(n)) => self.store.set("hotkey", n.map_or("", |n| HOTKEYS[n])),
            (_, Action::Deleted(n)) => self.open_deleted(n),
            (_, Action::Restore(n)) => self.restore(n),
            (_, Action::AskPurge(n)) => self.ask_purge(n),
            (_, Action::Purge(n)) => self.purge(n),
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
        if c.is_control() || self.panel.is_some() {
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
        if self.finding() {
            return self.find_edit(|t| t.push(c));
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
        self.view.layout(&self.ed, self.side());
        self.view.reveal(self.ed.caret);
    }

    /// Whether typing goes to a popup's search box.
    fn searching(&self) -> bool {
        self.popup.as_ref().is_some_and(|p| p.1.search.is_some())
    }

    /// Returns whether the key was used.
    pub fn on_key(&mut self, key: VIRTUAL_KEY, m: Mods) -> bool {
        self.caret_on = true;
        self.tip = false;
        if key == VK_ESCAPE && matches!(self.drag, Drag::Page { .. } | Drag::Block { .. } | Drag::Resize { .. }) {
            self.drag = Drag::None;
            self.view.resizing = None;
            return true;
        }
        if self.panel.is_some() {
            match key {
                VK_ESCAPE => self.panel = None,
                VK_RETURN => self.update_step(),
                VK_UP => self.scroll_panel(-50.0),
                VK_DOWN => self.scroll_panel(50.0),
                VK_PRIOR => self.scroll_panel(-300.0),
                VK_NEXT => self.scroll_panel(300.0),
                _ => return false,
            }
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
                VK_V if self.searching() && m.ctrl && !m.alt => {
                    if let (Some(text), Some((_, Popup { search: Some(q), .. }))) = (self.clipboard_line(), &mut self.popup) {
                        q.push_str(&text);
                        self.update_search();
                    }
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
        if self.finding() {
            return self.find_key(key, m);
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
                self.view.layout(&self.ed, self.side());
                let x = *self.goal_x.get_or_insert(self.view.caret_rect(caret).x);
                let steps = if matches!(key, VK_UP | VK_DOWN) { 1 } else { (self.view.size.1 / 32.0) as usize };
                let mut to = caret;
                for _ in 0..steps.max(1) {
                    to = self.view.vertical(to, x, matches!(key, VK_DOWN | VK_NEXT));
                }
                self.ed.move_to(to, m.shift);
            }
            VK_HOME | VK_END => {
                self.view.layout(&self.ed, self.side());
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
            VK_ESCAPE if self.find.is_some() => self.close_find(),
            VK_ESCAPE if self.is_small() && self.ed.selection().is_none() => {
                self.request = Some(Request::Close);
                return true;
            }
            VK_ESCAPE => self.ed.move_to(caret, false),
            VK_F3 => {
                if self.find.is_some() {
                    self.find_step(m.shift);
                } else {
                    self.open_find(false);
                }
                return true;
            }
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
            VK_J => {
                self.open_today(false);
                return true;
            }
            VK_M => {
                self.request = Some(if self.is_small() { Request::Expand } else { Request::Small });
                return true;
            }
            VK_W if self.is_small() => {
                self.request = Some(Request::Close);
                return true;
            }
            VK_F | VK_H => {
                self.open_find(key == VK_H);
                return true;
            }
            VK_K if self.ed.can_link() => self.open_search(Menu::Url),
            VK_K if self.ed.selection().is_none() && self.ed.typing_link() != 0 => {
                if let Some((a, z, _)) = self.ed.link_around(self.ed.caret) {
                    self.ed.select(a, z);
                    self.open_search(Menu::Url);
                }
            }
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

    fn selected(&self) -> Blocks {
        self.ed.copy().into_iter().map(Rc::new).collect()
    }

    fn copy(&mut self) {
        let blocks = self.ed.copy();
        if blocks.is_empty() {
            return;
        }
        let shared = self.selected();
        let text = markdown::to_clipboard(&shared);
        if clipboard::write(self.hwnd, &text) {
            self.copied = Some((text, blocks));
        } else {
            self.error = Some("Could not reach the clipboard".into());
        }
    }

    fn paste(&mut self, plain: bool) {
        // Spreadsheets offer a picture of the cells as well, so text comes first.
        if let Some(text) = clipboard::read(self.hwnd).filter(|t| !t.is_empty()) {
            return self.paste_text(&text, plain);
        }
        match clipboard::pictures(self.hwnd) {
            Some(Pictures::Files(files)) => self.add_files(&files),
            Some(Pictures::Png(bytes)) => {
                let added = self.store.add_picture("png", |to| fs::write(to, bytes));
                self.show_added(added);
            }
            None => {}
        }
    }

    // ------------------------------------------------------------ pictures

    /// Copies pictures into our own folder and shows them at the caret.
    pub fn add_files(&mut self, files: &[PathBuf]) {
        for from in files {
            let added = picture::ending(from).and_then(|end| self.store.add_picture(&end, |to| fs::copy(from, to).map(drop)));
            self.show_added(added);
        }
    }

    fn show_added(&mut self, added: std::io::Result<String>) {
        match added {
            Ok(file) => {
                self.ed.insert_picture(&file);
                self.after_edit();
            }
            Err(e) => self.error = Some(format!("Could not add the picture: {e}")),
        }
    }

    /// Files dropped on the window go where they were let go.
    pub fn drop_files(&mut self, files: &[PathBuf], x: f32, y: f32) {
        self.popup = None;
        self.panel = None;
        if self.view.hit(x, y) != Some(Hit::Chrome) && !self.view.below_last_row(y) {
            self.ed.move_to(self.view.text_at(x, y), false);
        }
        self.add_files(files);
    }

    fn open_picture(&mut self, i: usize) {
        if let Some((file, ..)) = self.ed.block(i).image() {
            // Only what really is a picture, whatever its name says.
            let path = self.store.dir.join(file.replace('/', "\\"));
            if picture::size(&path).is_some() {
                shell_open(&path.to_string_lossy());
            }
        }
    }

    pub fn paste_text(&mut self, text: &str, plain: bool) {
        let ours = self.copied.as_ref().filter(|(t, _)| t == text && !plain);
        let raw = matches!(self.ed.block(self.ed.caret.b).kind, Kind::Code | Kind::Title);
        let url = text.trim();
        if !plain && is_url(url) && self.ed.can_link() && !is_url(&markdown::to_clipboard(&self.selected())) {
            // An address pasted over some words makes them a link.
            self.ed.set_link(Some(url));
        } else if let Some((_, blocks)) = ours {
            self.ed.paste(blocks.clone());
        } else if let Some(table) = table::from_tabs(text).filter(|t| !raw && !plain && t.text.len() < 200_000) {
            self.ed.paste(vec![table]);
        } else if raw || !text.trim_end().contains('\n') {
            let line = text.trim_end_matches('\n');
            if !raw && !plain && line.contains("](http") {
                self.ed.paste(vec![markdown::from_line(line)]);
            } else {
                self.ed.insert_text(if raw { text } else { line });
            }
        } else if plain {
            self.ed.paste(text.lines().map(|l| Block::new(Kind::Text, 0, l)).collect());
        } else {
            self.ed.paste(markdown::from_clipboard(text));
        }
    }

    // ------------------------------------------------------------ mouse

    /// The mouse has not moved to anything else for a moment.
    pub fn show_tip(&mut self) {
        let now = self.mouse.and_then(|(x, y)| self.view.hit(x, y));
        self.tip = now.is_some() && now == self.resting;
        // Some buttons only appear once the mouse is near them.
        self.tip_wait = !self.tip && now.is_some();
        self.resting = now;
    }

    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        if self.mouse != Some((x, y)) {
            let hit = self.view.hit(x, y);
            if hit != self.resting {
                // Going from one button to the next, there is no need to wait again.
                self.tip &= hit.is_some();
                self.tip_wait = hit.is_some() && !self.tip;
                self.resting = hit;
            }
        }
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
                if y < self.view.top() + 10.0 {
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
            Drag::Resize { i, from, was, w } => {
                if w.is_some() || (x - *from).abs() > 3.0 {
                    let to = (*was + x - *from).clamp(PICTURE_MIN, self.view.picture_room(*i)).round();
                    *w = Some(to);
                    self.view.resizing = Some((*i, to));
                }
            }
            Drag::Page { .. } | Drag::Button(_) | Drag::None => {}
        }
    }

    pub fn on_mouse_leave(&mut self) {
        self.mouse = None;
        self.resting = None;
        self.tip = false;
    }

    /// `time` is in milliseconds and only used to recognise double clicks.
    pub fn on_mouse_down(&mut self, x: f32, y: f32, m: Mods, time: u32) {
        self.mouse = Some((x, y));
        self.tip = false;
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
        if self.panel.is_some() {
            match hit {
                Some(Hit::UpdateNow) => self.update_step(),
                Some(Hit::AutoCheck) => {
                    let on = self.store.get("updates") == Some("off");
                    self.store.set("updates", if on { "on" } else { "off" });
                }
                Some(Hit::Releases) => shell_open("https://github.com/muhakbarcom/slash-pad/releases/latest"),
                Some(Hit::Chrome) if self.view.in_panel(x, y) => {}
                _ => self.panel = None,
            }
            return;
        }
        if let Some(f) = &mut self.find {
            f.focus = match hit {
                Some(Hit::FindField(_) | Hit::FindStep(_) | Hit::FindMore | Hit::Replace(_)) => true,
                Some(Hit::Chrome) => f.focus,
                _ => false,
            };
        }
        match hit {
            Some(Hit::FindField(with)) => {
                if let Some(f) = &mut self.find {
                    (f.in_with, f.all) = (with, n > 1);
                }
            }
            Some(Hit::FindStep(back)) => self.find_step(back),
            Some(Hit::FindMore) => {
                if let Some(f) = &mut self.find {
                    f.more = !f.more;
                    (f.in_with, f.all) = (f.more, true);
                    self.view.bar = f.height();
                }
            }
            Some(Hit::FindClose) => self.close_find(),
            Some(Hit::Replace(all)) => self.replace(all),
            Some(Hit::MakeLink) => self.open_search(Menu::Url),
            Some(Hit::Updates) => self.open_updates(),
            Some(Hit::Trash) => self.open_search(Menu::Trash),
            Some(Hit::Today) => self.open_today(m.ctrl),
            Some(Hit::Quick) => self.open_quick(),
            Some(Hit::Pin) => self.toggle_on_top(),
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
                let inside = with_subpages(self.store.subtree(i).len() - 1);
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
            Some(hit @ (Hit::Minimize | Hit::Maximize | Hit::Close | Hit::Expand)) => self.drag = Drag::Button(hit),
            Some(Hit::Style(bit)) => self.ed.toggle_style(bit),
            Some(Hit::Flip(i)) => {
                self.ed.flip(i);
            }
            Some(Hit::Picture(i) | Hit::Resize(i)) if n == 2 => self.open_picture(i),
            Some(Hit::Picture(i)) => self.ed.move_to(pos(i, 0), m.shift),
            Some(Hit::Resize(i)) => {
                self.ed.move_to(pos(i, 0), false);
                let was = self.view.picture_area(i).map_or(0.0, |r| r.w);
                self.drag = Drag::Resize { i, from: x, was, w: None };
            }
            Some(Hit::AddRow(i)) => {
                self.ed.grow_table(i, false);
                self.after_edit();
            }
            Some(Hit::AddColumn(i)) => self.ed.grow_table(i, true),
            Some(Hit::Handle(i)) => self.drag = Drag::Block { i, from: (x, y), gap: None },
            Some(Hit::Plus(i)) => {
                if self.ed.block(i).kind == Kind::Text && self.ed.block(i).text.is_empty() {
                    self.ed.move_to(pos(i, 0), false);
                } else {
                    self.ed.new_block_below(i);
                }
                self.on_char('/');
            }
            // These are only there while the panel is, which is handled above.
            Some(Hit::UpdateNow | Hit::AutoCheck | Hit::Releases | Hit::PanelClose) => {}
            None => self.click_text(x, y, m, n),
        }
    }

    /// The two extra buttons on the side of many mice.
    pub fn on_side_button(&mut self, back: bool) {
        self.popup = None;
        self.panel = None;
        self.go(back);
    }

    /// Closes a tab, or opens a page in a new one, as in web browsers.
    pub fn on_middle_click(&mut self, x: f32, y: f32) {
        match self.view.hit(x, y) {
            _ if self.popup.is_some() || self.panel.is_some() => {}
            Some(Hit::Tab(n) | Hit::CloseTab(n)) => self.close_tab(n),
            Some(Hit::Page(i) | Hit::Crumb(i) | Hit::Child(i)) => self.open_in_new_tab(i),
            Some(Hit::Link(b)) => self.follow_link(b, true),
            _ => {}
        }
    }

    fn click_text(&mut self, x: f32, y: f32, m: Mods, n: u32) {
        if self.view.below_last_row(y) && !m.shift {
            // Clicking the empty space under the page continues writing there.
            return self.write_below();
        }
        let p = self.view.text_at(x, y);
        if m.ctrl {
            if let Some((_, _, url)) = self.ed.link_around(p) {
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
                    Hit::Expand => Request::Expand,
                    _ => Request::Close,
                });
            }
            Drag::Resize { i, w: Some(w), .. } => {
                let file = self.ed.block(i).image().map_or(String::new(), |p| p.0.to_string());
                // Back at its own size, it needs no width of its own.
                let own = (w - self.view.picture_own(&file)).abs() < 3.0;
                self.ed.set_width(i, if own { 0 } else { w as u32 });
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
        self.tip = false;
        if self.panel.is_some() {
            self.scroll_panel(-notches * 60.0);
        } else if let Some((_, p)) = &mut self.popup {
            let max = p.items.len().saturating_sub(POPUP_ROWS);
            p.scroll = (p.scroll as f32 - notches * 2.0).round().clamp(0.0, max as f32) as usize;
        } else if self.side() && x < SIDEBAR_W {
            let max = self.view.side_scroll_max(self.store.tree().len());
            self.side_scroll = (self.side_scroll - notches * 60.0).clamp(0.0, max);
        } else {
            self.view.scroll_by(-notches * 90.0);
        }
    }

    /// Whether this point should behave like a title bar: drag, double click, snap.
    pub fn is_title_bar(&self, x: f32, y: f32) -> bool {
        y < self.view.title_bar() && self.popup.is_none() && self.panel.is_none() && self.drag == Drag::None && self.view.hit(x, y) == Some(Hit::Chrome)
    }

    pub fn cursor(&self) -> Cursor {
        let Some((x, y)) = self.mouse else { return Cursor::Arrow };
        match (self.drag, self.view.hit(x, y)) {
            (Drag::Text, _) => Cursor::Text,
            (Drag::Block { .. }, _) => Cursor::Hand,
            (Drag::Resize { .. }, _) | (_, Some(Hit::Resize(_))) => Cursor::Wide,
            (Drag::Tab { .. } | Drag::Page { moved: true, .. }, _) => Cursor::Arrow,
            (_, Some(Hit::Chrome | Hit::Minimize | Hit::Maximize | Hit::Close)) => Cursor::Arrow,
            (_, Some(Hit::FindField(_))) => Cursor::Text,
            (_, Some(_)) => Cursor::Hand,
            _ if self.popup.is_some() || self.panel.is_some() => Cursor::Arrow,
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

    /// Whether the side bar is showing. The small window has no room for it.
    fn side(&self) -> bool {
        self.sidebar && !self.is_small()
    }

    fn toggle_sidebar(&mut self) {
        if self.is_small() {
            return;
        }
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
        self.view.layout(&self.ed, self.side());
        let tree = self.store.tree();
        let found = self.found();
        let finding = self.finding();
        self.side_scroll = self.side_scroll.min(self.view.side_scroll_max(tree.len()));
        let tabs: Vec<usize> = self.tabs.iter().map(|t| self.store.index(&t.file).unwrap_or(self.page)).collect();
        let drop = match self.drag {
            Drag::Block { i, gap: Some(g), .. } => Some((i, g)),
            _ => None,
        };
        let panel = self.panel();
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
            panel: panel.as_ref(),
            newer: self.updates.found().is_some(),
            find: self.find.as_ref(),
            found: &found,
            can_link: self.ed.can_link(),
            blink: self.caret_on && self.focused,
            idle: self.drag == Drag::None,
            mouse: self.mouse,
            tip: self.tip,
            drop,
            page_drag: match self.drag {
                Drag::Page { i, moved: true, drop, .. } => Some((i, drop)),
                _ => None,
            },
            children: &children,
            caret: self.caret_on && self.focused && !self.searching() && !finding && panel.is_none(),
            toolbar: self.ed.selection().is_some() && self.drag == Drag::None && self.popup.is_none() && panel.is_none() && !finding,
            sidebar: self.side(),
            maximized: self.maximized,
            small: self.is_small(),
            on_top: self.on_top(),
            side_scroll: self.side_scroll,
            error: self.error.as_deref(),
        };
        self.view.paint(&scene)
    }
}

/// Today for a file name and for a title.
fn date() -> (String, String) {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let t = unsafe { GetLocalTime() };
    let (day, month) = (DAYS[t.wDayOfWeek as usize % 7], MONTHS[(t.wMonth as usize).clamp(1, 12) - 1]);
    (format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay), format!("{day}, {} {month} {}", t.wDay, t.wYear))
}

fn with_subpages(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "with 1 subpage".into(),
        n => format!("with {n} subpages"),
    }
}

fn ago(when: SystemTime) -> String {
    match when.elapsed().map_or(0, |t| t.as_secs() / 86_400) {
        0 => "today".into(),
        1 => "yesterday".into(),
        n => format!("{n} days ago"),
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
