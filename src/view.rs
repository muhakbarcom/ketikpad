//! Lays out and paints the window, and remembers what is clickable where.

use crate::canvas::{Align, Canvas, Color, Rect};
use crate::editor::{pos, Editor, Pos};
use crate::menu::Item;
use crate::model::*;
use crate::picture;
use crate::table::{self, Cell};
use crate::store::{Branch, Store};
use std::{cell::RefCell, collections::HashMap, path::PathBuf, rc::Rc};
use windows::{
    core::*,
    Win32::Graphics::{
        Direct2D::{ID2D1Bitmap, ID2D1SolidColorBrush},
        DirectWrite::*,
    },
};

pub const SIDEBAR_W: f32 = 240.0;
/// Tabs and window buttons.
pub const TABS_H: f32 = 44.0;
/// Tabs plus the row with the breadcrumb.
pub const HEADER_H: f32 = TABS_H + 38.0;
pub const POPUP_ROWS: usize = 9;
/// Height of each row of the find bar.
const FIND_H: f32 = 42.0;
const PAGE_W: f32 = 708.0;
const INDENT_W: f32 = 26.0;
const POPUP_ROW_H: f32 = 34.0;
const SIDE_ROW_H: f32 = 30.0;
const PAGES_TOP: f32 = 188.0;
/// The only bar of the small window.
const SMALL_H: f32 = 40.0;
/// Space for the caption above the list of subpages, and the height of each.
const CHILDREN_TOP: f32 = 46.0;
const CHILD_H: f32 = 31.0;
/// Width of each window button (minimize, maximize, close).
const CAPTION_W: f32 = 46.0;
/// Space around the text in a table's cell.
const CELL_X: f32 = 10.0;
const CELL_Y: f32 = 5.0;
/// Columns are at least this wide while there is room.
const CELL_W: f32 = 120.0;
/// The narrowest a picture can be made.
pub const PICTURE_MIN: f32 = 60.0;
const ABOUT_H: f32 = 24.0;

pub struct Theme {
    pub background: Color,
    text: Color,
    muted: Color,
    faint: Color,
    sidebar: Color,
    hover: Color,
    line: Color,
    panel: Color,
    box_fill: Color,
    code_fill: Color,
    code_text: Color,
    accent: Color,
    selection: Color,
    /// Behind the text found by the search in the page.
    found: Color,
}

pub const LIGHT: Theme = Theme {
    background: Color::hex(0xFFFFFF, 1.0),
    text: Color::hex(0x37352F, 1.0),
    muted: Color::hex(0x73726E, 1.0),
    faint: Color::hex(0x37352F, 0.38),
    sidebar: Color::hex(0xF7F7F5, 1.0),
    hover: Color::hex(0x37352F, 0.07),
    line: Color::hex(0x37352F, 0.13),
    panel: Color::hex(0xFFFFFF, 1.0),
    box_fill: Color::hex(0xF3F2EF, 1.0),
    code_fill: Color::hex(0x878378, 0.17),
    code_text: Color::hex(0xC7362F, 1.0),
    accent: Color::hex(0x2383E2, 1.0),
    selection: Color::hex(0x2383E2, 0.25),
    found: Color::hex(0xFFC400, 0.35),
};

pub const DARK: Theme = Theme {
    background: Color::hex(0x191919, 1.0),
    text: Color::hex(0xD6D6D4, 1.0),
    muted: Color::hex(0x9B9B99, 1.0),
    faint: Color::hex(0xFFFFFF, 0.34),
    sidebar: Color::hex(0x202020, 1.0),
    hover: Color::hex(0xFFFFFF, 0.07),
    line: Color::hex(0xFFFFFF, 0.13),
    panel: Color::hex(0x272727, 1.0),
    box_fill: Color::hex(0x252525, 1.0),
    code_fill: Color::hex(0xFFFFFF, 0.10),
    code_text: Color::hex(0xF07F78, 1.0),
    accent: Color::hex(0x3B94EA, 1.0),
    selection: Color::hex(0x2383E2, 0.42),
    found: Color::hex(0xFFC400, 0.28),
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Page(usize),
    PageMenu(usize),
    /// Show or hide the subpages in the side bar.
    PageToggle(usize),
    Subpage(usize),
    Tab(usize),
    CloseTab(usize),
    /// The link to a page in this block.
    Link(usize),
    /// A subpage listed below the text.
    Child(usize),
    NewTab,
    Back,
    Forward,
    Crumb(usize),
    /// The breadcrumb's "…", standing for pages that did not fit.
    MoreCrumbs,
    NewPage,
    Search,
    Theme,
    Folder,
    Trash,
    Today,
    /// The menu about the small window, and that window's own buttons.
    Quick,
    Pin,
    Expand,
    /// The panel about versions, and what can be pressed in it.
    Updates,
    UpdateNow,
    AutoCheck,
    Releases,
    PanelClose,
    Sidebar,
    Minimize,
    Maximize,
    Close,
    /// Empty parts of the side bar, header or a popup: swallow the click.
    Chrome,
    Handle(usize),
    Plus(usize),
    Flip(usize),
    Picture(usize),
    /// The right edge of a picture.
    Resize(usize),
    /// The strips along the edges of a table.
    AddRow(usize),
    AddColumn(usize),
    PopupRow(usize),
    Style(u8),
    /// Turn the selected text into a link.
    MakeLink,
    /// A text field of the find bar; `true` is the one for the replacement.
    FindField(bool),
    /// Next match, or the previous one.
    FindStep(bool),
    /// Show or hide the replacement row.
    FindMore,
    FindClose,
    /// Replace this match, or every one.
    Replace(bool),
}

/// The panel about this version, newer ones, and what changed.
pub struct Panel {
    pub title: String,
    pub status: String,
    /// The status is a problem.
    pub bad: bool,
    /// What the main button says, if there is anything to do.
    pub button: Option<&'static str>,
    /// How far a download is, in percent.
    pub progress: Option<u32>,
    pub notes: Blocks,
    pub scroll: f32,
    /// Whether the app checks by itself.
    pub auto: bool,
}

/// Finding and replacing inside the open page.
#[derive(Default)]
pub struct Find {
    pub query: String,
    pub with: String,
    /// Whether the row for the replacement shows.
    pub more: bool,
    /// Whether typing goes to the bar instead of the page, and to which of its fields.
    pub focus: bool,
    pub in_with: bool,
    /// The whole field is selected, so typing starts it afresh.
    pub all: bool,
}

impl Find {
    pub fn field(&mut self) -> &mut String {
        if self.in_with { &mut self.with } else { &mut self.query }
    }

    pub fn height(&self) -> f32 {
        if self.more { FIND_H * 2.0 } else { FIND_H }
    }
}

/// A list of commands floating over the page.
pub struct Popup {
    pub items: Vec<Item>,
    pub sel: usize,
    pub scroll: usize,
    /// Where it hangs: below this point, or above it when there is no room.
    pub anchor: (f32, f32),
    /// Text of the search box; `None` hides the box.
    pub search: Option<String>,
    /// Shown in the empty search box.
    pub prompt: &'static str,
    /// Shown when there is nothing to pick.
    pub empty: &'static str,
}

/// Which part of a side bar row a dragged page is over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Above,
    Into,
    Below,
}

/// Where a page dragged in the side bar would go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideDrop {
    pub parent: Option<usize>,
    pub before: Option<usize>,
    /// Row, part and nesting to show it at.
    pub row: usize,
    pub part: Part,
    pub depth: usize,
}

/// Everything needed to paint one frame.
pub struct Scene<'a> {
    pub ed: &'a Editor,
    pub store: &'a Store,
    pub page: usize,
    /// Side bar rows.
    pub tree: &'a [Branch],
    /// The page in every tab, and which tab is in front.
    pub tabs: &'a [usize],
    pub tab: usize,
    /// Left edge of the front tab while it is being dragged.
    pub tab_x: Option<f32>,
    /// Whether the front tab has pages to go back or forward to.
    pub back: bool,
    pub forward: bool,
    pub popup: Option<&'a Popup>,
    pub panel: Option<&'a Panel>,
    /// A newer version is waiting to be installed.
    pub newer: bool,
    pub find: Option<&'a Find>,
    /// What the find bar has found.
    pub found: &'a [(usize, usize, usize)],
    /// Whether the selected text can become a link.
    pub can_link: bool,
    pub mouse: Option<(f32, f32)>,
    /// The mouse has rested on something long enough to say what it is.
    pub tip: bool,
    /// Block being dragged and the gap it would land in, as a visible-row index.
    pub drop: Option<(usize, usize)>,
    /// Page being dragged in the side bar, and where it would go.
    pub page_drag: Option<(usize, Option<SideDrop>)>,
    /// Subpages the text does not link to.
    pub children: &'a [usize],
    pub caret: bool,
    /// Whether a blinking caret is in its visible half.
    pub blink: bool,
    pub toolbar: bool,
    /// No mouse button is doing anything.
    pub idle: bool,
    pub sidebar: bool,
    pub small: bool,
    pub maximized: bool,
    /// The window stays above others.
    pub on_top: bool,
    pub side_scroll: f32,
    pub error: Option<&'a str>,
}

impl Scene<'_> {
    /// A page's name, up to date even while its title is being typed.
    fn name(&self, i: usize) -> String {
        let live = (i == self.page).then(|| self.ed.block(0).plain());
        page_name(live.as_deref().unwrap_or(&self.store.pages[i].title)).to_string()
    }
}

/// The laid out text of one block.
pub struct TextBox {
    layout: IDWriteTextLayout,
    /// UTF-16 offset of every character, plus the total length.
    offsets: Vec<u32>,
    /// First UTF-16 offset, top and height of every wrapped line.
    lines: Vec<(u32, f32, f32)>,
    pub height: f32,
    /// A table's cells; the fields above are only stand-ins then.
    grid: Option<Grid>,
}

/// The cells of a table, and the lines between them.
struct Grid {
    cells: Vec<(Cell, TextBox)>,
    xs: Vec<f32>,
    ys: Vec<f32>,
}

impl Grid {
    fn at(&self, c: usize) -> &(Cell, TextBox) {
        self.cells.iter().find(|(cell, _)| c <= cell.end).unwrap_or(&self.cells[self.cells.len() - 1])
    }

    fn area(&self, cell: &Cell) -> Rect {
        let (x, y) = (self.xs[cell.col], self.ys[cell.row]);
        Rect::new(x, y, self.xs[cell.col + 1] - x, self.ys[cell.row + 1] - y)
    }

    fn origin(&self, cell: &Cell) -> (f32, f32) {
        (self.xs[cell.col] + CELL_X, self.ys[cell.row] + CELL_Y)
    }

    fn hit(&self, x: f32, y: f32) -> usize {
        let find = |edges: &[f32], v: f32| edges[1..edges.len() - 1].partition_point(|&e| e <= v);
        let (col, row) = (find(&self.xs, x), find(&self.ys, y));
        let (cell, text) = &self.cells[row * (self.xs.len() - 1) + col];
        let (ox, oy) = self.origin(cell);
        cell.start + text.hit(x - ox, y - oy)
    }

    fn rects(&self, from: usize, to: usize) -> Vec<Rect> {
        let mut out = Vec::new();
        for (cell, text) in self.cells.iter().filter(|(c, _)| c.start <= to && c.end >= from) {
            if from <= cell.start && to >= cell.end && to - from > cell.end - cell.start {
                out.push(self.area(cell));
                continue;
            }
            let (ox, oy) = self.origin(cell);
            let (a, z) = (from.max(cell.start) - cell.start, to.min(cell.end) - cell.start);
            out.extend(text.rects(a, z).into_iter().map(|r| Rect::new(r.x + ox, r.y + oy, r.w, r.h)));
        }
        out
    }
}

