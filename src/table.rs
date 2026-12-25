//! Tables. A table is one block: its text holds the cells, `\t` between columns and `\n` between
//! rows, and its `lang` holds one alignment letter per column. The first row is the header.

use crate::model::*;

/// A line break inside a cell, where `\n` already means a new row.
pub const BREAK: char = '\u{2028}';

pub type Cells = Vec<Vec<Vec<Ch>>>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TableOp {
    RowAbove,
    RowBelow,
    ColumnLeft,
    ColumnRight,
    DeleteRow,
    DeleteColumn,
    /// `l`, `c` or `r`.
    Align(char),
}

/// Where a cell is, and which characters of the block belong to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub row: usize,
    pub col: usize,
    pub start: usize,
    pub end: usize,
}

pub fn is_edge(c: char) -> bool {
    matches!(c, '\t' | '\n')
}

pub fn read(text: &[Ch]) -> Cells {
    text.split(|c| c.c == '\n').map(|row| row.split(|c| c.c == '\t').map(<[Ch]>::to_vec).collect()).collect()
}

pub fn write(cells: &Cells) -> Vec<Ch> {
    let mut out = Vec::new();
    for (r, row) in cells.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            if r + c > 0 {
                out.extend(chars(if c == 0 { "\n" } else { "\t" }, 0));
            }
            out.extend(cell);
        }
    }
    out
}

/// Every cell in reading order.
pub fn cells(text: &[Ch]) -> Vec<Cell> {
    let mut out = Vec::new();
    let (mut row, mut col, mut start) = (0, 0, 0);
    for i in 0..=text.len() {
        let edge = text.get(i).map(|c| c.c);
        if edge.is_none_or(is_edge) {
            out.push(Cell { row, col, start, end: i });
            start = i + 1;
            (row, col) = if edge == Some('\n') { (row + 1, 0) } else { (row, col + 1) };
        }
    }
    out
}

/// The cell that holds the caret position `c`.
pub fn cell_at(text: &[Ch], c: usize) -> Cell {
    cells(text).into_iter().find(|cell| c <= cell.end).unwrap_or(Cell { row: 0, col: 0, start: 0, end: 0 })
}

/// Makes the rows equally long and the column letters match, whatever happened to the text.
pub fn repair(b: &mut Block) {
    let mut all = read(&b.text);
    let cols = all.iter().map(Vec::len).max().unwrap_or(1);
    all.iter_mut().for_each(|row| row.resize(cols, Vec::new()));
    for c in all.iter_mut().flatten().flatten().filter(|c| c.c == BREAK) {
        c.s &= !CODE;
    }
    b.text = write(&all);
    let letters = b.lang.chars().map(|c| if matches!(c, 'l' | 'c' | 'r') { c } else { '-' });
    b.lang = letters.chain(std::iter::repeat('-')).take(cols).collect();
}

/// Turns text from another kind of block into text that fits in one cell.
pub fn into_cell(c: Ch) -> Ch {
    match c.c {
        '\t' => Ch { c: ' ', ..c },
        '\n' => Ch { c: BREAK, s: c.s & !CODE, ..c },
        _ => c,
    }
}

/// The opposite of `into_cell`.
pub fn out_of_cell(c: Ch) -> Ch {
    if c.c == BREAK { Ch { c: '\n', ..c } } else { c }
}

/// Reads what spreadsheets put on the clipboard: rows of equally many cells with tabs between them.
pub fn from_tabs(text: &str) -> Option<Block> {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let mut tabs = text.split('\n').map(|l| l.matches('\t').count());
    let first = tabs.next().filter(|&n| n > 0)?;
    if !tabs.all(|n| n == first) {
        return None;
    }
    let mut b = Block::new(Kind::Table, 0, text);
    repair(&mut b);
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_found_and_ragged_rows_filled_up() {
        let mut b = Block { lang: "cx".into(), ..Block::new(Kind::Table, 0, "a\tb\nc\n\td\te") };
        repair(&mut b);
        assert_eq!((b.plain().as_str(), b.lang.as_str()), ("a\tb\t\nc\t\t\n\td\te", "c--"));
        assert_eq!(cell_at(&b.text, 3), Cell { row: 0, col: 1, start: 2, end: 3 });
        assert_eq!(cell_at(&b.text, 5), Cell { row: 1, col: 0, start: 5, end: 6 });
        assert_eq!(cells(&b.text).len(), 9);
        assert_eq!(write(&read(&b.text)), b.text);
    }

    #[test]
    fn only_even_rows_with_tabs_come_from_a_spreadsheet() {
        assert_eq!(from_tabs("a\tb\nc\td\n").unwrap().plain(), "a\tb\nc\td");
        assert!(from_tabs("a\nb").is_none() && from_tabs("if x:\n\ty").is_none());
    }
}
