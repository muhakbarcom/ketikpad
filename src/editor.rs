//! Editing operations on a document. Knows nothing about windows or pixels.

use crate::markdown;
use crate::model::*;
use crate::table::{self, Cell, TableOp, BREAK};
use std::{ops::RangeInclusive, rc::Rc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub b: usize,
    pub c: usize,
}

pub const fn pos(b: usize, c: usize) -> Pos {
    Pos { b, c }
}

struct Snapshot {
    blocks: Blocks,
    caret: Pos,
    anchor: Pos,
}

#[derive(Clone, Copy, PartialEq)]
enum Run {
    Typing,
    Deleting,
}

pub struct Editor {
    pub blocks: Blocks,
    pub caret: Pos,
    pub anchor: Pos,
    /// Inline style for the next typed character, when it differs from its neighbour.
    pending: Option<u8>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    run: Option<(Run, Pos)>,
    /// Grows with every change, so the owner can tell when to save.
    pub revision: u64,
}

impl Editor {
    pub fn new(blocks: Blocks) -> Self {
        let mut e = Self {
            blocks,
            caret: Pos::default(),
            anchor: Pos::default(),
            pending: None,
            undo: Vec::new(),
            redo: Vec::new(),
            run: None,
            revision: 0,
        };
        e.normalize();
        e
    }

    // ------------------------------------------------------------ basics

    pub fn block(&self, i: usize) -> &Block {
        &self.blocks[i]
    }

    fn edit(&mut self, i: usize) -> &mut Block {
        Rc::make_mut(&mut self.blocks[i])
    }

    fn kind(&self) -> Kind {
        self.blocks[self.caret.b].kind
    }

    pub fn len(&self, i: usize) -> usize {
        self.blocks[i].text.len()
    }

    pub fn selection(&self) -> Option<(Pos, Pos)> {
        (self.caret != self.anchor).then(|| (self.caret.min(self.anchor), self.caret.max(self.anchor)))
    }

    pub fn move_to(&mut self, p: Pos, extend: bool) {
        self.caret = p;
        if !extend {
            self.anchor = p;
        }
        self.pending = None;
        self.run = None;
    }

    pub fn select(&mut self, a: Pos, b: Pos) {
        self.anchor = a;
        self.move_to(b, true);
    }

    /// Restores the invariants every other operation relies on.
    fn normalize(&mut self) {
        if self.blocks.first().is_none_or(|b| b.kind != Kind::Title) {
            self.blocks.insert(0, Rc::new(Block::new(Kind::Title, 0, "")));
        }
        if self.block(0).text.iter().any(|c| c.c == '\n') {
            self.edit(0).text.iter_mut().filter(|c| c.c == '\n').for_each(|c| c.c = ' ');
        }
        if self.blocks.len() == 1 {
            self.blocks.push(Rc::new(Block::new(Kind::Text, 0, "")));
        }
        for i in 1..self.blocks.len() {
            if self.blocks[i].kind == Kind::Table {
                let mut fixed = (*self.blocks[i]).clone();
                table::repair(&mut fixed);
                if fixed != *self.blocks[i] {
                    self.blocks[i] = Rc::new(fixed);
                }
            }
            let max = if i == 1 { 0 } else { (self.blocks[i - 1].indent + 1).min(MAX_INDENT) };
            if self.blocks[i].indent > max {
                self.edit(i).indent = max;
            }
            if self.blocks[i].kind == Kind::Title {
                self.edit(i).kind = Kind::H1;
            }
        }
        self.caret = self.clamp(self.caret);
        self.anchor = self.clamp(self.anchor);
    }

    pub fn clamp(&self, p: Pos) -> Pos {
        let b = p.b.min(self.blocks.len() - 1);
        pos(b, p.c.min(self.len(b)))
    }

    /// Finishes an edit: caret at `p` and visible, nothing selected.
    fn done(&mut self, p: Pos) {
        self.caret = p;
        self.anchor = p;
        self.normalize();
        self.reveal(self.caret.b);
        self.revision += 1;
    }

    /// Selects a piece of text, opening whatever toggles hide it.
    pub fn show(&mut self, a: Pos, z: Pos) {
        if !visible(&self.blocks).contains(&z.b) {
            self.reveal(z.b);
            self.revision += 1;
        }
        self.select(a, z);
    }

    /// Every place in the page where `query` occurs, ignoring case, as block and characters.
    pub fn find(&self, query: &str) -> Vec<(usize, usize, usize)> {
        let query: Vec<char> = query.chars().collect();
        let mut out = Vec::new();
        if query.is_empty() {
            return out;
        }
        let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
        for (i, b) in self.blocks.iter().enumerate() {
            let mut c = 0;
            while c + query.len() <= b.text.len() {
                if b.text[c..].iter().zip(&query).all(|(t, &q)| same(t.c, q)) {
                    out.push((i, c, c + query.len()));
                    c += query.len();
                } else {
                    c += 1;
                }
            }
        }
        out
    }

    /// Puts `with` in place of every hit, as one step to undo. The caret goes after the last one.
    pub fn replace(&mut self, hits: &[(usize, usize, usize)], with: &str) {
        let Some(&(b, last, _)) = hits.last() else { return };
        self.checkpoint();
        let n = with.chars().count();
        // Hits further left in the same block move the last one along.
        let earlier = hits.iter().filter(|h| h.0 == b && h.1 < last);
        let end = earlier.fold(last + n, |end, h| end + n - (h.2 - h.1));
        for &(i, a, z) in hits.iter().rev() {
            let old = self.block(i).text[a];
            let new = chars(with, old.s).into_iter().map(|c| Ch { l: old.l, ..c });
            self.edit(i).text.splice(a..z, new);
        }
        self.done(pos(b, end));
    }

    /// Opens every closed toggle that hides block `i`.
    fn reveal(&mut self, i: usize) {
        let mut level = self.block(i).indent;
        for p in (0..i).rev() {
            if self.block(p).indent < level {
                level = self.block(p).indent;
                if self.block(p).kind == (Kind::Toggle { open: false }) {
                    self.edit(p).kind = Kind::Toggle { open: true };
                }
            }
        }
    }

    // ------------------------------------------------------------ undo