impl TextBox {
    /// One line up or down from `c`, aiming for `x`; `None` where the block ends.
    fn step(&self, c: usize, x: f32, down: bool) -> Option<usize> {
        let Some(g) = &self.grid else {
            let (_, top, h) = self.caret(c);
            let y = if down { top + h + 1.0 } else { top - 1.0 };
            return (0.0..self.height).contains(&y).then(|| self.hit(x, y));
        };
        let (cell, text) = g.at(c);
        let (ox, _) = g.origin(cell);
        if let Some(to) = text.step(c - cell.start, x - ox, down) {
            return Some(cell.start + to);
        }
        let row = if down { cell.row + 1 } else { cell.row.checked_sub(1)? };
        let (next, text) = g.cells.iter().find(|(c, _)| (c.row, c.col) == (row, cell.col))?;
        Some(next.start + text.hit(x - ox, if down { 0.0 } else { text.height }))
    }

    /// Start or end of the wrapped line `c` is on.
    fn edge(&self, c: usize, end: bool) -> usize {
        if let Some(g) = &self.grid {
            let (cell, text) = g.at(c);
            return cell.start + text.edge(c - cell.start, end);
        }
        let (_, top, h) = self.caret(c);
        self.hit(if end { 1e6 } else { -1.0 }, top + h / 2.0)
    }

    /// Finds out where the lines are.
    fn measured(self) -> Result<Self> {
        unsafe {
            let mut m = DWRITE_TEXT_METRICS::default();
            self.layout.GetMetrics(&mut m)?;
            let mut found = vec![DWRITE_LINE_METRICS::default(); m.lineCount.max(1) as usize];
            let mut n = 0;
            self.layout.GetLineMetrics(Some(&mut found), &mut n)?;
            let (mut start, mut top) = (0, 0.0);
            let lines = found.iter().map(|l| {
                let line = (start, top, l.height);
                start += l.length;
                top += l.height;
                line
            });
            Ok(Self { lines: lines.collect(), height: m.height, ..self })
        }
    }

    fn line_of(&self, offset: u32) -> usize {
        self.lines.partition_point(|l| l.0 <= offset).saturating_sub(1)
    }

    /// x of the gap before character `c`, plus top and height of its line.
    fn caret(&self, c: usize) -> (f32, f32, f32) {
        if let Some(g) = &self.grid {
            let (cell, text) = g.at(c);
            let (x, y, h) = text.caret(c - cell.start);
            let (ox, oy) = g.origin(cell);
            return (x + ox, y + oy, h);
        }
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe {
            let _ = self.layout.HitTestTextPosition(self.offsets[c], false, &mut x, &mut y, &mut m);
        }
        let (_, top, height) = self.lines[self.line_of(self.offsets[c])];
        (x, top, height)
    }

    fn hit(&self, x: f32, y: f32) -> usize {
        if let Some(g) = &self.grid {
            return g.hit(x, y);
        }
        let line = self.lines.partition_point(|l| l.1 <= y).saturating_sub(1);
        let (_, top, height) = self.lines[line];
        let (mut trailing, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        unsafe {
            let _ = self.layout.HitTestPoint(x, top + height / 2.0, &mut trailing, &mut inside, &mut m);
        }
        let at = m.textPosition + if trailing.as_bool() { m.length } else { 0 };
        let c = self.offsets.partition_point(|&o| o < at).min(self.offsets.len() - 1);
        // The far end of a wrapped line is the start of the next one; stay on the line that was hit.
        if c > 0 && self.line_of(self.offsets[c]) > line {
            c - 1
        } else {
            c
        }
    }

    fn rects(&self, from: usize, to: usize) -> Vec<Rect> {
        if let Some(g) = &self.grid {
            return g.rects(from, to);
        }
        let (a, len) = (self.offsets[from], self.offsets[to] - self.offsets[from]);
        if len == 0 {
            return Vec::new();
        }
        let mut found = vec![DWRITE_HIT_TEST_METRICS::default(); 16];
        let mut n = 0;
        unsafe {
            if self.layout.HitTestTextRange(a, len, 0.0, 0.0, Some(&mut found), &mut n).is_err() {
                found.resize(n as usize, Default::default());
                if self.layout.HitTestTextRange(a, len, 0.0, 0.0, Some(&mut found), &mut n).is_err() {
                    return Vec::new();
                }
            }
        }
        found[..n as usize].iter().map(|m| Rect::new(m.left, m.top, m.width, m.height)).collect()
    }
}

/// A visible block placed on the page. Coordinates are relative to the top of the page.
pub struct Row {
    pub i: usize,
    pub y: f32,
    pub h: f32,
    x: f32,
    w: f32,
    text_x: f32,
    text_y: f32,
    line: f32,
    pub text: Rc<TextBox>,
    /// Size of the picture, in a row that shows one.
    pub picture: (f32, f32),
}

/// A picture file as far as it was needed until now.
struct Picture {
    /// In pixels; `None` when the file is missing or not a picture.
    size: Option<(u32, u32)>,
    /// Decoded for a certain width, or not decodable.
    bitmap: Option<(u32, Option<ID2D1Bitmap>)>,
}

struct Fonts {
    title: IDWriteTextFormat,
    h1: IDWriteTextFormat,
    h2: IDWriteTextFormat,
    h3: IDWriteTextFormat,
    body: IDWriteTextFormat,
    code: IDWriteTextFormat,
    label: IDWriteTextFormat,
    label_bold: IDWriteTextFormat,
    small: IDWriteTextFormat,
    list: IDWriteTextFormat,
    emoji: IDWriteTextFormat,
    icons: IDWriteTextFormat,
    icons_small: IDWriteTextFormat,
    icons_tiny: IDWriteTextFormat,
}

/// Where the tabs are: left edge, width of each, and the first one that shows.
#[derive(Clone, Copy, Default)]
struct Strip {
    x: f32,
    w: f32,
    first: usize,
}

pub struct View {
    canvas: Canvas,
    fonts: Fonts,
    dark: bool,
    code_ink: ID2D1SolidColorBrush,
    muted_ink: ID2D1SolidColorBrush,
    cache: HashMap<*const Block, (Rc<Block>, f32, Rc<TextBox>)>,
    pub rows: Vec<Row>,
    /// Where the paths of pictures start.
    pub folder: PathBuf,
    pictures: RefCell<HashMap<String, Picture>>,
    /// A picture being made wider or narrower, and its width for now.
    pub resizing: Option<(usize, f32)>,
    /// What the last tooltip said.
    #[cfg(test)]
    pub said: Option<&'static str>,
    /// Draw only the page, with one slim bar above it.
    pub small: bool,
    numbers: Vec<u32>,
    hits: Vec<(Rect, Hit)>,
    strip: Strip,
    pub scroll: f32,
    page_h: f32,
    /// How many subpages to leave room for below the text.
    pub children: usize,
    panel_max: f32,
    panel_area: Rect,
    /// Height of the find bar, which pushes the page down.
    pub bar: f32,
    /// Window size in device-independent pixels.
    pub size: (f32, f32),
    pixels: (i32, i32, f32),
}

const UI: PCWSTR = w!("Segoe UI");
const MONO: PCWSTR = w!("Consolas");
const ICONS: PCWSTR = w!("Segoe MDL2 Assets");

impl View {
    pub fn new(dark: bool) -> Result<Self> {
        let c = Canvas::new()?;
        let (regular, semi, bold) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_WEIGHT_BOLD);
        let fonts = Fonts {
            title: c.font(UI, 38.0, 48.0, bold)?,
            h1: c.font(UI, 28.0, 38.0, semi)?,
            h2: c.font(UI, 22.0, 31.0, semi)?,
            h3: c.font(UI, 18.0, 27.0, semi)?,
            body: c.font(UI, 15.5, 25.0, regular)?,
            code: c.font(MONO, 14.0, 21.0, regular)?,
            label: c.label_font(UI, 13.5, regular)?,
            label_bold: c.label_font(UI, 13.5, semi)?,
            small: c.label_font(UI, 12.0, regular)?,
            list: c.label_font(UI, 15.5, regular)?,
            emoji: c.label_font(w!("Segoe UI Emoji"), 17.0, regular)?,
            icons: c.label_font(ICONS, 14.0, regular)?,
            icons_small: c.label_font(ICONS, 10.0, regular)?,
            icons_tiny: c.label_font(ICONS, 8.0, regular)?,
        };
        let theme = if dark { &DARK } else { &LIGHT };
        Ok(Self {
            code_ink: c.new_brush(theme.code_text)?,
            muted_ink: c.new_brush(theme.muted)?,
            canvas: c,
            fonts,
            dark,
            cache: HashMap::new(),
            rows: Vec::new(),
            folder: PathBuf::new(),
            pictures: RefCell::default(),
            resizing: None,
            #[cfg(test)]
            said: None,
            small: false,
            numbers: Vec::new(),
            hits: Vec::new(),
            strip: Strip::default(),
            scroll: 0.0,
            page_h: 0.0,
            children: 0,
            panel_max: 0.0,
            panel_area: Rect::new(0.0, 0.0, 0.0, 0.0),
            bar: 0.0,
            size: (0.0, 0.0),
            pixels: (0, 0, 1.0),
        })
    }

    pub fn is_dark(&self) -> bool {
        self.dark
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        let t = self.theme();
        if let (Ok(code), Ok(muted)) = (self.canvas.new_brush(t.code_text), self.canvas.new_brush(t.muted)) {
            self.code_ink = code;
            self.muted_ink = muted;
        }
        self.cache.clear();
    }

    fn theme(&self) -> &'static Theme {
        if self.dark {
            &DARK
        } else {
            &LIGHT
        }
    }

    pub fn resize(&mut self, w: i32, h: i32, scale: f32) {
        self.pixels = (w.max(1), h.max(1), scale);
        self.size = (w as f32 / scale, h as f32 / scale);
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    // ------------------------------------------------------------ layout

    fn text_box(&self, b: &Block, width: f32) -> Result<TextBox> {
        if b.kind == Kind::Table {
            return self.table_box(b, width);
        }
        let font = match b.kind {
            Kind::Title => &self.fonts.title,
            Kind::H1 => &self.fonts.h1,
            Kind::H2 => &self.fonts.h2,
            Kind::H3 => &self.fonts.h3,
            Kind::Code => &self.fonts.code,
            _ => &self.fonts.body,
        };
        self.styled(&b.text, font, width, b.kind == (Kind::Todo { done: true }))
    }

    fn table_box(&self, b: &Block, width: f32) -> Result<TextBox> {
        let cells = table::cells(&b.text);
        let cols = b.lang.len().max(1);
        let text_of = |c: &Cell, width: f32| -> Result<TextBox> {
            let text = self.styled(&b.text[c.start..c.end], &self.fonts.body, width, false)?;
            unsafe {
                if c.row == 0 {
                    text.layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX })?;
                }
                match b.lang.as_bytes().get(c.col) {
                    Some(b'c') => text.layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?,
                    Some(b'r') => text.layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?,
                    _ => {}
                }
            }
            text.measured()
        };
        let mut wanted = vec![CELL_W; cols];
        for c in &cells {
            let text = text_of(c, 1e5)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe { text.layout.GetMetrics(&mut m)? };
            wanted[c.col] = wanted[c.col].max((m.widthIncludingTrailingWhitespace + 2.0 + CELL_X * 2.0).ceil());
        }
        let mut xs = vec![0.0];
        for w in fit(&wanted, width) {
            xs.push(xs[xs.len() - 1] + w);
        }
        let (mut ys, mut done) = (vec![0.0], Vec::new());
        for row in cells.chunk_by(|a, z| a.row == z.row) {
            let mut tall = 25.0f32;
            for c in row {
                let text = text_of(c, xs[c.col + 1] - xs[c.col] - CELL_X * 2.0)?;
                tall = tall.max(text.height);
                done.push((*c, text));
            }
            ys.push(ys[ys.len() - 1] + tall + CELL_Y * 2.0);
        }
        let blank = self.styled(&[], &self.fonts.body, width, false)?;
        let offsets = vec![0; b.text.len() + 1];
        Ok(TextBox { height: ys[ys.len() - 1], offsets, grid: Some(Grid { cells: done, xs, ys }), ..blank })
    }

    fn styled(&self, text: &[Ch], font: &IDWriteTextFormat, width: f32, done: bool) -> Result<TextBox> {
        let mut wide = Vec::with_capacity(text.len());
        let mut offsets = Vec::with_capacity(text.len() + 1);
        let mut buf = [0; 2];
        for c in text {
            offsets.push(wide.len() as u32);
            wide.extend_from_slice(table::out_of_cell(*c).c.encode_utf16(&mut buf));
        }
        offsets.push(wide.len() as u32);
        let layout = self.canvas.layout(&wide, font, width)?;
        let range = |a: usize, z: usize| DWRITE_TEXT_RANGE { startPosition: offsets[a], length: offsets[z] - offsets[a] };
        unsafe {
            let mut a = 0;
            while a < text.len() {
                let s = text[a].s;
                let z = a + text[a..].iter().take_while(|c| c.s == s).count();
                let r = range(a, z);
                if s & BOLD != 0 {
                    layout.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, r)?;
                }
                if s & ITALIC != 0 {
                    layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r)?;
                }
                if s & UNDERLINE != 0 {
                    layout.SetUnderline(true, r)?;
                }
                if s & STRIKE != 0 {
                    layout.SetStrikethrough(true, r)?;
                }
                if s & CODE != 0 {
                    layout.SetFontFamilyName(MONO, r)?;
                    layout.SetFontSize(font.GetFontSize() * 0.9, r)?;
                    layout.SetDrawingEffect(&self.code_ink, r)?;
                }
                a = z;
            }
            for (a, z, _) in links(text) {
                layout.SetUnderline(true, range(a, z))?;
                layout.SetDrawingEffect(&self.muted_ink, range(a, z))?;
            }
            if done {
                layout.SetStrikethrough(true, range(0, text.len()))?;
                layout.SetDrawingEffect(&self.muted_ink, range(0, text.len()))?;
            }
        }
        TextBox { lines: Vec::new(), layout, offsets, height: 0.0, grid: None }.measured()
    }


    /// Reads the size of a picture once, and says how large to show it.
    fn picture_size(&self, file: &str, width: u32, room: f32) -> (f32, f32) {
        let mut known = self.pictures.borrow_mut();
        let new = || Picture { size: picture::size(&self.folder.join(file)), bitmap: None };
        match known.entry(file.to_string()).or_insert_with(new).size {
            Some((w, h)) => {
                let own = w as f32 / self.pixels.2;
                let shown = if width > 0 { width as f32 } else { own }.clamp(PICTURE_MIN.min(own), room);
                (shown, (shown * h as f32 / w as f32).max(1.0))
            }
            None => (room, 56.0),
        }
    }

    /// Looks again for pictures that could not be read before.
    pub fn forget_missing(&mut self) {
        self.pictures.borrow_mut().retain(|_, p| p.size.is_some());
    }

    /// Where the picture in block `i` is in the window.
    pub fn picture_area(&self, i: usize) -> Option<Rect> {
        self.row(i).map(|r| Rect::new(r.text_x, r.text_y - self.scroll, r.picture.0, r.picture.1))
    }

    /// The widest a picture in block `i` can be.
    pub fn picture_room(&self, i: usize) -> f32 {
        self.row(i).map_or(PAGE_W, |r| r.w)
    }

    /// Width a picture has by itself, before it is made to fit.
    pub fn picture_own(&self, file: &str) -> f32 {
        self.pictures.borrow().get(file).and_then(|p| p.size).map_or(0.0, |s| s.0 as f32 / self.pixels.2)
    }

    fn paint_picture(&self, file: &str, r: Rect) {
        let t = self.theme();
        let mut known = self.pictures.borrow_mut();
        let Some(p) = known.get_mut(file) else { return };
        if p.size.is_some() {
            let scale = self.pixels.2;
            let (w, h) = ((r.w * scale).round() as u32, (r.h * scale).round() as u32);
            // While its edge is dragged, the old version is stretched instead of reading the file again.
            let fits = |b: &(u32, Option<ID2D1Bitmap>)| b.0 == w || self.resizing.is_some() && b.1.is_some();
            if !p.bitmap.as_ref().is_some_and(fits) {
                let source = picture::load(&self.folder.join(file), w.max(1), h.max(1));
                p.bitmap = Some((w, source.and_then(|s| self.canvas.bitmap(&s)).ok()));
            }
            if let Some((_, Some(bitmap))) = &p.bitmap {
                // On whole pixels, so it stays sharp.
                let snap = |v: f32| (v * scale).round() / scale;
                return self.canvas.draw_bitmap(bitmap, Rect::new(snap(r.x), snap(r.y), w as f32 / scale, h as f32 / scale));
            }
        }
        self.canvas.fill_round(r, 6.0, t.box_fill);
        self.canvas.text("\u{EB9F}", &self.fonts.icons, Rect::new(r.x + 14.0, r.y, 22.0, r.h), t.muted, Align::Center);
        let text = Rect::new(r.x + 46.0, r.y, (r.w - 60.0).max(0.0), r.h);
        self.canvas.text(&format!("Picture not found: {file}"), &self.fonts.label, text, t.muted, Align::Left);
    }

    pub fn layout(&mut self, ed: &Editor, sidebar: bool) {
        let left = if sidebar { SIDEBAR_W } else { 0.0 };
        let room = self.size.0 - left;
        let gutter = ((room - PAGE_W) / 2.0).max(if self.small { 52.0 } else { 64.0 });
        let page_w = (room - gutter * 2.0).max(120.0);
        let page_x = left + gutter;

        let mut old = std::mem::take(&mut self.cache);
        self.rows.clear();
        self.numbers = numbering(&ed.blocks);
        let used = |f: &String| ed.blocks.iter().any(|b| b.image().is_some_and(|i| i.0 == f));
        self.pictures.borrow_mut().retain(|f, _| used(f));
        let mut y = self.top() + 36.0;
        for i in visible(&ed.blocks) {
            let b = &ed.blocks[i];
            let x = page_x + b.indent as f32 * INDENT_W;
            let w = page_x + page_w - x;
            // Space above, text inset (left, top, right, bottom), space below, line height.
            let (above, inset, below, line) = match b.kind {
                Kind::Title => (0.0, (0.0, 0.0, 0.0, 0.0), 14.0, 48.0),
                Kind::H1 => (26.0, (0.0, 2.0, 0.0, 2.0), 2.0, 38.0),
                Kind::H2 => (20.0, (0.0, 2.0, 0.0, 2.0), 1.0, 31.0),
                Kind::H3 => (14.0, (0.0, 2.0, 0.0, 2.0), 1.0, 27.0),
                Kind::Quote => (3.0, (17.0, 2.0, 0.0, 2.0), 3.0, 25.0),
                Kind::Callout => (4.0, (46.0, 13.0, 16.0, 13.0), 4.0, 25.0),
                Kind::Code => (4.0, (20.0, 32.0, 20.0, 18.0), 4.0, 21.0),
                Kind::Divider => (0.0, (0.0, 0.0, 0.0, 0.0), 0.0, 17.0),
                Kind::Page => (0.0, (0.0, 3.0, 0.0, 3.0), 0.0, 25.0),
                Kind::Table => (8.0, (0.0, 0.0, 0.0, 0.0), 24.0, 35.0),
                Kind::Image => (6.0, (0.0, 0.0, 0.0, 0.0), 8.0, 36.0),
                k if k.is_list() => (0.0, (INDENT_W, 2.0, 0.0, 2.0), 0.0, 25.0),
                _ => (0.0, (0.0, 3.0, 0.0, 3.0), 0.0, 25.0),
            };
            let text_w = (w - inset.0 - inset.2).max(40.0);
            let key = Rc::as_ptr(b);
            let text = match old.remove(&key) {
                Some((_, cached_w, t)) if cached_w == text_w => t,
                _ => match self.text_box(b, text_w) {
                    Ok(t) => Rc::new(t),
                    Err(_) => continue,
                },
            };
            let mut picture = (0.0, 0.0);
            if let Some((file, width, _)) = b.image() {
                let width = self.resizing.filter(|r| r.0 == i).map_or(width, |r| r.1 as u32);
                picture = self.picture_size(file, width, text_w);
            }
            let text_h = match b.image() {
                Some((_, _, about)) => picture.1 + if about.is_empty() { 0.0 } else { ABOUT_H },
                None if b.kind.is_solid() => line,
                None => text.height,
            };
            let h = above + inset.1 + text_h + inset.3 + below;
            self.cache.insert(key, (b.clone(), text_w, text.clone()));
            self.rows.push(Row {
                i,
                y,
                h,
                x,
                w,
                text_x: x + inset.0,
                text_y: y + above + inset.1,
                line,
                text,
                picture,
            });
            y += h;
        }
        if self.children > 0 {
            y += CHILDREN_TOP + self.children as f32 * CHILD_H;
        }
        self.page_h = y + (self.size.1 * 0.4).max(120.0);
        self.scroll_by(0.0);
    }

    /// Where the visible part of the page begins.
    pub fn top(&self) -> f32 {
        self.header() + self.bar
    }

    /// Height of everything above the page, without the find bar.
    fn header(&self) -> f32 {
        if self.small { SMALL_H } else { HEADER_H }
    }

    /// Height of the part the window can be dragged by.
    pub fn title_bar(&self) -> f32 {
        if self.small { SMALL_H } else { TABS_H }
    }

    pub fn scroll_by(&mut self, dy: f32) {
        self.scroll = (self.scroll + dy).min(self.page_h - self.size.1).max(0.0);
    }

    fn row(&self, i: usize) -> Option<&Row> {
        self.rows.iter().find(|r| r.i == i)
    }

    /// Caret rectangle in page coordinates.
    pub fn caret_rect(&self, p: Pos) -> Rect {
        let Some(r) = self.row(p.b) else { return Rect::default() };
        let (x, y, h) = r.text.caret(p.c.min(r.text.offsets.len() - 1));
        let tall = (h * 0.82).max(16.0);
        Rect::new(r.text_x + x, r.text_y + y + (h - tall) / 2.0, 1.6, tall)
    }

    pub fn reveal(&mut self, p: Pos) {
        let r = self.caret_rect(p);
        let edge = self.top();
        if r.y < edge + 100.0 && r.y - self.scroll < edge + 12.0 {
            // Close to the top, show the page from its very beginning.
            self.scroll = 0.0;
            return;
        }
        let (top, bottom) = (self.scroll + edge + 12.0, self.scroll + self.size.1 - 40.0);
        if r.y < top {
            self.scroll_by(r.y - top);
        } else if r.y + r.h > bottom {
            self.scroll_by(r.y + r.h - bottom);
        }
    }

    /// Brings `p` into view with some room around it, for jumping far.
    pub fn center(&mut self, p: Pos) {
        let r = self.caret_rect(p);
        let y = r.y - self.scroll;
        if y < self.top() + 20.0 || y + r.h > self.size.1 - 60.0 {
            self.scroll = r.y - self.size.1 * 0.4;
            self.scroll_by(0.0);
        }
    }

    /// The link under a point in window coordinates: where to show its address, and the address.
    fn link_under(&self, ed: &Editor, x: f32, y: f32) -> Option<(f32, f32, String)> {
        let py = y + self.scroll;
        let r = self.rows.iter().find(|r| (r.y..r.y + r.h).contains(&py))?;
        for (a, z, url) in links(&ed.block(r.i).text) {
            for q in r.text.rects(a, z) {
                let area = Rect::new(r.text_x + q.x, r.text_y + q.y - self.scroll, q.w, q.h);
                if area.contains(x, y) {
                    return Some((area.x, area.y + area.h, url));
                }
            }
        }
        None
    }

    /// The text position nearest to a point in window coordinates.
    pub fn text_at(&self, x: f32, y: f32) -> Pos {
        let y = y + self.scroll;
        let r = self.rows.iter().find(|r| y < r.y + r.h).or(self.rows.last());
        r.map_or(pos(0, 0), |r| pos(r.i, r.text.hit(x - r.text_x, y - r.text_y)))
    }

    pub fn below_last_row(&self, y: f32) -> bool {
        self.rows.last().is_some_and(|r| y + self.scroll > r.y + r.h)
    }

    /// Where the caret lands one line up or down, aiming for horizontal position `x`.
    pub fn vertical(&self, p: Pos, x: f32, down: bool) -> Pos {
        let Some(n) = self.rows.iter().position(|r| r.i == p.b) else { return p };
        let r = &self.rows[n];
        if let Some(c) = r.text.step(p.c, x - r.text_x, down) {
            return pos(r.i, c);
        }
        let next = if down { self.rows.get(n + 1) } else { n.checked_sub(1).map(|n| &self.rows[n]) };
        match next {
            Some(r) => pos(r.i, r.text.hit(x - r.text_x, if down { 0.0 } else { r.text.height })),
            None => pos(p.b, if down { r.text.offsets.len() - 1 } else { 0 }),
        }
    }

    /// Start or end of the wrapped line the caret is on.
    pub fn line_edge(&self, p: Pos, end: bool) -> Pos {
        let Some(r) = self.row(p.b) else { return p };
        pos(p.b, r.text.edge(p.c, end))
    }

    /// The gap between rows nearest to `y`, as a row index from 1.
    pub fn gap_at(&self, y: f32) -> usize {
        let y = y + self.scroll;
        self.rows.iter().position(|r| y < r.y + r.h / 2.0).unwrap_or(self.rows.len()).max(1)
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|h| h.1)
    }

    pub fn tab_left(&self, n: usize) -> f32 {
        self.strip.x + (n as f32 - self.strip.first as f32) * self.strip.w
    }

    /// The place in the row of tabs nearest to a tab whose left edge is at `x`.
    pub fn tab_slot(&self, x: f32) -> usize {
        let slot = ((x - self.strip.x) / self.strip.w.max(1.0)).round() + self.strip.first as f32;
        slot.max(0.0) as usize
    }

    #[cfg(test)]
    pub fn find_hit(&self, hit: Hit) -> Option<(f32, f32)> {
        self.hits.iter().rev().find(|h| h.1 == hit).map(|(r, _)| (r.x + r.w / 2.0, r.y + r.h / 2.0))
    }

    // ------------------------------------------------------------ painting

    pub fn paint(&mut self, s: &Scene) -> Result<()> {
        let (w, h, scale) = self.pixels;
        self.canvas.begin(w, h, scale, self.theme().background)?;
        self.hits.clear();
        self.paint_page(s);
        if self.small {
            self.paint_small_bar(s);
        } else {
            self.paint_tabs(s);
            self.paint_crumbs(s);
            self.paint_caption(s);
        }
        if let Some(f) = s.find {
            self.paint_find(f, s);
        }
        if s.sidebar {
            self.paint_sidebar(s);
        }
        if s.toolbar {
            self.paint_toolbar(s);
        }
        if let (Some((page, _)), Some((x, y))) = (s.page_drag, s.mouse) {
            let name = s.name(page);
            let w = (self.text_width(&name, &self.fonts.label) + 26.0).min(200.0);
            let r = Rect::new(x + 12.0, y + 8.0, w, 28.0);
            let t = self.theme();
            self.canvas.panel(r, t.panel, t.line);
            self.canvas.text(&name, &self.fonts.label, Rect::new(r.x + 11.0, r.y, w - 20.0, r.h), t.text, Align::Left);
        }
        if let Some((x, y)) = s.mouse.filter(|&(x, y)| s.idle && s.popup.is_none() && s.panel.is_none() && self.hit(x, y).is_none()) {
            if let Some((x, y, url)) = self.link_under(s.ed, x, y) {
                self.paint_address(&url, x, y);
            }
        }
        if let Some(p) = s.popup {
            self.paint_popup(p, s.mouse);
        }
        if let Some(p) = s.panel {
            self.paint_panel(p, s.mouse)?;
        }
        let _said = if s.tip && s.idle { self.paint_tip(s) } else { None };
        #[cfg(test)]
        {
            self.said = _said;
        }
        self.canvas.end()
    }

    fn hovered(&self, r: Rect, s: &Scene) -> bool {
        s.popup.is_none() && s.panel.is_none() && s.drop.is_none() && s.page_drag.is_none() && s.mouse.is_some_and(|(x, y)| r.contains(x, y))
    }

    fn paint_page(&mut self, s: &Scene) {
        let t = self.theme();
        let c = &self.canvas;
        let selection = s.ed.selection();
        let (top, bottom) = (self.scroll, self.scroll + self.size.1);
        let left = if s.sidebar { SIDEBAR_W } else { 0.0 };
        let mut hits = Vec::new();

        for r in self.rows.iter().filter(|r| r.y + r.h > top && r.y < bottom) {
            let b = s.ed.block(r.i);
            let dy = -self.scroll;
            let (tx, ty) = (r.text_x, r.text_y + dy);
            let first_line = Rect::new(r.x, ty, INDENT_W - 4.0, r.line);

            match b.kind {
                Kind::Quote => c.fill(Rect::new(r.x + 1.0, ty, 3.0, r.text.height), t.text),
                Kind::Callout => {
                    c.fill_round(Rect::new(r.x, ty - 13.0, r.w, r.text.height + 26.0), 6.0, t.box_fill);
                    c.text("💡", &self.fonts.emoji, Rect::new(r.x + 12.0, ty, 28.0, r.line), t.text, Align::Center);
                }
                Kind::Code => {
                    c.fill_round(Rect::new(r.x, ty - 32.0, r.w, r.text.height + 50.0), 6.0, t.box_fill);
                    let lang = if b.lang.is_empty() { "Plain text" } else { &b.lang };
                    c.text(lang, &self.fonts.small, Rect::new(tx, ty - 27.0, 200.0, 18.0), t.muted, Align::Left);
                }
                Kind::Divider => {
                    let selected = selection.map_or(s.ed.caret.b == r.i, |(a, z)| (a.b..=z.b).contains(&r.i));
                    if selected {
                        c.fill_round(Rect::new(r.x, r.y + dy + 1.0, r.w, r.h - 2.0), 3.0, t.selection);
                    }
                    c.fill(Rect::new(r.x, (r.y + dy + r.h / 2.0).round(), r.w, 1.0), t.line);
                }
                Kind::Page => {
                    let area = Rect::new(r.x, r.y + dy, r.w, r.h);
                    let selected = selection.map_or(s.ed.caret.b == r.i, |(a, z)| (a.b..=z.b).contains(&r.i));
                    if selected {
                        c.fill_round(area, 5.0, t.selection);
                    }
                    let (file, title) = b.link().unwrap_or_default();
                    match s.store.index(file) {
                        Some(i) => self.page_row(area, &s.name(i), t.text, s),
                        None => self.page_row(area, &format!("{} (deleted)", page_name(title)), t.faint, s),
                    }
                    hits.push((area, Hit::Link(r.i)));
                }
                Kind::Image => {
                    let (file, _, about) = b.image().unwrap_or_default();
                    let area = Rect::new(tx, ty, r.picture.0, r.picture.1);
                    self.paint_picture(file, area);
                    if !about.is_empty() {
                        let line = Rect::new(tx, ty + area.h + 3.0, r.w, ABOUT_H - 3.0);
                        c.text(about, &self.fonts.small, line, t.muted, Align::Left);
                    }
                    if selection.map_or(s.ed.caret.b == r.i, |(a, z)| (a.b..=z.b).contains(&r.i)) {
                        c.stroke_round(area.grow(2.0), 4.0, 2.0, t.accent);
                    }
                    hits.push((area, Hit::Picture(r.i)));
                    let edge = Rect::new(tx + area.w - 14.0, ty, 20.0, area.h);
                    let known = self.pictures.borrow().get(file).is_some_and(|p| p.size.is_some());
                    if known && (self.resizing.is_some_and(|z| z.0 == r.i) || self.hovered(edge.grow(2.0), s) || self.hovered(area, s)) {
                        let tall = (area.h * 0.4).clamp(12.0, 48.0);
                        let bar = Rect::new(tx + area.w - 11.0, ty + (area.h - tall) / 2.0, 5.0, tall);
                        c.fill_round(bar.grow(1.0), 3.5, Color(1.0, 1.0, 1.0, 0.85));
                        c.fill_round(bar, 2.5, Color(0.0, 0.0, 0.0, 0.6));
                    }
                    if known {
                        hits.push((edge, Hit::Resize(r.i)));
                    }
                }
                Kind::Table => {
                    if let Some(g) = &r.text.grid {
                        let (w, h) = (g.xs[g.xs.len() - 1], r.text.height);
                        c.fill(Rect::new(tx, ty, w, g.ys[1]), t.box_fill);
                        for x in &g.xs {
                            c.fill(Rect::new((tx + x).round(), ty, 1.0, h), t.line);
                        }
                        for y in &g.ys {
                            c.fill(Rect::new(tx, (ty + y).round(), w + 1.0, 1.0), t.line);
                        }
                        if s.ed.caret.b == r.i && selection.is_none() {
                            let q = g.area(&g.at(s.ed.caret.c).0);
                            c.stroke_round(Rect::new(tx + q.x + 0.5, ty + q.y + 0.5, q.w, q.h), 2.0, 1.5, t.accent);
                        }
                        let band = Rect::new(left, r.y + dy, self.size.0 - left, r.h);
                        if self.hovered(band, s) {
                            let right = Rect::new(tx + w + 5.0, ty, 16.0, h);
                            let below = Rect::new(tx, ty + h + 5.0, w, 16.0);
                            for (q, hit) in [(right, Hit::AddColumn(r.i)), (below, Hit::AddRow(r.i))] {
                                c.fill_round(q, 4.0, if self.hovered(q, s) { t.line } else { t.hover });
                                c.text("\u{E710}", &self.fonts.icons_small, q, t.muted, Align::Center);
                                hits.push((q, hit));
                            }
                        }
                    }
                }
                Kind::Bullet => {
                    let (cx, cy) = (r.x + 11.0, ty + r.line / 2.0 + 1.0);
                    match b.indent % 3 {
                        0 => c.fill_round(Rect::new(cx - 3.0, cy - 3.0, 6.0, 6.0), 3.0, t.text),
                        1 => c.stroke_round(Rect::new(cx - 2.8, cy - 2.8, 5.6, 5.6), 2.8, 1.2, t.text),
                        _ => c.fill(Rect::new(cx - 2.5, cy - 2.5, 5.0, 5.0), t.text),
                    }
                }
                Kind::Number => {
                    let label = number_label(self.numbers[r.i], b.indent);
                    // Wide numbers grow to the left, into the margin.
                    let area = Rect::new(first_line.x - 30.0, ty, first_line.w + 28.0, r.line);
                    c.text(&label, &self.fonts.list, area, t.text, Align::Right);
                }
                Kind::Todo { done } => {
                    let tick = Rect::new(r.x + 3.0, ty + (r.line - 16.0) / 2.0 + 0.5, 16.0, 16.0);
                    if done {
                        c.fill_round(tick, 3.0, t.accent);
                        c.text("\u{E73E}", &self.fonts.icons_small, tick, Color::hex(0xFFFFFF, 1.0), Align::Center);
                    } else {
                        c.stroke_round(tick, 3.0, 1.4, t.muted);
                    }
                    hits.push((first_line, Hit::Flip(r.i)));
                }
                Kind::Toggle { open } => {
                    if self.hovered(first_line, s) {
                        c.fill_round(Rect::new(r.x, ty + 2.0, 21.0, r.line - 4.0), 4.0, t.hover);
                    }
                    let icon = if open { "\u{E70D}" } else { "\u{E76C}" };
                    c.text(icon, &self.fonts.icons_small, Rect::new(r.x, ty + 0.5, 21.0, r.line), t.text, Align::Center);
                    hits.push((first_line, Hit::Flip(r.i)));
                }
                _ => {}
            }

            let mut a = 0;
            while a < b.text.len() {
                let is_code = b.text[a].s & CODE != 0;
                let z = a + b.text[a..].iter().take_while(|c| (c.s & CODE != 0) == is_code).count();
                if is_code {
                    for q in r.text.rects(a, z) {
                        c.fill_round(Rect::new(tx + q.x - 2.5, ty + q.y + 2.5, q.w + 5.0, q.h - 5.0), 4.0, t.code_fill);
                    }
                }
                a = z;
            }

            for &(_, a, z) in s.found.iter().filter(|f| f.0 == r.i) {
                for q in r.text.rects(a, z) {
                    c.fill_round(Rect::new(tx + q.x, ty + q.y + 1.0, q.w, q.h - 2.0), 2.0, t.found);
                }
            }

            if let Some((a, z)) = selection.filter(|(a, z)| (a.b..=z.b).contains(&r.i) && !b.kind.is_solid()) {
                let from = if r.i == a.b { a.c } else { 0 };
                let to = if r.i == z.b { z.c } else { b.text.len() };
                for q in r.text.rects(from, to) {
                    c.fill(Rect::new(tx + q.x, ty + q.y, q.w.max(4.0), q.h), t.selection);
                }
                if b.text.is_empty() && r.i != z.b {
                    c.fill(Rect::new(tx, ty, 6.0, r.line), t.selection);
                }
            }

            if b.text.is_empty() {
                if let Some(hint) = placeholder(b.kind, s.ed.caret.b == r.i && selection.is_none()) {
                    let wide: Vec<u16> = hint.encode_utf16().collect();
                    let font = match b.kind {
                        Kind::Title => &self.fonts.title,
                        Kind::H1 => &self.fonts.h1,
                        Kind::H2 => &self.fonts.h2,
                        Kind::H3 => &self.fonts.h3,
                        _ => &self.fonts.body,
                    };
                    if let Ok(l) = c.layout(&wide, font, r.w) {
                        c.draw_layout(&l, tx, ty, t.faint);
                    }
                }
            } else if let Some(g) = &r.text.grid {
                for (cell, text) in &g.cells {
                    let (ox, oy) = g.origin(cell);
                    c.draw_layout(&text.layout, tx + ox, ty + oy, t.text);
                }
            } else {
                c.draw_layout(&r.text.layout, tx, ty, t.text);
            }

            let band = Rect::new(left, r.y + dy, self.size.0 - left, r.h);
            if r.i > 0 && self.hovered(band, s) {
                let y = ty + (r.line - 24.0) / 2.0 - if b.kind == Kind::Code { 28.0 } else { 0.0 };
                let (plus, grip) = (Rect::new(r.x - 48.0, y, 24.0, 24.0), Rect::new(r.x - 24.0, y, 18.0, 24.0));
                for q in [plus, grip] {
                    if self.hovered(q, s) {
                        c.fill_round(q, 4.0, t.hover);
                    }
                }
                c.text("\u{E710}", &self.fonts.icons, plus, t.muted, Align::Center);
                for k in 0..6 {
                    let (gx, gy) = (grip.x + 5.5 + (k % 2) as f32 * 4.5, grip.y + 6.0 + (k / 2) as f32 * 4.5);
                    c.fill_round(Rect::new(gx, gy, 2.6, 2.6), 1.3, t.muted);
                }
                hits.push((plus, Hit::Plus(r.i)));
                hits.push((grip, Hit::Handle(r.i)));
            }
        }

        if let (Some(last), Some(first)) = (self.rows.last(), self.rows.first()) {
            let mut y = last.y + last.h - self.scroll + CHILDREN_TOP;
            if !s.children.is_empty() {
                let caption = Rect::new(first.x, y - 26.0, first.w, 22.0);
                c.text("Subpages", &self.fonts.small, caption, t.muted, Align::Left);
            }
            for &i in s.children {
                let area = Rect::new(first.x, y, first.w, CHILD_H);
                self.page_row(area, &s.name(i), t.text, s);
                hits.push((area, Hit::Child(i)));
                y += CHILD_H;
            }
        }

        if let Some((_, gap)) = s.drop {
            let edge = self.rows.get(gap).map_or_else(|| self.rows.last().map_or(0.0, |r| r.y + r.h), |r| r.y);
            let side = self.rows.get(gap).or(self.rows.last());
            if let Some(r) = side {
                c.fill_round(Rect::new(r.x, edge - self.scroll - 1.5, r.w, 3.0), 1.5, t.accent);
            }
        } else if s.caret && selection.is_none() && !s.ed.block(s.ed.caret.b).kind.is_solid() {
            let mut r = self.caret_rect(s.ed.caret);
            r.y -= self.scroll;
            c.fill(r, t.text);
        }

        if self.page_h > self.size.1 {
            let track = self.size.1 - self.top();
            let h = (track * self.size.1 / self.page_h).max(30.0);
            let y = self.top() + (track - h) * self.scroll / (self.page_h - self.size.1);
            c.fill_round(Rect::new(self.size.0 - 9.0, y + 2.0, 5.0, h - 4.0), 2.5, t.line);
        }
        self.hits = hits;
    }

    /// Says what the thing under the mouse does.
    fn paint_tip(&self, s: &Scene) -> Option<&'static str> {
        let (x, y) = s.mouse?;
        let &(r, hit) = self.hits.iter().rev().find(|(r, _)| r.contains(x, y))?;
        let (what, key) = tip(hit, s, self.dark)?;
        let font = &self.fonts.small;
        let (what_w, key_w) = (self.text_width(what, font), self.text_width(key, font));
        let w = what_w + if key.is_empty() { 18.0 } else { key_w + 28.0 };
        let left = (r.x + (r.w - w) / 2.0).min(self.size.0 - w - 6.0).max(6.0);
        let below = r.y + r.h + 6.0;
        let top = if below + 26.0 > self.size.1 { r.y - 32.0 } else { below };
        let q = Rect::new(left, top.max(4.0), w, 26.0);
        self.canvas.panel(q, Color::hex(0x2B2B2B, 1.0), Color(1.0, 1.0, 1.0, 0.12));
        let text = Rect::new(q.x + 9.0, q.y, what_w + 2.0, q.h);
        self.canvas.text(what, font, text, Color::hex(0xFFFFFF, 1.0), Align::Left);
        let text = Rect::new(q.x + what_w + 19.0, q.y, key_w + 2.0, q.h);
        self.canvas.text(key, font, text, Color::hex(0xFFFFFF, 0.6), Align::Left);
        Some(what)
    }

    /// A page's icon and underlined name, for links inside the text.
    fn page_row(&self, r: Rect, name: &str, color: Color, s: &Scene) {
        let t = self.theme();
        if self.hovered(r, s) {
            self.canvas.fill_round(r, 5.0, t.hover);
        }
        self.canvas.text("\u{E7C3}", &self.fonts.icons, Rect::new(r.x + 2.0, r.y, 22.0, r.h), t.muted, Align::Center);
        let text = Rect::new(r.x + 30.0, r.y, (r.w - 38.0).max(0.0), r.h);
        self.canvas.text(name, &self.fonts.list, text, color, Align::Left);
        let w = self.text_width(name, &self.fonts.list).min(text.w);
        self.canvas.fill(Rect::new(text.x, r.y + r.h - 6.0, w, 1.0), t.line);
    }

    fn button(&mut self, r: Rect, icon: &str, hit: Hit, s: &Scene) {
        let t = self.theme();
        if self.hovered(r, s) {
            self.canvas.fill_round(r, 5.0, t.hover);
        }
        self.canvas.text(icon, &self.fonts.icons, r, t.muted, Align::Center);
        self.hits.push((r, hit));
    }

    fn text_width(&self, text: &str, font: &IDWriteTextFormat) -> f32 {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        if let Ok(l) = self.canvas.layout(&wide, font, 1e5) {
            let _ = unsafe { l.GetMetrics(&mut m) };
        }
        m.widthIncludingTrailingWhitespace
    }

    fn paint_tabs(&mut self, s: &Scene) {
        let t = self.theme();
        let left = if s.sidebar { SIDEBAR_W } else { 0.0 };
        let bar = Rect::new(left, 0.0, self.size.0 - left, TABS_H);
        self.canvas.fill(bar, t.background);
        self.canvas.fill(Rect::new(left, TABS_H - 1.0, bar.w, 1.0), t.line);
        self.hits.push((bar, Hit::Chrome));
        // With the side bar open, its own top row holds this button.
        let mut x = left + 8.0;
        if !s.sidebar {
            self.button(Rect::new(10.0, 8.0, 28.0, 28.0), "\u{E700}", Hit::Sidebar, s);
            x += 38.0;
        }
        for (icon, hit, on) in [("\u{E76B}", Hit::Back, s.back), ("\u{E76C}", Hit::Forward, s.forward)] {
            let r = Rect::new(x, 8.0, 26.0, 28.0);
            if on {
                self.button(r, icon, hit, s);
            } else {
                self.canvas.text(icon, &self.fonts.icons, r, t.line, Align::Center);
            }
            x += 27.0;
        }
        x += 4.0;
        // Always leave room for the "+" and for a place to drag the window by.
        let room = (self.size.0 - CAPTION_W * 3.0 - 74.0 - x).max(60.0);
        // Tabs shrink first; when they no longer fit, the row slides just enough to show the front one.
        let shown = ((room / 64.0) as usize).clamp(1, s.tabs.len());
        let first = self.strip.first.min(s.tabs.len() - shown).clamp((s.tab + 1).saturating_sub(shown), s.tab);
        let w = (room / shown as f32).min(190.0);
        self.strip = Strip { x, w, first };
        // The front tab comes last, so it passes over the others while it is dragged.
        for n in (first..first + shown).filter(|&n| n != s.tab).chain([s.tab]) {
            let front = n == s.tab;
            let mut r = Rect::new(self.tab_left(n), 7.0, w - 4.0, 30.0);
            if let Some(at) = s.tab_x.filter(|_| front) {
                r.x = at.clamp(x, x + w * (shown - 1) as f32);
                self.canvas.fill_round(r, 6.0, t.background);
            }
            let hover = s.tab_x.is_none() && self.hovered(r, s);
            if hover || front {
                self.canvas.fill_round(r, 6.0, t.hover);
            }
            self.hits.push((r, Hit::Tab(n)));
            let closable = s.tabs.len() > 1 && (hover || front && w > 90.0);
            let (font, color) = if front { (&self.fonts.label_bold, t.text) } else { (&self.fonts.label, t.muted) };
            let text = Rect::new(r.x + 11.0, r.y, (r.w - if closable { 38.0 } else { 20.0 }).max(0.0), r.h);
            self.canvas.text(&s.name(s.tabs[n]), font, text, color, Align::Left);
            if closable {
                let q = Rect::new(r.x + r.w - 25.0, r.y + 5.0, 20.0, 20.0);
                if s.tab_x.is_none() && self.hovered(q, s) {
                    self.canvas.fill_round(q, 4.0, t.hover);
                }
                self.canvas.text("\u{E8BB}", &self.fonts.icons_tiny, q, t.muted, Align::Center);
                self.hits.push((q, Hit::CloseTab(n)));
            }
        }
        self.button(Rect::new(x + w * shown as f32 + 2.0, 8.0, 28.0, 28.0), "\u{E710}", Hit::NewTab, s);
    }

    /// The page's name or the latest problem, and the buttons of the small window.
    fn paint_small_bar(&mut self, s: &Scene) {
        let t = self.theme();
        let bar = Rect::new(0.0, 0.0, self.size.0, SMALL_H);
        self.canvas.fill(bar, t.background);
        self.canvas.fill(Rect::new(0.0, SMALL_H - 1.0, bar.w, 1.0), t.line);
        self.hits.push((bar, Hit::Chrome));
        let text = Rect::new(14.0, 0.0, (bar.w - 122.0).max(0.0), bar.h);
        let (what, color) = s.error.map_or_else(|| (s.name(s.page), t.muted), |e| (e.to_string(), t.code_text));
        self.canvas.text(&what, &self.fonts.label, text, color, Align::Left);
        for (k, (icon, hit)) in [("\u{E718}", Hit::Pin), ("\u{E8A7}", Hit::Expand), ("\u{E8BB}", Hit::Close)].into_iter().enumerate() {
            let r = Rect::new(bar.w - 100.0 + k as f32 * 32.0, 6.0, 28.0, 28.0);
            if hit == Hit::Close {
                if self.hovered(r, s) {
                    self.canvas.fill_round(r, 5.0, t.hover);
                }
                self.canvas.text(icon, &self.fonts.icons_small, r, t.muted, Align::Center);
                self.hits.push((r, hit));
                continue;
            }
            self.button(r, icon, hit, s);
            if hit == Hit::Pin && s.on_top {
                self.canvas.text(icon, &self.fonts.icons, r, t.accent, Align::Center);
            }
        }
    }

    /// Where the page lives, plus the word count or the latest problem.
    fn paint_crumbs(&mut self, s: &Scene) {
        let t = self.theme();
        let left = if s.sidebar { SIDEBAR_W } else { 0.0 };
        let bar = Rect::new(left, TABS_H, self.size.0 - left, HEADER_H - TABS_H);
        self.canvas.fill(bar, t.background);
        self.hits.push((bar, Hit::Chrome));

        let words: usize = s.ed.blocks[1..].iter().map(|b| b.plain().split_whitespace().count()).sum();
        let count = format!("{words} word{}", if words == 1 { "" } else { "s" });
        let (status, font, color) = match s.error {
            Some(e) => (e, &self.fonts.label, t.code_text),
            None => (count.as_str(), &self.fonts.small, t.muted),
        };
        let status_w = (self.text_width(status, font) + 4.0).min(bar.w * 0.7);
        let area = Rect::new(bar.x + bar.w - 16.0 - status_w, bar.y, status_w, bar.h);
        self.canvas.text(status, font, area, color, Align::Right);

        const GAP: f32 = 13.0;
        let room = area.x - left - 28.0;
        // Name and width of every page on the way here; `None` stands for the ones left out.
        let mut crumbs: Vec<(Option<usize>, String, f32)> = Vec::new();
        for i in s.store.path(s.page) {
            let name = s.name(i);
            let w = (self.text_width(&name, &self.fonts.label) + 13.0).min(200.0);
            crumbs.push((Some(i), name, w));
        }
        let total = |c: &[(Option<usize>, String, f32)]| c.iter().map(|c| c.2 + GAP).sum::<f32>() - GAP;
        while total(&crumbs) > room && crumbs.iter().filter(|c| c.0.is_some()).count() > 1 {
            // Leave out the middle first, then the outermost page; the page itself always stays.
            if crumbs.len() > 2 && crumbs[1].0.is_some() {
                crumbs[1] = (None, "…".into(), 24.0);
            } else if crumbs.len() > 3 {
                crumbs.remove(2);
            } else if crumbs.len() == 3 {
                crumbs.remove(0);
            } else {
                crumbs[0] = (None, "…".into(), 24.0);
            }
        }
        let mut x = left + 12.0;
        let last = crumbs.len() - 1;
        for (n, (page, name, w)) in crumbs.into_iter().enumerate() {
            let r = Rect::new(x, bar.y + 6.0, w.min(left + 12.0 + room - x).max(0.0), 26.0);
            if n < last {
                if self.hovered(r, s) {
                    self.canvas.fill_round(r, 5.0, t.hover);
                }
                self.hits.push((r, page.map_or(Hit::MoreCrumbs, Hit::Crumb)));
                self.canvas.text("/", &self.fonts.label, Rect::new(x + w, r.y, GAP, r.h), t.faint, Align::Center);
            }
            let text = Rect::new(r.x + 6.0, r.y, (r.w - 10.0).max(0.0), r.h);
            self.canvas.text(&name, &self.fonts.label, text, if n < last { t.muted } else { t.text }, Align::Left);
            x += w + GAP;
        }
    }

    /// Minimize, maximize and close, drawn by us because the window has no title bar.
    fn paint_caption(&mut self, s: &Scene) {
        let t = self.theme();
        let size = if s.maximized { "\u{E923}" } else { "\u{E922}" };
        for (k, (icon, hit)) in
            [("\u{E921}", Hit::Minimize), (size, Hit::Maximize), ("\u{E8BB}", Hit::Close)].into_iter().enumerate()
        {
            let r = Rect::new(self.size.0 - CAPTION_W * (3 - k) as f32, 0.0, CAPTION_W, TABS_H - 1.0);
            let hover = self.hovered(r, s);
            let close = hover && hit == Hit::Close;
            if hover {
                self.canvas.fill(r, if close { Color::hex(0xC42B1C, 1.0) } else { t.hover });
            }
            let color = if close { Color::hex(0xFFFFFF, 1.0) } else { t.text };
            self.canvas.text(icon, &self.fonts.icons_small, r, color, Align::Center);
            self.hits.push((r, hit));
        }
    }

    /// The bar for finding and replacing, right below the breadcrumb.
    fn paint_find(&mut self, f: &Find, s: &Scene) {
        let t = self.theme();
        let left = if s.sidebar { SIDEBAR_W } else { 0.0 };
        let head = self.header();
        let bar = Rect::new(left, head, self.size.0 - left, f.height());
        self.canvas.fill(bar, t.background);
        self.canvas.fill(Rect::new(left, head, bar.w, 1.0), t.line);
        self.canvas.fill(Rect::new(left, bar.y + bar.h - 1.0, bar.w, 1.0), t.line);
        self.hits.push((bar, Hit::Chrome));

        let x = left + 12.0;
        let w = (bar.w - 24.0 - 196.0).clamp(90.0, 420.0);
        for (k, (text, hint)) in [(&f.query, "Find in page"), (&f.with, "Replace with")].into_iter().enumerate() {
            let second = k == 1;
            if second && !f.more {
                break;
            }
            let r = Rect::new(x, bar.y + 6.0 + k as f32 * FIND_H, w, 30.0);
            let focus = f.focus && f.in_with == second;
            self.canvas.fill_round(r, 5.0, t.hover);
            if focus {
                self.canvas.stroke_round(r, 5.0, 1.5, t.accent);
            }
            self.hits.push((r, Hit::FindField(second)));
            let area = Rect::new(r.x + 10.0, r.y, r.w - 20.0, r.h);
            let wide = self.text_width(text, &self.fonts.label);
            self.canvas.clip(area.grow(1.0));
            // A long text shows its end, where typing goes on.
            let shift = (wide + 2.0 - area.w).max(0.0);
            if focus && f.all && !text.is_empty() {
                self.canvas.fill(Rect::new(area.x - shift, r.y + 6.0, wide, 18.0), t.selection);
            }
            if text.is_empty() {
                self.canvas.text(hint, &self.fonts.label, area, t.faint, Align::Left);
            } else {
                let all = Rect::new(area.x - shift, r.y, wide + 4.0, r.h);
                self.canvas.text(text, &self.fonts.label, all, t.text, Align::Left);
            }
            if focus && !f.all && s.blink {
                self.canvas.fill(Rect::new(area.x - shift + wide, r.y + 7.0, 1.4, 16.0), t.text);
            }
            self.canvas.unclip();
        }

        let mut x = x + w + 8.0;
        let y = bar.y + 7.0;
        let now = s.ed.selection().and_then(|(a, z)| s.found.iter().position(|&h| h == (a.b, a.c, z.c) && a.b == z.b));
        let count = match (s.found.len(), now) {
            _ if f.query.is_empty() => String::new(),
            (0, _) => "No results".into(),
            (n, Some(k)) => format!("{} of {n}", k + 1),
            (n, None) => format!("{n} found"),
        };
        let color = if s.found.is_empty() { t.code_text } else { t.muted };
        self.canvas.text(&count, &self.fonts.small, Rect::new(x, y, 64.0, 28.0), color, Align::Left);
        x += 66.0;
        for (icon, hit) in [("\u{E70E}", Hit::FindStep(true)), ("\u{E70D}", Hit::FindStep(false)), ("\u{E8AB}", Hit::FindMore), ("\u{E8BB}", Hit::FindClose)] {
            let r = Rect::new(x, y, 28.0, 28.0);
            if hit == Hit::FindMore && f.more {
                self.canvas.fill_round(r, 5.0, t.hover);
            }
            if hit == Hit::FindClose {
                // This icon is drawn larger than the others.
                if self.hovered(r, s) {
                    self.canvas.fill_round(r, 5.0, t.hover);
                }
                self.canvas.text(icon, &self.fonts.icons_small, r, t.muted, Align::Center);
                self.hits.push((r, hit));
            } else {
                self.button(r, icon, hit, s);
            }
            x += 30.0;
        }
        if f.more {
            let mut x = left + 12.0 + w + 8.0;
            for (label, w, hit) in [("Replace", 68.0, Hit::Replace(false)), ("Replace all", 92.0, Hit::Replace(true))] {
                let r = Rect::new(x, y + FIND_H, w, 28.0);
                let on = !s.found.is_empty();
                if on && self.hovered(r, s) {
                    self.canvas.fill_round(r, 5.0, t.hover);
                }
                self.canvas.text(label, &self.fonts.label, r, if on { t.text } else { t.faint }, Align::Center);
                self.hits.push((r, hit));
                x += w + 4.0;
            }
        }
    }

    /// Shows where a link leads, next to the link itself.
    fn paint_address(&self, url: &str, x: f32, y: f32) {
        let t = self.theme();
        const HINT: &str = "Ctrl+click to open";
        let hint_w = self.text_width(HINT, &self.fonts.small);
        let url_w = self.text_width(url, &self.fonts.small).min((self.size.0 - hint_w - 70.0).clamp(60.0, 420.0));
        let w = url_w + hint_w + 34.0;
        let y = if y + 40.0 > self.size.1 { y - 62.0 } else { y + 5.0 };
        let r = Rect::new(x.min(self.size.0 - w - 10.0).max(8.0), y, w, 28.0);
        self.canvas.panel(r, t.panel, t.line);
        self.canvas.text(url, &self.fonts.small, Rect::new(r.x + 10.0, r.y, url_w + 2.0, r.h), t.text, Align::Left);
        let hint = Rect::new(r.x + w - hint_w - 12.0, r.y, hint_w + 2.0, r.h);
        self.canvas.text(HINT, &self.fonts.small, hint, t.muted, Align::Left);
    }

    pub fn side_scroll_max(&self, rows: usize) -> f32 {
        (rows as f32 * SIDE_ROW_H - (self.size.1 - PAGES_TOP - 52.0)).max(0.0)
    }

    /// The side bar row at height `y` and how far down it that is, from 0 to 1.
    pub fn side_row(&self, y: f32, side_scroll: f32) -> (usize, f32) {
        let at = ((y - PAGES_TOP + side_scroll) / SIDE_ROW_H).max(0.0);
        (at as usize, at.fract())
    }

    /// -1 or 1 near the top or bottom of the page list, where dragging scrolls it.
    pub fn side_edge(&self, y: f32) -> f32 {
        if y < PAGES_TOP + 8.0 {
            -1.0
        } else if y > self.size.1 - 62.0 {
            1.0
        } else {
            0.0
        }
    }

    fn paint_sidebar(&mut self, s: &Scene) {
        let t = self.theme();
        let h = self.size.1;
        let area = Rect::new(0.0, 0.0, SIDEBAR_W, h);
        self.canvas.fill(area, t.sidebar);
        self.canvas.fill(Rect::new(SIDEBAR_W - 1.0, 0.0, 1.0, h), t.line);
        self.hits.push((area, Hit::Chrome));

        self.button(Rect::new(10.0, 8.0, 28.0, 28.0), "\u{E700}", Hit::Sidebar, s);
        for (k, (icon, label, key, hit)) in [
            ("\u{E721}", "Search", "Ctrl+K", Hit::Search),
            ("\u{E710}", "New page", "Ctrl+N", Hit::NewPage),
            ("\u{E787}", "Today", "Ctrl+J", Hit::Today),
        ]
        .into_iter()
        .enumerate()
        {
            let r = Rect::new(8.0, TABS_H + 2.0 + k as f32 * SIDE_ROW_H, SIDEBAR_W - 17.0, SIDE_ROW_H - 2.0);
            if self.hovered(r, s) {
                self.canvas.fill_round(r, 5.0, t.hover);
            }
            self.canvas.text(icon, &self.fonts.icons, Rect::new(r.x + 6.0, r.y, 20.0, r.h), t.muted, Align::Center);
            let text = Rect::new(r.x + 34.0, r.y, r.w - 42.0, r.h);
            self.canvas.text(label, &self.fonts.label, text, t.text, Align::Left);
            self.canvas.text(key, &self.fonts.small, text, t.muted, Align::Right);
            self.hits.push((r, hit));
        }

        let caption = Rect::new(16.0, PAGES_TOP - 30.0, 120.0, 24.0);
        self.canvas.text("Pages", &self.fonts.small, caption, t.muted, Align::Left);

        let list = Rect::new(0.0, PAGES_TOP, SIDEBAR_W - 1.0, (h - PAGES_TOP - 48.0).max(0.0));
        self.canvas.clip(list);
        for (n, row) in s.tree.iter().enumerate() {
            let i = row.page;
            let r = Rect::new(8.0, PAGES_TOP + n as f32 * SIDE_ROW_H - s.side_scroll, SIDEBAR_W - 17.0, SIDE_ROW_H - 2.0);
            if r.y + r.h < list.y || r.y > list.y + list.h {
                continue;
            }
            let hover = self.hovered(r, s) && self.hovered(list, s);
            let current = i == s.page;
            if hover || current {
                self.canvas.fill_round(r, 5.0, t.hover);
            }
            let font = if current { &self.fonts.label_bold } else { &self.fonts.label };
            let color = if current { t.text } else { t.muted };
            // Very deep pages stop moving right, so their names stay readable.
            let x = r.x + row.depth.min(7) as f32 * 14.0;
            let room = r.x + r.w - x - 34.0 - if hover { 54.0 } else { 6.0 };
            self.canvas.text(&s.name(i), font, Rect::new(x + 34.0, r.y, room.max(0.0), r.h), color, Align::Left);
            // Rows scrolled under the edges must not be clickable there.
            let top = r.y.max(list.y);
            let seen = Rect::new(r.x, top, r.w, (r.y + r.h).min(list.y + list.h) - top);
            self.hits.push((seen, Hit::Page(i)));
            let icon = Rect::new(x + 5.0, r.y + 3.0, 22.0, 22.0);
            if hover && row.has_children {
                self.button(icon, if row.open { "\u{E70D}" } else { "\u{E76C}" }, Hit::PageToggle(i), s);
            } else {
                self.canvas.text("\u{E7C3}", &self.fonts.icons, icon, t.muted, Align::Center);
            }
            if hover {
                self.button(Rect::new(r.x + r.w - 50.0, r.y + 3.0, 22.0, 22.0), "\u{E710}", Hit::Subpage(i), s);
                self.button(Rect::new(r.x + r.w - 26.0, r.y + 3.0, 22.0, 22.0), "\u{E712}", Hit::PageMenu(i), s);
            }
        }
        if let Some((_, Some(d))) = s.page_drag {
            let y = PAGES_TOP + d.row as f32 * SIDE_ROW_H - s.side_scroll;
            let x = 14.0 + d.depth.min(7) as f32 * 14.0;
            let line = |y: f32| Rect::new(x, (y - 2.5).max(list.y), SIDEBAR_W - 9.0 - x, 3.0);
            match d.part {
                Part::Above => self.canvas.fill_round(line(y), 1.5, t.accent),
                Part::Below => self.canvas.fill_round(line(y + SIDE_ROW_H), 1.5, t.accent),
                Part::Into => {
                    self.canvas.fill_round(Rect::new(8.0, y, SIDEBAR_W - 17.0, SIDE_ROW_H - 2.0), 5.0, t.selection)
                }
            }
        }
        self.canvas.unclip();

        self.canvas.fill(Rect::new(0.0, h - 45.0, SIDEBAR_W - 1.0, 1.0), t.line);
        let icon = if self.dark { "\u{E706}" } else { "\u{E708}" };
        self.button(Rect::new(10.0, h - 37.0, 28.0, 28.0), icon, Hit::Theme, s);
        self.button(Rect::new(42.0, h - 37.0, 28.0, 28.0), "\u{ED25}", Hit::Folder, s);
        self.button(Rect::new(74.0, h - 37.0, 28.0, 28.0), "\u{E74D}", Hit::Trash, s);
        self.button(Rect::new(106.0, h - 37.0, 28.0, 28.0), "\u{E70B}", Hit::Quick, s);
        if s.newer {
            let r = Rect::new(SIDEBAR_W - 92.0, h - 36.0, 80.0, 26.0);
            self.canvas.fill_round(r, 5.0, t.accent);
            self.canvas.text("Update", &self.fonts.label_bold, r, Color::hex(0xFFFFFF, 1.0), Align::Center);
            self.hits.push((r, Hit::Updates));
        } else {
            self.button(Rect::new(138.0, h - 37.0, 28.0, 28.0), "\u{E895}", Hit::Updates, s);
        }
    }

    fn paint_toolbar(&mut self, s: &Scene) {
        let Some((a, _)) = s.ed.selection() else { return };
        let t = self.theme();
        let at = self.caret_rect(a);
        let w = if s.can_link { 6.0 } else { 5.0 } * 32.0 + 8.0;
        let x = (at.x - 12.0).min(self.size.0 - w - 12.0).max(8.0);
        let above = at.y - self.scroll - 48.0;
        let y = if above > self.top() { above } else { at.y - self.scroll + at.h + 14.0 };
        let r = Rect::new(x, y, w, 38.0);
        self.canvas.panel(r, t.panel, t.line);
        self.hits.push((r, Hit::Chrome));
        for (k, (icon, bit)) in
            [("\u{E8DD}", BOLD), ("\u{E8DB}", ITALIC), ("\u{E8DC}", UNDERLINE), ("\u{EDE0}", STRIKE), ("\u{E943}", CODE)]
                .into_iter()
                .enumerate()
        {
            let q = Rect::new(r.x + 4.0 + k as f32 * 32.0, r.y + 4.0, 32.0, 30.0);
            if self.hovered(q, s) {
                self.canvas.fill_round(q, 5.0, t.hover);
            }
            let color = if s.ed.selection_has(bit) { t.accent } else { t.text };
            self.canvas.text(icon, &self.fonts.icons, q, color, Align::Center);
            self.hits.push((q, Hit::Style(bit)));
        }
        if s.can_link {
            let q = Rect::new(r.x + 4.0 + 5.0 * 32.0, r.y + 4.0, 32.0, 30.0);
            if self.hovered(q, s) {
                self.canvas.fill_round(q, 5.0, t.hover);
            }
            let color = if s.ed.selected_link().is_some() { t.accent } else { t.text };
            self.canvas.text("\u{E71B}", &self.fonts.icons, q, color, Align::Center);
            self.hits.push((q, Hit::MakeLink));
        }
    }

    /// Whether a point is on the panel rather than the dimmed page around it.
    pub fn in_panel(&self, x: f32, y: f32) -> bool {
        self.panel_area.contains(x, y)
    }

    /// How far the notes in the panel can scroll, as of the last paint.
    pub fn panel_max(&self) -> f32 {
        self.panel_max
    }

    fn paint_panel(&mut self, p: &Panel, mouse: Option<(f32, f32)>) -> Result<()> {
        let t = self.theme();
        let (sw, sh) = self.size;
        let over = |r: Rect| mouse.is_some_and(|(x, y)| r.contains(x, y));
        self.canvas.fill(Rect::new(0.0, 0.0, sw, sh), Color(0.0, 0.0, 0.0, if self.dark { 0.45 } else { 0.22 }));
        let (w, h) = (540f32.min(sw - 40.0), 560f32.min(sh - 60.0));
        let r = Rect::new((sw - w) / 2.0, (sh - h) / 2.0, w, h);
        self.canvas.panel(r, t.panel, t.line);
        self.panel_area = r;
        self.hits.push((r, Hit::Chrome));

        // What is going on, and the one thing to do about it.
        let close = Rect::new(r.x + w - 38.0, r.y + 10.0, 28.0, 28.0);
        if over(close) {
            self.canvas.fill_round(close, 5.0, t.hover);
        }
        self.canvas.text("\u{E8BB}", &self.fonts.icons_small, close, t.muted, Align::Center);
        self.hits.push((close, Hit::PanelClose));
        let title = Rect::new(r.x + 24.0, r.y + 14.0, w - 80.0, 28.0);
        self.canvas.text(&p.title, &self.fonts.list, title, t.text, Align::Left);
        let button_w = p.button.map_or(0.0, |b| self.text_width(b, &self.fonts.label_bold) + 28.0);
        let status = Rect::new(title.x, r.y + 46.0, w - 48.0 - if p.button.is_some() { button_w + 14.0 } else { 0.0 }, 30.0);
        self.canvas.text(&p.status, &self.fonts.label, status, if p.bad { t.code_text } else { t.muted }, Align::Left);
        if let Some(label) = p.button {
            let b = Rect::new(r.x + w - 24.0 - button_w, r.y + 46.0, button_w, 30.0);
            self.canvas.fill_round(b, 5.0, t.accent);
            if over(b) {
                self.canvas.fill_round(b, 5.0, Color(0.0, 0.0, 0.0, 0.12));
            }
            self.canvas.text(label, &self.fonts.label_bold, b, Color::hex(0xFFFFFF, 1.0), Align::Center);
            self.hits.push((b, Hit::UpdateNow));
        }
        let line = Rect::new(r.x, r.y + 88.0, w, 1.0);
        self.canvas.fill(line, t.line);
        if let Some(percent) = p.progress {
            self.canvas.fill(Rect::new(line.x, line.y - 1.0, w * percent as f32 / 100.0, 3.0), t.accent);
        }

        // What changed.
        let area = Rect::new(r.x, r.y + 90.0, w, h - 90.0 - 46.0);
        self.canvas.clip(area);
        let top = area.y + 6.0 - p.scroll.min(self.panel_max);
        let mut y = top;
        for b in &p.notes {
            let (inset, above, line) = match b.kind {
                Kind::Bullet => (20.0, 3.0, 25.0),
                Kind::H1 | Kind::H2 | Kind::H3 => (0.0, 14.0, 27.0),
                _ => (0.0, 4.0, 25.0),
            };
            let x = r.x + 24.0 + b.indent as f32 * 20.0;
            let text = self.text_box(b, r.x + w - 28.0 - x - inset)?;
            y += above;
            if y + text.height > area.y && y < area.y + area.h {
                if b.kind == Kind::Bullet {
                    self.canvas.fill_round(Rect::new(x + 5.0, y + line / 2.0 - 2.0, 5.0, 5.0), 2.5, t.text);
                }
                self.canvas.draw_layout(&text.layout, x + inset, y, t.text);
            }
            y += text.height;
        }
        self.canvas.unclip();
        let tall = y - top + 20.0;
        self.panel_max = (tall - area.h).max(0.0);
        if self.panel_max > 0.0 {
            let bar = (area.h * area.h / tall).max(30.0);
            let at = area.y + (area.h - bar) * (p.scroll / self.panel_max).min(1.0);
            self.canvas.fill_round(Rect::new(r.x + w - 8.0, at, 4.0, bar), 2.0, t.hover);
        }

        let foot = Rect::new(r.x, r.y + h - 46.0, w, 46.0);
        self.canvas.fill(Rect::new(foot.x, foot.y, w, 1.0), t.line);
        let label = "Check once a day";
        let row = Rect::new(r.x + 16.0, foot.y + 9.0, self.text_width(label, &self.fonts.label) + 42.0, 28.0);
        if over(row) {
            self.canvas.fill_round(row, 5.0, t.hover);
        }
        let icon = Rect::new(row.x + 6.0, row.y, 20.0, row.h);
        let (mark, color) = if p.auto { ("\u{E73A}", t.accent) } else { ("\u{E739}", t.muted) };
        self.canvas.text(mark, &self.fonts.icons, icon, color, Align::Center);
        self.canvas.text(label, &self.fonts.label, Rect::new(row.x + 34.0, row.y, row.w - 34.0, row.h), t.text, Align::Left);
        self.hits.push((row, Hit::AutoCheck));
        let label = "Open download page";
        let link_w = self.text_width(label, &self.fonts.label) + 20.0;
        let link = Rect::new(r.x + w - 14.0 - link_w, row.y, link_w, row.h);
        if over(link) {
            self.canvas.fill_round(link, 5.0, t.hover);
        }
        self.canvas.text(label, &self.fonts.label, link, t.muted, Align::Center);
        self.hits.push((link, Hit::Releases));
        Ok(())
    }

    fn paint_popup(&mut self, p: &Popup, mouse: Option<(f32, f32)>) {
        let t = self.theme();
        let (sw, sh) = self.size;
        let shown = p.items.len().min(POPUP_ROWS);
        let list_h = shown.max(1) as f32 * POPUP_ROW_H + 12.0;
        let r = if p.search.is_some() {
            let w = 520f32.min(sw - 40.0);
            Rect::new((sw - w) / 2.0, sh * 0.14, w, list_h + 46.0)
        } else {
            let (x, y) = p.anchor;
            let below = y + 6.0;
            let y = if below + list_h > sh - 8.0 { (y - 30.0 - list_h).max(8.0) } else { below };
            Rect::new(x.min(sw - 292.0).max(8.0), y, 284.0, list_h)
        };
        if p.search.is_some() {
            let all = Rect::new(0.0, 0.0, sw, sh);
            self.canvas.fill(all, Color(0.0, 0.0, 0.0, if self.dark { 0.45 } else { 0.22 }));
        }
        self.canvas.panel(r, t.panel, t.line);
        self.hits.push((r, Hit::Chrome));

        let mut y = r.y + 6.0;
        if let Some(q) = &p.search {
            let field = Rect::new(r.x + 46.0, r.y, r.w - 62.0, 46.0);
            self.canvas.text("\u{E721}", &self.fonts.icons, Rect::new(r.x + 14.0, r.y, 24.0, 46.0), t.muted, Align::Center);
            if q.is_empty() {
                self.canvas.text(p.prompt, &self.fonts.list, field, t.faint, Align::Left);
            } else {
                self.canvas.text(q, &self.fonts.list, field, t.text, Align::Left);
            }
            let cx = field.x + self.text_width(q, &self.fonts.list).min(field.w);
            self.canvas.fill(Rect::new(cx, r.y + 14.0, 1.6, 18.0), t.text);
            self.canvas.fill(Rect::new(r.x, r.y + 46.0, r.w, 1.0), t.line);
            y += 46.0;
        }
        if p.items.is_empty() {
            let empty = Rect::new(r.x, y, r.w, POPUP_ROW_H);
            self.canvas.text(p.empty, &self.fonts.label, empty, t.muted, Align::Center);
        }
        for (n, item) in p.items.iter().enumerate().skip(p.scroll).take(POPUP_ROWS) {
            let q = Rect::new(r.x + 6.0, y, r.w - 12.0, POPUP_ROW_H - 2.0);
            if n == p.sel {
                self.canvas.fill_round(q, 5.0, t.hover);
            } else if mouse.is_some_and(|(x, y)| q.contains(x, y)) {
                self.canvas.fill_round(q, 5.0, Color(t.hover.0, t.hover.1, t.hover.2, t.hover.3 * 0.5));
            }
            // Private-use characters come from the icon font.
            let is_symbol = item.icon.starts_with(|c| ('\u{E000}'..'\u{F8FF}').contains(&c));
            let font = if is_symbol { &self.fonts.icons } else { &self.fonts.label_bold };
            self.canvas.text(item.icon, font, Rect::new(q.x + 4.0, q.y, 32.0, q.h), t.muted, Align::Center);
            let text = Rect::new(q.x + 44.0, q.y, q.w - 54.0, q.h);
            let wide_hint = p.search.is_some() && !item.hint.is_empty();
            let title = Rect { w: if wide_hint { text.w * 0.45 } else { text.w }, ..text };
            self.canvas.text(&item.title, &self.fonts.label, title, t.text, Align::Left);
            let hint = if wide_hint { Rect::new(text.x + text.w * 0.5, text.y, text.w * 0.5, text.h) } else { text };
            self.canvas.text(&item.hint, &self.fonts.small, hint, t.muted, Align::Right);
            self.hits.push((q, Hit::PopupRow(n)));
            y += POPUP_ROW_H;
        }
    }
}