    fn snapshot(&self) -> Snapshot {
        Snapshot { blocks: self.blocks.clone(), caret: self.caret, anchor: self.anchor }
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.snapshot());
        if self.undo.len() > 500 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.run = None;
    }

    /// Like `checkpoint`, but consecutive keystrokes of one kind undo together.
    fn checkpoint_run(&mut self, run: Run) {
        if self.run != Some((run, self.caret)) || self.selection().is_some() {
            self.checkpoint();
        }
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(s);
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(s);
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.blocks = s.blocks;
        self.caret = s.caret;
        self.anchor = s.anchor;
        self.pending = None;
        self.run = None;
        self.revision += 1;
    }

    // ------------------------------------------------------------ typing

    /// Style the next typed character will get.
    pub fn typing_style(&self) -> u8 {
        let b = &self.blocks[self.caret.b];
        if !b.kind.is_styled() {
            return 0;
        }
        self.pending.unwrap_or_else(|| self.caret.c.checked_sub(1).map_or(0, |i| b.text[i].s))
    }

    /// Text typed inside a link belongs to it; text typed at either end does not.
    pub fn typing_link(&self) -> u32 {
        let text = &self.block(self.caret.b).text;
        let before = self.caret.c.checked_sub(1).map_or(0, |i| text[i].l);
        if text.get(self.caret.c).is_some_and(|c| c.l == before) { before } else { 0 }
    }

    pub fn type_char(&mut self, c: char) {
        // A new word starts a new undo step.
        let prev = self.caret.c.checked_sub(1).and_then(|i| self.blocks[self.caret.b].text.get(i));
        if prev.is_some_and(|p| p.c.is_whitespace()) && !c.is_whitespace() {
            self.run = None;
        }
        self.checkpoint_run(Run::Typing);
        self.remove_selection();
        self.leave_solid();
        let (at, s, l) = (self.caret, self.typing_style(), self.typing_link());
        self.edit(at.b).text.insert(at.c, Ch { c, s, l });
        self.done(pos(at.b, at.c + 1));
        self.pending = None;
        self.run = Some((Run::Typing, self.caret));
        self.autoformat(c);
    }

    /// Dividers and page links hold no text, so typing on one continues in a new line below.
    fn leave_solid(&mut self) {
        if self.kind().is_solid() {
            let indent = self.block(self.caret.b).indent;
            self.insert_after(self.caret.b, Block::new(Kind::Text, indent, ""));
        }
    }

    fn autoformat(&mut self, typed: char) {
        let at = self.caret;
        let kind = self.kind();
        if !kind.is_styled() {
            return;
        }
        let from = self.cell(at).map_or(0, |c| c.start);
        let before: String = self.block(at.b).text[from..at.c].iter().map(|c| c.c).collect();

        let shortcut = match before.as_str() {
            "# " => Some(Kind::H1),
            "## " => Some(Kind::H2),
            "### " => Some(Kind::H3),
            "- " | "* " | "+ " => Some(Kind::Bullet),
            "[] " | "[ ] " => Some(Kind::Todo { done: false }),
            "[x] " => Some(Kind::Todo { done: true }),
            "> " => Some(Kind::Toggle { open: true }),
            "\" " | "| " => Some(Kind::Quote),
            "! " => Some(Kind::Callout),
            "```" => Some(Kind::Code),
            "---" => Some(Kind::Divider),
            s if typed == ' ' && s.len() > 2 && s.len() < 6 && s.ends_with(". ") => {
                s[..s.len() - 2].bytes().all(|b| b.is_ascii_digit()).then_some(Kind::Number)
            }
            _ => None,
        };
        if let Some(to) = shortcut.filter(|&k| k != kind && kind != Kind::Table && (kind == Kind::Text || k.is_list())) {
            self.checkpoint();
            self.edit(at.b).text.drain(..at.c);
            self.caret.c = 0;
            self.convert(at.b, to);
            return;
        }

        if before.ends_with("->") && self.block(at.b).text[at.c - 1].s & CODE == 0 {
            self.checkpoint();
            let text = &mut self.edit(at.b).text;
            text.remove(at.c - 1);
            text[at.c - 2].c = '→';
            self.done(pos(at.b, at.c - 1));
            return;
        }

        if typed == ')' && self.close_link() {
            return;
        }

        for (mark, style) in [("**", BOLD), ("~~", STRIKE), ("`", CODE), ("*", ITALIC), ("_", ITALIC)] {
            if before.ends_with(mark) && self.close_inline(mark.len(), typed, style) {
                return;
            }
        }
    }

    /// Turns `**text**` into bold text once the closing marker is typed.
    fn close_inline(&mut self, n: usize, mark: char, style: u8) -> bool {
        let at = self.caret;
        let t = &self.block(at.b).text;
        let is_mark = |i: usize| t[i].c == mark && t[i].s & CODE == 0;
        let Some(end) = at.c.checked_sub(n) else { return false };
        if end < n + 1 || !(end..at.c).all(is_mark) || is_mark(end - 1) || t[end - 1].c.is_whitespace() {
            return false;
        }
        let from = self.cell(at).map_or(0, |c| c.start);
        let Some(open) = (from..end.saturating_sub(n)).rev().find(|&i| (i..i + n).all(is_mark)) else { return false };
        let boundary = open == from || !(is_mark(open - 1) || t[open - 1].c.is_alphanumeric());
        if !boundary || t[open + n].c.is_whitespace() || style == CODE && t[open..end].iter().any(|c| matches!(c.c, '\n' | BREAK)) {
            return false;
        }
        self.checkpoint();
        let text = &mut self.edit(at.b).text;
        text.drain(end..at.c);
        text.drain(open..open + n);
        text[open..end - n].iter_mut().for_each(|c| c.s |= style);
        let base = if open > from { text[open - 1].s } else { 0 };
        self.done(pos(at.b, end - n));
        self.pending = Some(base & !style);
        true
    }

    /// Turns `[text](address)` into a link once the last bracket is typed.
    fn close_link(&mut self) -> bool {
        let at = self.caret;
        let t = &self.block(at.b).text[..at.c];
        if t[at.c - 1].s & CODE != 0 {
            return false;
        }
        let from = self.cell(at).map_or(0, |c| c.start);
        let Some(mid) = (from + 1..at.c).rev().find(|&i| t[i - 1].c == ']' && t[i].c == '(') else { return false };
        let Some(open) = t[..mid - 1].iter().rposition(|c| c.c == '[').filter(|&i| i >= from) else { return false };
        let url: String = t[mid + 1..at.c - 1].iter().map(|c| c.c).collect();
        if open + 1 == mid - 1 || !is_url(&url) {
            return false;
        }
        self.checkpoint();
        let link = link_to(&url);
        let text = &mut self.edit(at.b).text;
        text.drain(mid - 1..at.c);
        text.remove(open);
        text[open..mid - 2].iter_mut().for_each(|c| c.l = link);
        self.done(pos(at.b, mid - 2));
        true
    }

    // ------------------------------------------------------------ links

    /// The whole link the text at `p` belongs to, if any.
    pub fn link_around(&self, p: Pos) -> Option<(Pos, Pos, String)> {
        let found = links(&self.block(p.b).text).into_iter().find(|&(a, z, _)| (a..=z).contains(&p.c))?;
        Some((pos(p.b, found.0), pos(p.b, found.1), found.2))
    }

    /// Whether the selection holds text that can be a link.
    pub fn can_link(&self) -> bool {
        self.selected_text().iter().any(|&(i, a, z)| self.block(i).text[a..z].iter().any(|c| !c.c.is_whitespace()))
    }

    /// Address the selection links to, if all of it leads to the same place.
    pub fn selected_link(&self) -> Option<String> {
        let all = self.selected_text();
        let mut found = all.iter().flat_map(|&(i, a, z)| &self.block(i).text[a..z]).map(|c| c.l);
        let first = found.next().filter(|&l| l != 0)?;
        found.all(|l| l == first).then(|| address(first).to_string())
    }

    /// Links the selected text to an address, or nowhere, and goes on after it.
    pub fn set_link(&mut self, url: Option<&str>) {
        let link = url.map_or(0, link_to);
        self.checkpoint();
        for (i, a, z) in self.selected_text() {
            self.edit(i).text[a..z].iter_mut().for_each(|c| c.l = link);
        }
        let end = self.selection().map_or(self.caret, |s| s.1);
        self.done(end);
    }

    /// Block and characters of every selected piece of text that may carry styles.
    fn selected_text(&self) -> Vec<(usize, usize, usize)> {
        let Some((a, z)) = self.selection() else { return Vec::new() };
        let blocks = (a.b..=z.b).filter(|&i| self.block(i).kind.is_styled());
        blocks.map(|i| (i, if i == a.b { a.c } else { 0 }, if i == z.b { z.c } else { self.len(i) })).collect()
    }

    // ------------------------------------------------------------ structure

    fn insert_after(&mut self, i: usize, block: Block) {
        self.blocks.insert(i + 1, Rc::new(block));
        self.caret = pos(i + 1, 0);
        self.anchor = self.caret;
    }

    pub fn enter(&mut self) {
        if let Some(cell) = self.cell(self.caret) {
            // Down one row, and out of the table after the last one.
            let below = table::cells(&self.block(self.caret.b).text);
            let below = below.into_iter().find(|c| (c.row, c.col) == (cell.row + 1, cell.col));
            return match below {
                Some(c) => self.move_to(pos(self.caret.b, c.end), false),
                None => self.leave_table(),
            };
        }
        self.checkpoint();
        self.remove_selection();
        let at = self.caret;
        let b = self.block(at.b).clone();
        let empty = b.text.is_empty();
        match b.kind {
            Kind::Code => {
                // Carry the indentation of the current line over to the next one.
                let start = b.text[..at.c].iter().rposition(|c| c.c == '\n').map_or(0, |i| i + 1);
                let ws = b.text[start..at.c].iter().take_while(|c| matches!(c.c, ' ' | '\t'));
                let mut ins = vec![Ch { c: '\n', s: 0, l: 0 }];
                ins.extend(ws);
                let c = at.c + ins.len();
                self.edit(at.b).text.splice(at.c..at.c, ins);
                return self.done(pos(at.b, c));
            }
            k if empty && k != Kind::Title && !k.is_solid() && (k != Kind::Text || b.indent > 0) => {
                // Enter on an empty item leaves the list, one level at a time.
                if b.indent > 0 {
                    self.shift_subtree(at.b, -1);
                } else {
                    self.edit(at.b).kind = Kind::Text;
                }
                return self.done(at);
            }
            _ => {}
        }
        if at.c == 0 && !empty && b.kind != Kind::Title {
            // Splitting at the very start pushes the whole block (and its children) down.
            let kind = match b.kind {
                Kind::Todo { .. } => Kind::Todo { done: false },
                k if k.is_list() => k,
                _ => Kind::Text,
            };
            self.blocks.insert(at.b, Rc::new(Block::new(kind, b.indent, "")));
            return self.done(pos(at.b + 1, 0));
        }
        if b.kind == Kind::Title && at.c == b.text.len() && self.block(1).kind == Kind::Text && self.len(1) == 0 {
            // A new page already has an empty first line; use it.
            return self.done(pos(1, 0));
        }
        let next_kind = match b.kind {
            Kind::Todo { .. } => Kind::Todo { done: false },
            Kind::Toggle { open: true } => Kind::Text,
            k if k.is_list() => k,
            _ => Kind::Text,
        };
        let mut next = Block::new(next_kind, b.indent, "");
        next.text = self.edit(at.b).text.split_off(at.c);
        let mut after = at.b;
        match b.kind {
            Kind::Toggle { open: true } => next.indent = (b.indent + 1).min(MAX_INDENT),
            Kind::Toggle { open: false } => after = subtree_end(&self.blocks, at.b) - 1,
            _ => {}
        }
        self.insert_after(after, next);
        self.done(self.caret);
    }

    /// Goes on writing below the table, in the empty line there if it has one.
    fn leave_table(&mut self) {
        let next = self.caret.b + 1;
        if self.blocks.get(next).is_some_and(|b| b.kind == Kind::Text && b.text.is_empty()) {
            self.move_to(pos(next, 0), false);
        } else {
            self.new_block_below(self.caret.b);
        }
    }

    /// Adds an empty paragraph below block `i` without splitting it.
    pub fn new_block_below(&mut self, i: usize) {
        self.checkpoint();
        let end = match self.block(i).kind {
            Kind::Toggle { open: false } => subtree_end(&self.blocks, i) - 1,
            _ => i,
        };
        let indent = self.block(i).indent;
        self.insert_after(end, Block::new(Kind::Text, indent, ""));
        self.done(self.caret);
    }

    /// Line break inside the block (Shift+Enter).
    pub fn soft_break(&mut self) {
        if self.kind() == Kind::Title {
            return self.enter();
        }
        self.insert_text("\n");
    }

    pub fn insert_text(&mut self, text: &str) {
        self.checkpoint();
        self.remove_selection();
        self.leave_solid();
        let (at, s, l) = (self.caret, self.typing_style(), self.typing_link());
        let ins = text.chars().map(|c| Ch { c, s: if c == '\n' { s & !CODE } else { s }, l });
        let ins: Vec<Ch> = if self.kind() == Kind::Table { ins.map(table::into_cell).collect() } else { ins.collect() };
        let c = at.c + ins.len();
        self.edit(at.b).text.splice(at.c..at.c, ins);
        self.done(pos(at.b, c));
    }

    fn remove_selection(&mut self) {
        let Some((a, z)) = self.selection() else { return };
        if (a.b..=z.b).any(|i| self.block(i).kind == Kind::Table) {
            return self.remove_around_tables(a, z);
        }
        let tail = self.block(z.b).text[z.c..].to_vec();
        let first = self.edit(a.b);
        first.text.truncate(a.c);
        if first.kind.is_solid() {
            first.kind = Kind::Text;
            first.lang.clear();
        }
        append(first, tail);
        self.blocks.drain(a.b + 1..=z.b);
        self.caret = a;
        self.anchor = a;
        self.pending = None;
        self.normalize();
    }

    /// Tables keep their shape: selected cells are emptied, and only a table selected from its
    /// first to its last character goes away.
    fn remove_around_tables(&mut self, a: Pos, z: Pos) {
        let whole = |e: &Self, i: usize| a <= pos(i, 0) && z >= pos(i, e.len(i)) && a.b != z.b;
        let kept = |e: &Self, i: usize| e.block(i).kind == Kind::Table && !whole(e, i);
        let (keep_a, keep_z) = (kept(self, a.b), kept(self, z.b));
        if keep_z {
            let from = if a.b == z.b { a.c } else { 0 };
            self.empty_cells(z.b, from, z.c);
        }
        if keep_a && a.b != z.b {
            self.empty_cells(a.b, a.c, self.len(a.b));
        }
        if a.b != z.b {
            for i in [a.b, z.b] {
                if self.block(i).kind == Kind::Table && whole(self, i) {
                    let indent = self.block(i).indent;
                    self.blocks[i] = Rc::new(Block::new(Kind::Text, indent, ""));
                }
            }
            let tail = if keep_z { Vec::new() } else { self.block(z.b).text.get(z.c..).unwrap_or_default().to_vec() };
            let mut last = z.b;
            if !keep_a {
                let first = self.edit(a.b);
                first.text.truncate(a.c);
                if first.kind.is_solid() {
                    first.kind = Kind::Text;
                    first.lang.clear();
                }
                append(first, tail);
            } else if !tail.is_empty() {
                self.edit(z.b).text = tail;
                last -= 1;
            }
            if keep_z {
                last -= 1;
            }
            self.blocks.drain(a.b + 1..=last);
        }
        self.caret = a;
        self.anchor = a;
        self.pending = None;
        self.normalize();
    }

    fn empty_cells(&mut self, i: usize, from: usize, to: usize) {
        let mut c = 0;
        self.edit(i).text.retain(|ch| {
            c += 1;
            !(from < c && c <= to) || table::is_edge(ch.c)
        });
    }

    // ------------------------------------------------------------ tables

    /// The table cell at `p`, if it is in a table.
    pub fn cell(&self, p: Pos) -> Option<Cell> {
        let b = self.block(p.b);
        (b.kind == Kind::Table).then(|| table::cell_at(&b.text, p.c))
    }

    /// Goes to the next cell or the one before, adding a row at the end.
    fn step_cell(&mut self, cell: Cell, back: bool) {
        let b = self.caret.b;
        let all = table::cells(&self.block(b).text);
        let n = all.iter().position(|c| *c == cell).unwrap_or(0);
        let to = if back { n.checked_sub(1) } else { Some(n + 1) };
        match to.map(|n| all.get(n)) {
            Some(Some(c)) => self.move_to(pos(b, c.end), false),
            Some(None) => {
                self.table_op(b, TableOp::RowBelow);
                let start = table::cells(&self.block(b).text)[n + 1].start;
                self.move_to(pos(b, start), false);
            }
            None => {}
        }
    }

    /// Changes the shape of table `i`, next to the caret's cell or else at its end.
    pub fn table_op(&mut self, i: usize, op: TableOp) {
        let mut cells = table::read(&self.block(i).text);
        let at = if self.caret.b == i { self.caret.c } else { self.len(i) };
        let Some(Cell { mut row, mut col, .. }) = self.cell(pos(i, at)) else { return };
        let mut letters: Vec<char> = self.block(i).lang.chars().collect();
        let width = letters.len();
        self.checkpoint();
        match op {
            TableOp::RowAbove | TableOp::RowBelow => {
                row += (op == TableOp::RowBelow) as usize;
                cells.insert(row, vec![Vec::new(); width]);
            }
            TableOp::ColumnLeft | TableOp::ColumnRight => {
                col += (op == TableOp::ColumnRight) as usize;
                cells.iter_mut().for_each(|r| r.insert(col, Vec::new()));
                letters.insert(col, '-');
            }
            TableOp::DeleteRow if cells.len() > 1 => {
                cells.remove(row);
                row = row.min(cells.len() - 1);
            }
            TableOp::DeleteColumn if width > 1 => {
                cells.iter_mut().for_each(|r| drop(r.remove(col)));
                letters.remove(col);
                col = col.min(width - 2);
            }
            TableOp::DeleteRow | TableOp::DeleteColumn => {
                // Nothing would be left of the table.
                let indent = self.block(i).indent;
                self.blocks[i] = Rc::new(Block::new(Kind::Text, indent, ""));
                return self.done(pos(i, 0));
            }
            TableOp::Align(to) => letters[col] = if letters[col] == to { '-' } else { to },
        }
        let b = self.edit(i);
        b.text = table::write(&cells);
        b.lang = letters.into_iter().collect();
        self.goto_cell(i, row, col);
    }

    /// Adds an empty row below the table or a column on its right, and goes there.
    pub fn grow_table(&mut self, i: usize, column: bool) {
        let cells = table::cells(&self.block(i).text);
        let last = cells[cells.len() - 1];
        let from = cells.iter().find(|c| if column { c.col == last.col } else { c.row == last.row });
        self.move_to(pos(i, from.map_or(0, |c| c.end)), false);
        self.table_op(i, if column { TableOp::ColumnRight } else { TableOp::RowBelow });
    }

    fn goto_cell(&mut self, i: usize, row: usize, col: usize) {
        let cell = table::cells(&self.block(i).text).into_iter().find(|c| (c.row, c.col) == (row, col));
        self.done(pos(i, cell.map_or(0, |c| c.end)));
    }

    /// Writes the cells of another table over this one, starting at the caret and growing as needed.
    fn fill_cells(&mut self, from: &Block) {
        let i = self.caret.b;
        let Some(at) = self.cell(self.caret) else { return };
        let mut cells = table::read(&self.block(i).text);
        let new = table::read(&from.text);
        let (mut row, mut col) = (at.row, at.col);
        for (r, line) in new.into_iter().enumerate() {
            row = at.row + r;
            if row == cells.len() {
                cells.push(Vec::new());
            }
            for (c, cell) in line.into_iter().enumerate() {
                col = at.col + c;
                if col >= cells[row].len() {
                    cells[row].resize(col + 1, Vec::new());
                }
                cells[row][col] = cell;
            }
        }
        self.edit(i).text = table::write(&cells);
        self.normalize();
        self.goto_cell(i, row, col);
    }

    /// Sets the width a picture is shown at; 0 is its own size.
    pub fn set_width(&mut self, i: usize, width: u32) {
        let Some((file, old, about)) = self.block(i).image() else { return };
        if old != width {
            let new = Block::picture(self.block(i).indent, file, width, about);
            self.checkpoint();
            self.blocks[i] = Rc::new(new);
            self.revision += 1;
        }
    }

    pub fn set_about(&mut self, i: usize, about: &str) {
        let Some((file, width, _)) = self.block(i).image() else { return };
        let new = Block::picture(self.block(i).indent, file, width, about);
        self.checkpoint();
        self.blocks[i] = Rc::new(new);
        self.revision += 1;
    }

    /// Adds a picture where the caret is.
    pub fn insert_picture(&mut self, file: &str) {
        self.checkpoint();
        self.place_solid(self.caret.b, Block::picture(0, file, 0, ""));
    }

    pub fn delete_selection(&mut self) -> bool {
        if self.selection().is_none() {
            return false;
        }
        self.checkpoint();
        self.remove_selection();
        self.done(self.caret);
        true
    }

    pub fn backspace(&mut self, word: bool) {
        if self.delete_selection() {
            return;
        }
        let at = self.caret;
        if let Some(cell) = self.cell(at).filter(|c| c.start == at.c) {
            // Between cells there is nothing to delete; an empty table goes as a whole.
            if at.c > 0 {
                return self.step_cell(cell, true);
            }
            if self.block(at.b).text.iter().all(|c| table::is_edge(c.c)) {
                self.checkpoint();
                self.edit(at.b).text.clear();
                self.convert(at.b, Kind::Text);
            }
            return;
        }
        if at.c > 0 {
            self.checkpoint_run(Run::Deleting);
            let to = if word { self.word_left(at) } else { self.left(at) };
            self.edit(at.b).text.drain(to.c..at.c);
            self.done(to);
            self.pending = None;
            self.run = Some((Run::Deleting, self.caret));
            return;
        }
        if at.b == 0 {
            return;
        }
        self.checkpoint();
        if self.block(at.b).kind != Kind::Text {
            self.convert(at.b, Kind::Text);
        } else if self.block(at.b).indent > 0 {
            self.shift_subtree(at.b, -1);
            self.done(at);
        } else {
            let prev = self.prev_visible(at.b).unwrap_or(0);
            if self.block(prev).kind.is_solid() {
                self.blocks.remove(prev);
                self.done(pos(at.b - 1, 0));
            } else {
                self.join(prev, at.b);
            }
        }
    }

    pub fn delete(&mut self, word: bool) {
        if self.delete_selection() {
            return;
        }
        let at = self.caret;
        if self.cell(at).is_some_and(|c| c.end == at.c && at.c < self.len(at.b)) {
            return;
        }
        if at.c < self.len(at.b) {
            self.checkpoint_run(Run::Deleting);
            let to = if word { self.word_right(at) } else { self.right(at) };
            self.edit(at.b).text.drain(at.c..to.c);
            self.done(at);
            self.run = Some((Run::Deleting, self.caret));
        } else if self.kind().is_solid() {
            self.checkpoint();
            self.convert(at.b, Kind::Text);
        } else if let Some(next) = self.next_visible(at.b) {
            self.checkpoint();
            if self.block(next).kind.is_solid() {
                self.blocks.remove(next);
                self.done(at);
            } else {
                self.join(at.b, next);
            }
        }
    }

    fn join(&mut self, into: usize, from: usize) {
        let table = |i: usize| self.block(i).kind == Kind::Table;
        if table(into) || table(from) {
            // Text cannot flow in or out of a table, but an empty line next to it can go.
            let caret = if self.caret.b == from { pos(into, self.len(into)) } else { self.caret };
            if !table(from) && self.len(from) == 0 {
                self.blocks.remove(from);
                return self.done(caret);
            }
            if !table(into) && into > 0 && self.len(into) == 0 {
                self.blocks.remove(into);
                return self.done(pos(into, 0));
            }
            return self.done(caret);
        }
        let tail = self.block(from).text.clone();
        let c = self.len(into);
        append(self.edit(into), tail);
        self.blocks.remove(from);
        self.done(pos(into, c));
    }

    fn convert(&mut self, i: usize, to: Kind) {
        if self.block(i).kind == Kind::Title {
            return;
        }
        if to == Kind::Divider {
            return self.place_solid(i, Block::new(to, 0, ""));
        }
        let was = self.block(i).kind;
        let b = self.edit(i);
        b.kind = to;
        if to != Kind::Code && to != was {
            b.lang.clear();
        }
        if to == Kind::Table && was != to {
            let text = std::mem::take(&mut b.text);
            b.text = text.into_iter().map(table::into_cell).chain(chars("\t\t\n\t\t\n\t\t", 0)).collect();
        } else if was == Kind::Table && was != to {
            b.text.iter_mut().for_each(|c| *c = table::out_of_cell(if c.c == '\t' { Ch { c: ' ', ..*c } } else { *c }));
        }
        let b = self.edit(i);
        if !to.is_styled() {
            b.text.iter_mut().for_each(|c| (c.s, c.l) = (0, 0));
        }
        self.pending = None;
        self.done(self.caret);
    }

    /// Puts a divider or page link in place of an empty block `i`, or below a block with text.
    /// The caret goes to the line after it.
    fn place_solid(&mut self, i: usize, mut block: Block) {
        let here = self.block(i);
        let indent = here.indent;
        block.indent = indent;
        let mut at = i;
        if here.text.is_empty() && !here.kind.is_solid() && !matches!(here.kind, Kind::Title | Kind::Table) {
            self.blocks[i] = Rc::new(block);
        } else {
            self.insert_after(i, block);
            at += 1;
        }
        if self.blocks.get(at + 1).is_none_or(|b| b.kind != Kind::Text) {
            self.insert_after(at, Block::new(Kind::Text, indent, ""));
        }
        self.done(pos(at + 1, 0));
    }

    /// Adds a link to a page where the caret is.
    pub fn insert_link(&mut self, file: &str, title: &str) {
        self.checkpoint();
        self.place_solid(self.caret.b, Block::page_link(0, file, title));
    }

    /// Blocks touched by the selection, or the one holding the caret.
    pub fn selected_blocks(&self) -> RangeInclusive<usize> {
        self.selection().map_or(self.caret.b..=self.caret.b, |(a, z)| a.b..=z.b)
    }

    pub fn turn_into(&mut self, range: RangeInclusive<usize>, to: Kind) {
        self.checkpoint();
        if to == Kind::Divider {
            return self.convert(*range.end(), to);
        }
        let (caret, anchor) = (self.caret, self.anchor);
        let end = *range.end();
        if to == Kind::Table && self.blocks.get(end + 1).is_none_or(|b| b.kind != Kind::Text) {
            // Leave a line to go on writing after the table.
            let indent = self.block(end).indent;
            self.blocks.insert(subtree_end(&self.blocks, end), Rc::new(Block::new(Kind::Text, indent, "")));
        }
        for i in range {
            if !self.block(i).kind.is_solid() {
                self.convert(i, to);
            }
        }
        self.caret = self.clamp(caret);
        self.anchor = self.clamp(anchor);
    }

    fn shift_subtree(&mut self, i: usize, by: i8) {
        for j in i..subtree_end(&self.blocks, i) {
            let b = self.edit(j);
            b.indent = b.indent.saturating_add_signed(by).min(MAX_INDENT);
        }
    }

    pub fn indent(&mut self, out: bool) {
        if self.kind() == Kind::Code && self.selection().is_none() && !out {
            return self.insert_text("  ");
        }
        if let Some(cell) = self.cell(self.caret).filter(|_| self.anchor.b == self.caret.b) {
            return self.step_cell(cell, out);
        }
        let (caret, anchor) = (self.caret, self.anchor);
        let range = self.selected_blocks();
        self.checkpoint();
        let end = *range.end();
        let mut i = (*range.start()).max(1);
        while i <= end {
            let next = subtree_end(&self.blocks, i);
            if out && self.block(i).indent > 0 {
                self.shift_subtree(i, -1);
            } else if !out && i > 1 && self.block(i).indent <= self.block(i - 1).indent {
                self.shift_subtree(i, 1);
            }
            i = next;
        }
        self.done(caret);
        self.anchor = anchor;
    }

    /// Checks a to-do or opens/closes a toggle.
    pub fn flip(&mut self, i: usize) -> bool {
        let to = match self.block(i).kind {
            Kind::Todo { done } => Kind::Todo { done: !done },
            Kind::Toggle { open } => Kind::Toggle { open: !open },
            _ => return false,
        };
        self.checkpoint();
        self.edit(i).kind = to;
        let end = subtree_end(&self.blocks, i);
        let hidden = |p: Pos| to == (Kind::Toggle { open: false }) && p.b > i && p.b < end;
        if hidden(self.caret) || hidden(self.anchor) {
            self.caret = pos(i, self.len(i));
            self.anchor = self.caret;
        }
        self.revision += 1;
        true
    }

    // ------------------------------------------------------------ whole blocks

    pub fn duplicate(&mut self, i: usize) {
        if i == 0 {
            return;
        }
        self.checkpoint();
        let end = subtree_end(&self.blocks, i);
        let copy: Blocks = self.blocks[i..end].to_vec();
        self.blocks.splice(end..end, copy);
        self.done(pos(end, self.len(end)));
    }

    pub fn delete_block(&mut self, i: usize) {
        if i == 0 {
            return;
        }
        self.checkpoint();
        let to = self.prev_visible(i).unwrap_or(0);
        self.blocks.drain(i..subtree_end(&self.blocks, i));
        self.done(pos(to, self.len(to)));
    }

    /// Moves block `i` with its children so it lands before block `to`, at nesting `level`.
    pub fn move_block(&mut self, i: usize, to: usize, level: u8) {
        let end = subtree_end(&self.blocks, i);
        if i == 0 || to == 0 || (i..=end).contains(&to) {
            return;
        }
        self.checkpoint();
        self.shift_subtree(i, level as i8 - self.block(i).indent as i8);
        let caret = self.caret;
        let moved: Blocks = self.blocks.drain(i..end).collect();
        let at = if to > i { to - moved.len() } else { to };
        self.blocks.splice(at..at, moved);
        self.done(if (i..end).contains(&caret.b) { pos(at + caret.b - i, caret.c) } else { pos(at, 0) });
    }

    pub fn move_block_by(&mut self, up: bool) {
        let i = self.caret.b;
        if i == 0 {
            return;
        }
        let level = self.block(i).indent;
        if up {
            let to = (0..i).rev().find(|&p| self.block(p).indent <= level).unwrap_or(0);
            self.move_block(i, to, level);
        } else {
            let next = subtree_end(&self.blocks, i);
            if next < self.blocks.len() {
                // Step over the next sibling and everything inside it.
                self.move_block(i, subtree_end(&self.blocks, next), level);
            }
        }
    }

    // ------------------------------------------------------------ inline style

    pub fn toggle_style(&mut self, bit: u8) {
        let Some((a, z)) = self.selection() else {
            if self.kind().is_styled() {
                self.pending = Some(self.typing_style() ^ bit);
            }
            return;
        };
        self.checkpoint();
        let on = !self.selection_has(bit);
        for i in a.b..=z.b {
            if !self.block(i).kind.is_styled() {
                continue;
            }
            let from = if i == a.b { a.c } else { 0 };
            let to = if i == z.b { z.c } else { self.len(i) };
            for c in &mut self.edit(i).text[from..to] {
                if bit != CODE || !matches!(c.c, '\n' | BREAK) {
                    c.s = if on { c.s | bit } else { c.s & !bit };
                }
            }
        }
        self.normalize();
        self.revision += 1;
    }

    pub fn selection_has(&self, bit: u8) -> bool {
        let Some((a, z)) = self.selection() else { return self.typing_style() & bit != 0 };
        let mut any = false;
        for i in (a.b..=z.b).filter(|&i| self.block(i).kind.is_styled()) {
            let from = if i == a.b { a.c } else { 0 };
            let to = if i == z.b { z.c } else { self.len(i) };
            let table = self.block(i).kind == Kind::Table;
            for c in self.block(i).text[from..to].iter().filter(|c| !matches!(c.c, '\n' | BREAK) && !(table && c.c == '\t')) {
                if c.s & bit == 0 {
                    return false;
                }
                any = true;
            }
        }
        any
    }

    // ------------------------------------------------------------ clipboard

    pub fn copy(&self) -> Vec<Block> {
        let Some((a, z)) = self.selection() else { return Vec::new() };
        let mut out: Vec<Block> = self.blocks[a.b..=z.b].iter().map(|b| (**b).clone()).collect();
        let last = out.len() - 1;
        out[last].text.truncate(z.c);
        let skipped = self.cell(a).map_or(0, |c| c.col);
        out[0].text.drain(..a.c);
        if out[0].kind == Kind::Table && out[0].text.iter().any(|c| table::is_edge(c.c)) {
            if out[0].text.iter().any(|c| c.c == '\n') {
                // The first row begins somewhere in the middle; keep its cells in their columns.
                out[0].text.splice(0..0, chars(&"\t".repeat(skipped), 0));
            } else {
                out[0].lang = out[0].lang.chars().skip(skipped).collect();
            }
        } else if out[0].kind == Kind::Table {
            out[0].kind = Kind::Text;
            out[0].lang.clear();
            out[0].text.iter_mut().for_each(|c| *c = table::out_of_cell(*c));
        } else if last == 0 || a.c > 0 {
            out[0].kind = Kind::Text;
        } else if out[0].kind == Kind::Title {
            out[0].kind = Kind::H1;
        }
        out
    }

    pub fn paste(&mut self, mut new: Vec<Block>) {
        if new.is_empty() {
            return;
        }
        if matches!(self.kind(), Kind::Title | Kind::Code) {
            let rcs: Blocks = new.into_iter().map(Rc::new).collect();
            return self.insert_text(&markdown::to_clipboard(&rcs));
        }
        if self.kind() == Kind::Table {
            match &new[..] {
                [one] if one.kind == Kind::Table => {
                    self.checkpoint();
                    self.remove_selection();
                    return self.fill_cells(one);
                }
                [one] if !one.kind.is_solid() => {
                    self.checkpoint();
                    self.remove_selection();
                    let at = self.caret;
                    let text: Vec<Ch> = one.text.iter().map(|&c| table::into_cell(c)).collect();
                    let end = at.c + text.len();
                    self.edit(at.b).text.splice(at.c..at.c, text);
                    return self.done(pos(at.b, end));
                }
                _ => {
                    // Several blocks do not fit in a cell, so they go below the table.
                    let below = subtree_end(&self.blocks, self.caret.b) - 1;
                    self.checkpoint();
                    self.remove_selection();
                    let indent = self.block(self.caret.b).indent;
                    self.insert_after(below.min(self.blocks.len() - 1), Block::new(Kind::Text, indent, ""));
                }
            }
        }
        self.checkpoint();
        self.remove_selection();
        let at = self.caret;
        let here = self.block(at.b).clone();
        let base = new.iter().map(|b| b.indent).min().unwrap_or(0);
        for b in &mut new {
            b.indent = (b.indent - base + here.indent).min(MAX_INDENT);
        }
        let tail = self.edit(at.b).text.split_off(at.c);
        let mut i = at.b;
        if new[0].kind == Kind::Text && !here.kind.is_solid() {
            append(self.edit(i), new.remove(0).text);
        } else if here.text.is_empty() && here.kind == Kind::Text {
            self.blocks[i] = Rc::new(new.remove(0));
        }
        for b in new {
            i += 1;
            self.blocks.insert(i, Rc::new(b));
        }
        if (!self.block(i).kind.is_styled() || self.block(i).kind == Kind::Table) && !tail.is_empty() {
            i += 1;
            self.blocks.insert(i, Rc::new(Block::new(Kind::Text, here.indent, "")));
        }
        let c = self.len(i);
        append(self.edit(i), tail);
        self.done(pos(i, c));
    }

    // ------------------------------------------------------------ movement

    pub fn prev_visible(&self, i: usize) -> Option<usize> {
        visible(&self.blocks).into_iter().rev().find(|&v| v < i)
    }

    pub fn next_visible(&self, i: usize) -> Option<usize> {
        visible(&self.blocks).into_iter().find(|&v| v > i)
    }

    /// Steps over combining marks and joined emoji as one character.
    pub fn left(&self, p: Pos) -> Pos {
        let t = &self.block(p.b).text;
        if p.c == 0 {
            return self.prev_visible(p.b).map_or(p, |b| pos(b, self.len(b)));
        }
        let mut c = p.c - 1;
        while c > 0 && glued(t[c - 1].c, t[c].c) {
            c -= 1;
        }
        pos(p.b, c)
    }

    pub fn right(&self, p: Pos) -> Pos {
        let t = &self.block(p.b).text;
        if p.c == t.len() {
            return self.next_visible(p.b).map_or(p, |b| pos(b, 0));
        }
        let mut c = p.c + 1;
        while c < t.len() && glued(t[c - 1].c, t[c].c) {
            c += 1;
        }
        pos(p.b, c)
    }

    pub fn word_left(&self, p: Pos) -> Pos {
        if p.c == 0 {
            return self.left(p);
        }
        let t = &self.block(p.b).text;
        let mut c = p.c;
        while c > 0 && t[c - 1].c.is_whitespace() {
            c -= 1;
        }
        if c > 0 {
            let class = is_word(t[c - 1].c);
            while c > 0 && !t[c - 1].c.is_whitespace() && is_word(t[c - 1].c) == class {
                c -= 1;
            }
        }
        pos(p.b, c)
    }

    pub fn word_right(&self, p: Pos) -> Pos {
        let t = &self.block(p.b).text;
        if p.c == t.len() {
            return self.right(p);
        }
        let mut c = p.c;
        let class = is_word(t[c].c);
        while c < t.len() && !t[c].c.is_whitespace() && is_word(t[c].c) == class {
            c += 1;
        }
        while c < t.len() && t[c].c.is_whitespace() {
            c += 1;
        }
        pos(p.b, c)
    }

    pub fn move_right(&mut self, extend: bool) {
        let at = self.caret;
        // Right at the end of inline code steps out of it instead of moving.
        if !extend && at.c == self.len(at.b) && self.selection().is_none() && self.typing_style() & CODE != 0 {
            self.pending = Some(self.typing_style() & !CODE);
            return;
        }
        self.move_to(self.right(at), extend);
    }

    pub fn select_word(&mut self, p: Pos) {
        let bounds = self.cell(p).map_or((0, self.len(p.b)), |c| (c.start, c.end));
        let t = &self.block(p.b).text[..bounds.1];
        if bounds.0 == bounds.1 {
            return self.move_to(p, false);
        }
        let class = |i: usize| if t[i].c.is_whitespace() { 0 } else { 1 + is_word(t[i].c) as u8 };
        let hit = p.c.min(t.len() - 1);
        let (mut a, mut z) = (hit, hit);
        while a > bounds.0 && class(a - 1) == class(hit) {
            a -= 1;
        }
        while z < t.len() && class(z) == class(hit) {
            z += 1;
        }
        self.select(pos(p.b, a), pos(p.b, z));
    }

    /// First press selects the block's text or the table's cell, second press the whole page.
    pub fn select_all(&mut self) {
        let b = self.caret.b;
        let block = self.cell(self.caret).map_or((pos(b, 0), pos(b, self.len(b))), |c| (pos(b, c.start), pos(b, c.end)));
        if block.0 == block.1 || self.selection().is_some_and(|s| s == block || s.0.b != s.1.b) {
            let last = self.blocks.len() - 1;
            self.select(pos(0, 0), pos(last, self.len(last)));
        } else {
            self.select(block.0, block.1);
        }
    }
}