pub fn page_name(title: &str) -> &str {
    if title.trim().is_empty() {
        "Untitled"
    } else {
        title
    }
}

/// What a button does, and the keys that do the same.
fn tip(hit: Hit, s: &Scene, dark: bool) -> Option<(&'static str, &'static str)> {
    Some(match hit {
        Hit::PageMenu(_) => ("Move, delete and more", ""),
        Hit::PageToggle(_) => ("Show or hide subpages", ""),
        Hit::Subpage(_) => ("Add a page inside", ""),
        Hit::CloseTab(_) => ("Close tab", "Ctrl+W"),
        Hit::NewTab => ("New tab", "Ctrl+T"),
        Hit::Back => ("Back", "Alt+←"),
        Hit::Forward => ("Forward", "Alt+→"),
        Hit::MoreCrumbs => ("Pages in between", ""),
        Hit::Theme if dark => ("Light mode", "Ctrl+Shift+L"),
        Hit::Theme => ("Dark mode", "Ctrl+Shift+L"),
        Hit::Folder => ("Open the folder with your pages", ""),
        Hit::Trash => ("Trash", ""),
        Hit::Quick => ("Quick notes", ""),
        Hit::Pin if s.on_top => ("Stop keeping on top", ""),
        Hit::Pin => ("Keep on top", ""),
        Hit::Expand => ("Open the full window", "Ctrl+M"),
        Hit::Updates if s.newer => ("See what is new and update", ""),
        Hit::Updates => ("Check for updates", ""),
        Hit::PanelClose => ("Close", "Esc"),
        Hit::Sidebar if s.sidebar => ("Hide side bar", "Ctrl+\\"),
        Hit::Sidebar => ("Show side bar", "Ctrl+\\"),
        Hit::Minimize => ("Minimize", ""),
        Hit::Maximize if s.maximized => ("Restore", ""),
        Hit::Maximize => ("Maximize", ""),
        Hit::Close if s.small => ("Put away", "Esc"),
        Hit::Close => ("Close", "Alt+F4"),
        Hit::Handle(_) => ("Drag to move, click for options", ""),
        Hit::Plus(_) => ("Add a block below", "/"),
        Hit::Flip(i) if matches!(s.ed.block(i).kind, Kind::Toggle { .. }) => ("Open or close", "Ctrl+Enter"),
        Hit::Resize(_) => ("Drag to resize", ""),
        Hit::AddRow(_) => ("Add a row", ""),
        Hit::AddColumn(_) => ("Add a column", ""),
        Hit::Style(BOLD) => ("Bold", "Ctrl+B"),
        Hit::Style(ITALIC) => ("Italic", "Ctrl+I"),
        Hit::Style(UNDERLINE) => ("Underline", "Ctrl+U"),
        Hit::Style(STRIKE) => ("Strikethrough", "Ctrl+Shift+S"),
        Hit::Style(_) => ("Code", "Ctrl+E"),
        Hit::MakeLink => ("Link", "Ctrl+K"),
        Hit::FindStep(true) => ("Previous match", "Shift+Enter"),
        Hit::FindStep(false) => ("Next match", "Enter"),
        Hit::FindMore => ("Replace", "Ctrl+H"),
        Hit::FindClose => ("Close", "Esc"),
        _ => return None,
    })
}

/// Shares out the width of a table: columns get what they want, and when that is too much, the
/// widest ones give in first.
fn fit(wanted: &[f32], room: f32) -> Vec<f32> {
    let mut limit = f32::MAX;
    if wanted.iter().sum::<f32>() > room {
        let mut sorted = wanted.to_vec();
        sorted.sort_by(f32::total_cmp);
        let mut left = room;
        for (n, w) in sorted.iter().enumerate() {
            limit = left / (sorted.len() - n) as f32;
            if *w > limit {
                break;
            }
            left -= w;
        }
    }
    wanted.iter().map(|w| w.min(limit)).collect()
}

fn placeholder(kind: Kind, focused: bool) -> Option<&'static str> {
    match kind {
        Kind::Title => Some("Untitled"),
        Kind::H1 => Some("Heading 1"),
        Kind::H2 => Some("Heading 2"),
        Kind::H3 => Some("Heading 3"),
        Kind::Toggle { .. } => Some("Toggle"),
        Kind::Text if focused => Some("Type '/' for commands"),
        Kind::Todo { .. } if focused => Some("To-do"),
        Kind::Bullet | Kind::Number if focused => Some("List"),
        Kind::Quote if focused => Some("Quote"),
        Kind::Callout if focused => Some("Callout"),
        _ => None,
    }
}