/// Adds text to a block, dropping styles the block cannot hold.
fn append(to: &mut Block, text: Vec<Ch>) {
    let styled = to.kind.is_styled();
    to.text.extend(text.into_iter().map(|c| table::out_of_cell(if styled { c } else { Ch { s: 0, l: 0, ..c } })));
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `b` is drawn as part of the character `a` before it.
fn glued(a: char, b: char) -> bool {
    !table::is_edge(a) && !table::is_edge(b) && (a == '\u{200d}'
        || matches!(b, '\u{200d}' | '\u{300}'..='\u{36f}' | '\u{fe00}'..='\u{fe0f}' | '\u{20d0}'..='\u{20ff}' | '\u{1f3fb}'..='\u{1f3ff}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        let mut e = Editor::new(Vec::new());
        e.move_to(pos(1, 0), false);
        e
    }

    fn typed(text: &str) -> Editor {
        let mut e = editor();
        feed(&mut e, text);
        e
    }

    fn feed(e: &mut Editor, text: &str) {
        for c in text.chars() {
            if c == '\n' {
                e.enter()
            } else {
                e.type_char(c)
            }
        }
    }

    fn show(e: &Editor) -> Vec<(Kind, u8, String)> {
        e.blocks[1..].iter().map(|b| (b.kind, b.indent, b.plain())).collect()
    }

    fn row(k: Kind, i: u8, t: &str) -> (Kind, u8, String) {
        (k, i, t.into())
    }

    #[test]
    fn markdown_prefixes_become_blocks() {
        for (src, kind) in [
            ("# a", Kind::H1),
            ("## a", Kind::H2),
            ("### a", Kind::H3),
            ("- a", Kind::Bullet),
            ("1. a", Kind::Number),
            ("[] a", Kind::Todo { done: false }),
            ("> a", Kind::Toggle { open: true }),
            ("\" a", Kind::Quote),
            ("```a", Kind::Code),
        ] {
            assert_eq!(show(&typed(src)), [row(kind, 0, "a")], "{src}");
        }
        assert_eq!(show(&typed("---x")), [row(Kind::Divider, 0, ""), row(Kind::Text, 0, "x")]);
    }

    #[test]
    fn undo_after_autoformat_gives_the_literal_text_back() {
        let mut e = typed("# ");
        e.undo();
        assert_eq!(show(&e), [row(Kind::Text, 0, "# ")]);
        e.redo();
        assert_eq!(show(&e), [row(Kind::H1, 0, "")]);
    }

    #[test]
    fn inline_markers_become_styles() {
        for (src, style) in
            [("a **bc** d", BOLD), ("a *bc* d", ITALIC), ("a _bc_ d", ITALIC), ("a `bc` d", CODE), ("a ~~bc~~ d", STRIKE)]
        {
            let e = typed(src);
            let b = e.block(1);
            assert_eq!(b.plain(), "a bc d", "{src}");
            assert_eq!(b.text.iter().map(|c| c.s).collect::<Vec<_>>(), [0, 0, style, style, 0, 0], "{src}");
        }
        for literal in ["snake_case_name", "2 * 3 * 4", "** a **", "****"] {
            assert_eq!(typed(literal).block(1).plain(), literal);
        }
    }

    #[test]
    fn enter_continues_and_leaves_lists() {
        let mut e = typed("- a\nb\n");
        e.indent(false);
        e.type_char('c');
        e.enter();
        let b = Kind::Bullet;
        assert_eq!(show(&e), [row(b, 0, "a"), row(b, 0, "b"), row(b, 1, "c"), row(b, 1, "")]);
        e.enter();
        assert_eq!(show(&e)[3], row(b, 0, ""));
        e.enter();
        assert_eq!(show(&e)[3], row(Kind::Text, 0, ""));
    }

    #[test]
    fn enter_in_toggle_adds_a_child_and_respects_closed_ones() {
        let mut e = typed("> t\nchild");
        assert_eq!(show(&e)[1], row(Kind::Text, 1, "child"));
        e.flip(1);
        assert_eq!(e.caret, pos(1, 1));
        e.enter();
        assert_eq!(show(&e)[2], row(Kind::Toggle { open: false }, 0, ""));
    }

    #[test]
    fn enter_at_start_pushes_the_block_down() {
        let mut e = typed("## head");
        e.move_to(pos(1, 0), false);
        e.enter();
        assert_eq!(show(&e), [row(Kind::Text, 0, ""), row(Kind::H2, 0, "head")]);
        assert_eq!(e.caret, pos(2, 0));
    }

    #[test]
    fn enter_after_the_title_uses_the_empty_first_line() {
        let mut e = Editor::new(Vec::new());
        feed(&mut e, "Title\nbody");
        assert_eq!(show(&e), [row(Kind::Text, 0, "body")]);
        e.move_to(pos(0, 5), false);
        e.enter();
        assert_eq!(show(&e), [row(Kind::Text, 0, ""), row(Kind::Text, 0, "body")]);
    }

    #[test]
    fn backspace_unwinds_type_then_indent_then_joins() {
        let mut e = typed("a\n- b");
        e.indent(false);
        e.move_to(pos(2, 0), false);
        e.backspace(false);
        assert_eq!(show(&e)[1], row(Kind::Text, 1, "b"));
        e.backspace(false);
        assert_eq!(show(&e)[1], row(Kind::Text, 0, "b"));
        e.backspace(false);
        assert_eq!((show(&e), e.caret), (vec![row(Kind::Text, 0, "ab")], pos(1, 1)));
    }

    #[test]
    fn selection_across_blocks_deletes_and_undoes() {
        let mut e = typed("abc\ndef\nghi");
        e.select(pos(1, 1), pos(3, 2));
        e.type_char('X');
        assert_eq!(show(&e), [row(Kind::Text, 0, "aXi")]);
        e.undo();
        assert_eq!(show(&e).len(), 3);
    }

    #[test]
    fn typing_undoes_word_by_word() {
        let mut e = typed("one two");
        e.undo();
        assert_eq!(show(&e), [row(Kind::Text, 0, "one ")]);
        e.undo();
        assert_eq!(show(&e), [row(Kind::Text, 0, "")]);
    }

    #[test]
    fn copied_blocks_paste_with_their_types() {
        let mut e = typed("- one\ntwo");
        e.select(pos(1, 0), pos(2, 3));
        let frag = e.copy();
        e.move_to(pos(2, 3), false);
        e.enter();
        e.enter();
        e.paste(frag);
        let b = Kind::Bullet;
        assert_eq!(show(&e), [row(b, 0, "one"), row(b, 0, "two"), row(b, 0, "one"), row(b, 0, "two")]);
    }

    #[test]
    fn paste_splits_the_line_around_the_caret() {
        let mut e = typed("ad");
        e.move_to(pos(1, 1), false);
        e.paste(markdown::from_clipboard("b\n- c"));
        assert_eq!(show(&e), [row(Kind::Text, 0, "ab"), row(Kind::Bullet, 0, "cd")]);
        assert_eq!(e.caret, pos(2, 1));
    }

    #[test]
    fn moving_blocks_keeps_children_attached() {
        let mut e = typed("a\n> b\nc");
        e.move_to(pos(2, 0), false);
        e.move_block_by(true);
        let t = Kind::Toggle { open: true };
        assert_eq!(show(&e), [row(t, 0, "b"), row(Kind::Text, 1, "c"), row(Kind::Text, 0, "a")]);
        e.move_block_by(false);
        assert_eq!(show(&e), [row(Kind::Text, 0, "a"), row(t, 0, "b"), row(Kind::Text, 1, "c")]);
        e.move_block_by(false);
        assert_eq!(e.caret, pos(2, 0));
    }

    #[test]
    fn style_toggles_on_and_off_over_blocks() {
        let mut e = typed("ab\ncd");
        e.select(pos(1, 1), pos(2, 1));
        e.toggle_style(BOLD);
        assert!(e.selection_has(BOLD));
        assert_eq!((e.block(1).text[0].s, e.block(1).text[1].s, e.block(2).text[0].s), (0, BOLD, BOLD));
        e.toggle_style(BOLD);
        assert!(!e.selection_has(BOLD));
    }

    #[test]
    fn code_block_keeps_indentation() {
        let mut e = typed("```");
        feed(&mut e, "if x:");
        e.enter();
        e.indent(false);
        feed(&mut e, "y\n**z**");
        assert_eq!(show(&e), [row(Kind::Code, 0, "if x:\n  y\n  **z**")]);
    }

    #[test]
    fn joined_emoji_delete_as_one() {
        let mut e = editor();
        e.insert_text("a👩‍💻");
        e.backspace(false);
        assert_eq!(show(&e), [row(Kind::Text, 0, "a")]);
    }

    fn table() -> Editor {
        let mut e = typed("x");
        e.backspace(false);
        e.turn_into(1..=1, Kind::Table);
        e
    }

    #[test]
    fn tables_are_filled_with_tab_and_enter() {
        let mut e = table();
        for (text, back) in [("a", false), ("b", false), ("**c**", true)] {
            feed(&mut e, text);
            e.indent(back);
        }
        assert_eq!(e.block(1).plain(), "a\tb\tc\n\t\t\n\t\t");
        assert_eq!((e.block(1).text[4].s, e.cell(e.caret).unwrap().col), (BOLD, 1));
        e.enter();
        e.type_char('d');
        e.soft_break();
        feed(&mut e, "# e");
        assert_eq!(e.block(1).plain(), "a\tb\tc\n\td\u{2028}# e\t\n\t\t");
        e.enter();
        e.enter();
        feed(&mut e, "after");
        assert_eq!((e.caret, e.block(2).plain().as_str()), (pos(2, 5), "after"));
        // Past the last cell a new row begins.
        e.move_to(pos(1, e.len(1)), false);
        e.indent(false);
        assert_eq!(e.cell(e.caret).map(|c| (c.row, c.col)), Some((3, 0)));
    }

    #[test]
    fn deleting_keeps_the_shape_of_a_table() {
        let mut e = table();
        e.insert_text("one two");
        e.indent(false);
        e.insert_text("b");
        e.indent(false);
        e.backspace(false);
        assert_eq!((e.block(1).plain().as_str(), e.caret), ("one two\tb\t\n\t\t\n\t\t", pos(1, 9)));
        e.select(pos(1, 4), pos(1, 9));
        e.type_char('x');
        assert_eq!(e.block(1).plain(), "one x\t\t\n\t\t\n\t\t");
        e.move_to(pos(1, 5), false);
        e.delete(false);
        assert_eq!(e.len(1), 13);
        // Text around it does not flow in, and a table selected as a whole goes.
        e.move_to(pos(2, 0), false);
        feed(&mut e, "end");
        e.move_to(pos(2, 0), false);
        e.backspace(false);
        assert_eq!((e.blocks.len(), e.block(2).plain().as_str()), (3, "end"));
        e.select(pos(1, 2), pos(2, 1));
        e.backspace(false);
        assert_eq!((e.block(1).plain().as_str(), e.block(2).plain().as_str()), ("on\t\t\n\t\t\n\t\t", "nd"));
        e.select(pos(0, 0), pos(2, 1));
        e.backspace(false);
        assert_eq!((e.blocks.len(), e.block(0).plain().as_str()), (2, "d"));
    }

    #[test]
    fn rows_and_columns_come_and_go() {
        let mut e = table();
        e.insert_text("a");
        e.table_op(1, TableOp::ColumnLeft);
        e.table_op(1, TableOp::Align('r'));
        e.table_op(1, TableOp::RowBelow);
        assert_eq!((e.block(1).plain().as_str(), e.block(1).lang.as_str()), ("\ta\t\t\n\t\t\t\n\t\t\t\n\t\t\t", "r---"));
        for _ in 0..3 {
            e.table_op(1, TableOp::DeleteRow);
            e.table_op(1, TableOp::DeleteColumn);
        }
        assert_eq!((e.block(1).kind, e.block(1).lang.len()), (Kind::Table, 1));
        e.table_op(1, TableOp::DeleteColumn);
        assert_eq!(e.block(1).kind, Kind::Text);
        e.undo();
        assert_eq!(e.block(1).kind, Kind::Table);
    }

    #[test]
    fn cells_are_copied_and_pasted_in_place() {
        let mut e = table();
        let sheet = table::from_tabs("1\t2\n3\t4\n").unwrap();
        e.indent(false);
        e.indent(false);
        e.paste(vec![sheet]);
        assert_eq!(e.block(1).plain(), "\t\t1\t2\n\t\t3\t4\n\t\t\t");
        e.select(pos(1, 4), pos(1, 10));
        let part = e.copy();
        assert_eq!((part[0].kind, part[0].plain().as_str()), (Kind::Table, "\t\t\t2\n\t\t3\t"));
        e.move_to(pos(1, 2), false);
        e.paste(vec![Block::new(Kind::Text, 0, "x\ny")]);
        assert!(e.block(1).plain().starts_with("\t\tx\u{2028}y1\t2\n"));
        // Copied from a cell and pasted in a line of text, it is ordinary text again.
        e.select(pos(1, 2), pos(1, 5));
        let part = e.copy();
        e.move_to(pos(2, 0), false);
        e.paste(part);
        assert_eq!((e.block(2).kind, e.block(2).plain().as_str()), (Kind::Text, "x\ny"));
    }

    /// Random operations must never panic, hide the caret or produce an unsavable page.
    #[test]
    fn random_editing_never_breaks_the_document() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as usize % n
        };
        for _ in 0..400 {
            let mut e = editor();
            for _ in 0..120 {
                let vis = visible(&e.blocks);
                let b = vis[rnd(vis.len())];
                match rnd(29) {
                    0..=7 => e.type_char(['a', ' ', '-', '`', '*', '#', '>', '['][rnd(8)]),
                    8 | 9 => e.enter(),
                    10 => e.backspace(rnd(2) == 0),
                    11 => e.delete(rnd(2) == 0),
                    12 => e.indent(rnd(3) == 0),
                    13 => {
                        let c = rnd(e.len(b) + 1);
                        e.move_to(pos(b, c), rnd(2) == 0)
                    }
                    14 => {
                        e.flip(b);
                    }
                    15 => e.move_block(b, vis[rnd(vis.len())], rnd(4) as u8),
                    16 => e.move_block_by(rnd(2) == 0),
                    17 => e.duplicate(b),
                    18 => e.delete_block(b),
                    19 => e.undo(),
                    20 => e.redo(),
                    21 => {
                        let to = [Kind::Code, Kind::Divider, Kind::Toggle { open: false }, Kind::H1, Kind::Table, Kind::Table][rnd(6)];
                        e.turn_into(e.selected_blocks(), to)
                    }
                    22 => {
                        let frag = e.copy();
                        e.paste(frag)
                    }
                    23 => e.insert_link("1.md", "Some [page]"),
                    24 => e.insert_picture("images/1.png"),
                    25 => e.soft_break(),
                    26 | 27 => {
                        use TableOp::*;
                        e.table_op(b, [RowAbove, RowBelow, ColumnLeft, ColumnRight, DeleteRow, DeleteColumn, Align('c')][rnd(7)])
                    }
                    _ => e.toggle_style([BOLD, CODE][rnd(2)]),
                }
                assert_eq!(e.blocks[0].kind, Kind::Title);
                assert!(e.blocks.len() >= 2);
                assert_eq!((e.caret, e.anchor), (e.clamp(e.caret), e.clamp(e.anchor)));
                assert!(e.blocks.windows(2).all(|w| w[1].indent <= w[0].indent + 1));
                assert!(visible(&e.blocks).contains(&e.caret.b));
                for b in e.blocks.iter().filter(|b| b.kind == Kind::Table) {
                    let mut fixed = (**b).clone();
                    table::repair(&mut fixed);
                    assert_eq!(fixed, **b, "tables keep their shape");
                }
                if e.blocks.len() > 200 {
                    break;
                }
            }
            assert_eq!(markdown::from_page(&markdown::to_page(&e.blocks)), e.blocks);
        }
    }
}