/// 1. a. i. depending on nesting, like Notion.
fn number_label(n: u32, indent: u8) -> String {
    match indent % 3 {
        1 => {
            let (mut n, mut s) = (n, String::new());
            while n > 0 {
                s.insert(0, (b'a' + ((n - 1) % 26) as u8) as char);
                n = (n - 1) / 26;
            }
            s + "."
        }
        2 => {
            const ROMAN: [(u32, &str); 13] = [
                (1000, "m"),
                (900, "cm"),
                (500, "d"),
                (400, "cd"),
                (100, "c"),
                (90, "xc"),
                (50, "l"),
                (40, "xl"),
                (10, "x"),
                (9, "ix"),
                (5, "v"),
                (4, "iv"),
                (1, "i"),
            ];
            let (mut n, mut s) = (n, String::new());
            for (v, r) in ROMAN {
                while n >= v {
                    s += r;
                    n -= v;
                }
            }
            s + "."
        }
        _ => format!("{n}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_columns_make_room_first() {
        assert_eq!(fit(&[120.0, 150.0], 700.0), [120.0, 150.0]);
        assert_eq!(fit(&[120.0, 900.0, 300.0], 700.0), [120.0, 290.0, 290.0]);
        assert_eq!(fit(&[200.0; 4], 400.0), [100.0; 4]);
    }

    #[test]
    fn nested_numbers_use_letters_then_roman() {
        assert_eq!(number_label(4, 0), "4.");
        assert_eq!(number_label(28, 1), "ab.");
        assert_eq!(number_label(14, 2), "xiv.");
    }
}
