//! Markdown reading and writing. `to_page` followed by `from_page` is lossless.

use crate::model::*;
use std::rc::Rc;

const CALLOUT: char = '💡';
const OPEN: char = '▾';
const CLOSED: char = '▸';

pub fn to_page(blocks: &[Rc<Block>]) -> String {
    let title = blocks.first().map(|b| b.plain().replace('\n', " ")).unwrap_or_default();
    format!("# {}\n\n{}", title, write(blocks.get(1..).unwrap_or_default(), true))
}

pub fn from_page(src: &str) -> Blocks {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src).replace("\r\n", "\n");
    let first = src.split('\n').next().unwrap_or_default();
    let (title, body) = match first.strip_prefix('#') {
        Some(t) if t.is_empty() || t.starts_with(' ') => {
            (t.strip_prefix(' ').unwrap_or(t), src.get(first.len() + 1..).unwrap_or_default())
        }
        _ => ("", src.as_str()),
    };
    let mut out = vec![Rc::new(Block::new(Kind::Title, 0, title))];
    out.extend(parse(body, false).into_iter().map(Rc::new));
    out
}

/// Readable text for other applications: Markdown markers but no escaping.
pub fn to_clipboard(blocks: &[Rc<Block>]) -> String {
    match blocks {
        [one] if one.kind != Kind::Page => one.plain(),
        _ => write(blocks, false).trim_end().to_string(),
    }
}

/// Text copied from elsewhere, where stray `*` and `_` are usually just text.
pub fn from_clipboard(src: &str) -> Vec<Block> {
    parse(&src.replace("\r\n", "\n"), true)
}

/// One line from elsewhere, taken as part of a sentence rather than as a block of its own.
pub fn from_line(src: &str) -> Block {
    Block { text: parse_inline(src, true), ..Block::new(Kind::Text, 0, "") }
}

// ---------------------------------------------------------------- writing

fn write(blocks: &[Rc<Block>], escape: bool) -> String {
    let numbers = numbering(blocks);
    let mut out = String::new();
    for (i, b) in blocks.iter().enumerate() {
        let pad = "    ".repeat(b.indent as usize);
        // Neighbouring list items stay tight; everything else gets a blank line.
        if i > 0 && !(b.kind.is_list() && blocks[i - 1].kind.is_list()) {
            out.push('\n');
        }
        let marker = match b.kind {
            Kind::Title | Kind::H1 => "# ".into(),
            Kind::H2 => "## ".into(),
            Kind::H3 => "### ".into(),
            Kind::Bullet => "- ".into(),
            Kind::Number => format!("{}. ", numbers[i]),
            Kind::Todo { done } => if done { "- [x] " } else { "- [ ] " }.into(),
            Kind::Toggle { open } => format!("- {} ", if open { OPEN } else { CLOSED }),
            Kind::Quote => "> ".into(),
            Kind::Callout => format!("> {CALLOUT} "),
            Kind::Text => String::new(),
            Kind::Divider => {
                out += &format!("{pad}---\n");
                continue;
            }
            Kind::Page => {
                let (file, title) = b.link().unwrap_or_default();
                let mut name = String::new();
                for c in title.chars() {
                    if matches!(c, '\\' | '[' | ']') {
                        name.push('\\');
                    }
                    name.push(c);
                }
                let plain = !file.contains([' ', '(', ')']);
                out += &if plain { format!("{pad}[{name}]({file})\n") } else { format!("{pad}[{name}](<{file}>)\n") };
                continue;
            }
            Kind::Code => {
                let text = b.plain();
                let fence = "`".repeat(longest_run(&text, '`').max(2) + 1);
                out += &format!("{pad}{fence}{}\n", b.lang);
                for line in text.split('\n') {
                    out += &format!("{pad}{line}\n");
                }
                out += &format!("{pad}{fence}\n");
                continue;
            }
        };
        let body = if b.kind == Kind::Text && b.text.is_empty() && escape {
            "<br>".into()
        } else {
            inline(&b.text, escape, blocks.len() > 1)
        };
        let newline = if escape { format!("\\\n{pad}") } else { format!("\n{pad}") };
        out += &format!("{pad}{marker}{}\n", body.replace('\n', &newline));
    }
    out
}

fn longest_run(text: &str, c: char) -> usize {
    text.split(|x| x != c).map(|run| run.chars().count()).max().unwrap_or(0)
}

/// `links` says whether to write out where links lead when not escaping.
fn inline(text: &[Ch], escape: bool, links: bool) -> String {
    const MARKS: [(u8, &str, &str); 4] =
        [(BOLD, "**", "**"), (ITALIC, "*", "*"), (STRIKE, "~~", "~~"), (UNDERLINE, "<u>", "</u>")];
    if !escape {
        let mut out = String::new();
        for run in text.chunk_by(|a, b| a.l == b.l) {
            let label: String = run.iter().map(|c| c.c).collect();
            out += &if links && run[0].l != 0 { format!("[{label}]{}", target(run[0].l)) } else { label };
        }
        return out;
    }
    let digits = text.iter().take_while(|c| c.c.is_ascii_digit()).count();
    let mut out = String::new();
    let mut style = 0;
    let mut switch = |out: &mut String, to: u8| {
        for (bit, on, off) in MARKS {
            if (style ^ to) & bit != 0 {
                *out += if to & bit != 0 { on } else { off };
            }
        }
        style = to;
    };
    let mut link = 0;
    // Styles that began before the link and go on right through it, so markers nest properly.
    let mut around = 0;
    let mut i = 0;
    while i < text.len() {
        let Ch { c, s, l } = text[i];
        if l != link {
            if link != 0 {
                switch(&mut out, around);
                out += &target(link);
            }
            if l != 0 {
                let all = text[i..].iter().take_while(|c| c.l == l).fold(!CODE, |all, c| all & c.s);
                let before = if i > 0 { text[i - 1].s } else { 0 };
                around = all & before;
                switch(&mut out, around);
                out.push('[');
            }
            link = l;
        }
        switch(&mut out, s & !CODE);
        if s & CODE != 0 && c != '\n' {
            let mut end = i;
            while end < text.len() && text[end].s == s && text[end].l == l && text[end].c != '\n' {
                end += 1;
            }
            let run: String = text[i..end].iter().map(|c| c.c).collect();
            let fence = "`".repeat(longest_run(&run, '`') + 1);
            let edge = |c: Option<char>| matches!(c, Some('`' | ' '));
            let pad = if edge(run.chars().next()) || edge(run.chars().last()) { " " } else { "" };
            out += &format!("{fence}{pad}{run}{pad}{fence}");
            i = end;
            continue;
        }
        let at_start = i == 0 && matches!(c, '#' | '-' | '>' | '+' | '[' | ' ' | '\t' | CALLOUT | OPEN | CLOSED);
        let is_number_dot = c == '.' && digits > 0 && i == digits;
        let bracket = match c {
            '[' | ']' if l != 0 => true,
            ']' => looks_linked(text, i),
            // Together with the link's own bracket this would read as a picture.
            '!' => text.get(i + 1).is_some_and(|n| n.l != l && n.l != 0),
            _ => false,
        };
        if at_start || is_number_dot || bracket || matches!(c, '\\' | '*' | '~' | '`' | '<') {
            out.push('\\');
        }
        out.push(c);
        i += 1;
    }
    if link != 0 {
        switch(&mut out, around);
        out += &target(link);
    }
    switch(&mut out, 0);
    out
}

/// The part of a link after its text.
fn target(link: u32) -> String {
    let url = address(link);
    if url.contains(['(', ')']) { format!("](<{url}>)") } else { format!("]({url})") }
}

/// Whether the plain `]` at `i` would end a link if it were written as it is.
/// Pictures are left alone: they stay text here, and other programs can show them.
fn looks_linked(text: &[Ch], i: usize) -> bool {
    if text.get(i + 1).is_none_or(|n| n.c != '(') {
        return false;
    }
    let plain = |c: &Ch| c.l == 0 && c.s & CODE == 0;
    let Some(open) = text[..i].iter().rposition(|c| c.c == '[' && plain(c)) else { return false };
    let picture = open > 0 && text[open - 1].c == '!' && plain(&text[open - 1]) && text[open - 1].s == text[open].s;
    let rest: String = text[i + 2..].iter().map(|c| c.c).collect();
    // Style markers can end up between the brackets, so an address cut short counts too.
    !picture && (link_target(&rest).is_some() || rest.to_lowercase().starts_with("mailto:)") || rest.contains("://)"))
}

// ---------------------------------------------------------------- reading

fn parse(src: &str, loose: bool) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut lines = src.split('\n').peekable();
    while let Some(raw) = lines.next() {
        if raw.trim_matches([' ', '\t']).is_empty() {
            continue;
        }
        let (cols, line) = split_indent(raw);
        let max = out.last().map_or(0, |b| b.indent + 1).min(MAX_INDENT);
        let indent = (cols.div_ceil(4) as u8).min(max);

        let ticks = line.chars().take_while(|&c| c == '`').count();
        if ticks >= 3 && !line[ticks..].contains('`') {
            let mut text = Vec::new();
            for l in lines.by_ref() {
                let closing = l.trim();
                if closing.len() >= ticks && closing.chars().all(|c| c == '`') {
                    break;
                }
                text.push(strip_cols(l, cols));
            }
            let mut b = Block::new(Kind::Code, indent, &text.join("\n"));
            b.lang = line[ticks..].trim().to_string();
            out.push(b);
            continue;
        }

        let bare = line.trim_end();
        if bare.len() >= 3 && (bare.chars().all(|c| c == '-') || loose && bare.chars().all(|c| c == '*')) {
            out.push(Block::new(Kind::Divider, indent, ""));
            continue;
        }

        if let Some((file, title)) = page_link(bare) {
            out.push(Block::page_link(indent, file, &title));
            continue;
        }

        let mut text = line.to_string();
        while text.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1 {
            let Some(next) = lines.next() else { break };
            text.pop();
            text.push('\n');
            text += strip_cols(next, cols);
        }
        let (kind, rest) = marker(&text, loose);
        let text = if kind == Kind::Text && rest == "<br>" { Vec::new() } else { parse_inline(rest, loose) };
        out.push(Block { kind, indent, text, lang: String::new() });
    }
    out
}

/// Reads a line that is nothing but a link to a page next to this one: `[Title](file.md)`.
fn page_link(line: &str) -> Option<(&str, String)> {
    let rest = line.strip_prefix('[')?;
    let (mut title, mut chars) = (String::new(), rest.char_indices());
    let end = loop {
        match chars.next()? {
            (_, '\\') => title.push(chars.next()?.1),
            (i, ']') => break i,
            (_, c) => title.push(c),
        }
    };
    let to = rest[end + 1..].strip_prefix('(')?.strip_suffix(')')?;
    let bracketed = to.strip_prefix('<').and_then(|t| t.strip_suffix('>'));
    let file = bracketed.unwrap_or(to);
    let local = file.ends_with(".md") && !file.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '#']);
    (local && (bracketed.is_some() || !file.contains([' ', '(', ')']))).then_some((file, title))
}

fn split_indent(line: &str) -> (usize, &str) {
    let mut cols = 0;
    for (i, c) in line.char_indices() {
        match c {
            ' ' => cols += 1,
            '\t' => cols += 4,
            _ => return (cols, &line[i..]),
        }
    }
    (cols, "")
}

/// Removes up to `cols` columns of leading whitespace.
fn strip_cols(line: &str, cols: usize) -> &str {
    let mut used = 0;
    for (i, c) in line.char_indices() {
        if used >= cols || !matches!(c, ' ' | '\t') {
            return &line[i..];
        }
        used += if c == '\t' { 4 } else { 1 };
    }
    ""
}

fn marker(line: &str, loose: bool) -> (Kind, &str) {
    let fixed = [
        ("### ", Kind::H3),
        ("## ", Kind::H2),
        ("# ", Kind::H1),
        ("- [ ] ", Kind::Todo { done: false }),
        ("- [x] ", Kind::Todo { done: true }),
        ("- [X] ", Kind::Todo { done: true }),
        ("- ▾ ", Kind::Toggle { open: true }),
        ("- ▸ ", Kind::Toggle { open: false }),
        ("- ", Kind::Bullet),
        ("+ ", Kind::Bullet),
        ("> 💡 ", Kind::Callout),
        ("> ", Kind::Quote),
    ];
    for (m, kind) in fixed {
        if let Some(rest) = line.strip_prefix(m) {
            return (kind, rest);
        }
    }
    if loose {
        if let Some(rest) = line.strip_prefix("* ").or_else(|| line.strip_prefix("• ")) {
            return (Kind::Bullet, rest);
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        if let Some(rest) = line[digits..].strip_prefix(". ") {
            return (Kind::Number, rest);
        }
    }
    (Kind::Text, line)
}

/// Reads the address after `](`: returns it and how many bytes it takes, closing bracket included.
fn link_target(rest: &str) -> Option<(&str, usize)> {
    let (url, used) = if let Some(inner) = rest.strip_prefix('<') {
        let end = inner.find('>')?;
        inner[end + 1..].starts_with(')').then_some((&inner[..end], end + 3))?
    } else {
        let mut depth = 0;
        let end = rest.find(|c: char| {
            depth += (c == '(') as i32 - (c == ')') as i32;
            depth < 0 || c.is_whitespace()
        })?;
        rest[end..].starts_with(')').then_some((&rest[..end], end + 1))?
    };
    is_url(url).then_some((url, used))
}

/// Finds the end of a link whose text starts here: length of the text, address, and bytes after the text.
fn link_end(src: &str) -> Option<(usize, &str, usize)> {
    let mut i = 0;
    loop {
        let rest = &src[i..];
        i += match rest.chars().next()? {
            '\\' => 1 + rest[1..].chars().next()?.len_utf8(),
            '`' => {
                let ticks = rest.bytes().take_while(|&b| b == b'`').count();
                ticks + closing_ticks(&rest[ticks..], ticks).map_or(0, |len| len + ticks)
            }
            ']' if i > 0 => {
                let (url, used) = link_target(rest.strip_prefix("](")?)?;
                return Some((i, url, used + 2));
            }
            '[' | ']' => return None,
            c => c.len_utf8(),
        };
    }
}

fn parse_inline(src: &str, loose: bool) -> Vec<Ch> {
    enum Tok {
        Char(char),
        Code(String),
        Flip(u8, &'static str),
        Set(bool),
        Link(u32),
    }
    let mut toks = Vec::new();
    let mut rest = src;
    // While inside a link: how much is left where its text ends, and how much to skip there.
    let mut closing = None;
    while let Some(c) = rest.chars().next() {
        if let Some((_, skip)) = closing.filter(|&(left, _)| left == rest.len()) {
            toks.push(Tok::Link(0));
            rest = &rest[skip..];
            closing = None;
            continue;
        }
        let mut used = c.len_utf8();
        let after = rest[used..].chars().next();
        if c == '\\' && after.is_some_and(|n| n.is_ascii_punctuation() || matches!(n, ' ' | '\t' | CALLOUT | OPEN | CLOSED)) {
            let n = after.unwrap();
            toks.push(Tok::Char(n));
            used += n.len_utf8();
        } else if rest.starts_with("![") {
            toks.extend([Tok::Char('!'), Tok::Char('[')]);
            used = 2;
        } else if let Some((len, url, skip)) = (c == '[').then(|| link_end(&rest[1..])).flatten() {
            toks.push(Tok::Link(link_to(url)));
            closing = Some((rest.len() - 1 - len, skip));
        } else if c == '`' {
            let ticks = rest.bytes().take_while(|&b| b == b'`').count();
            match closing_ticks(&rest[ticks..], ticks) {
                Some(len) => {
                    let mut code = &rest[ticks..ticks + len];
                    if code.len() > 2 && code.starts_with(' ') && code.ends_with(' ') {
                        code = &code[1..code.len() - 1];
                    }
                    toks.push(Tok::Code(code.to_string()));
                    used = ticks * 2 + len;
                }
                None => {
                    toks.extend((0..ticks).map(|_| Tok::Char('`')));
                    used = ticks;
                }
            }
        } else if rest.starts_with("**") {
            toks.push(Tok::Flip(BOLD, "**"));
            used = 2;
        } else if rest.starts_with("~~") {
            toks.push(Tok::Flip(STRIKE, "~~"));
            used = 2;
        } else if c == '*' && !(loose && after.is_none_or(char::is_whitespace) && src[..src.len() - rest.len()].ends_with(' ')) {
            toks.push(Tok::Flip(ITALIC, "*"));
        } else if rest.starts_with("<u>") {
            toks.push(Tok::Set(true));
            used = 3;
        } else if rest.starts_with("</u>") {
            toks.push(Tok::Set(false));
            used = 4;
        } else {
            toks.push(Tok::Char(c));
        }
        rest = &rest[used..];
    }

    // An unpaired marker in a hand-written file is text, not formatting.
    for bit in [BOLD, ITALIC, STRIKE] {
        let mut hits = toks.iter_mut().filter(|t| matches!(t, Tok::Flip(b, _) if *b == bit)).collect::<Vec<_>>();
        if hits.len() % 2 == 1 {
            let last = hits.pop().unwrap();
            if let Tok::Flip(_, lit) = *last {
                *last = Tok::Flip(0, lit);
            }
        }
    }

    let mut out = Vec::new();
    let (mut style, mut link) = (0, 0);
    for t in toks {
        let from = out.len();
        match t {
            Tok::Char(c) => out.push(Ch { c, s: style, l: 0 }),
            Tok::Code(code) => out.extend(chars(&code, style | CODE)),
            Tok::Flip(0, lit) => out.extend(chars(lit, style)),
            Tok::Flip(bit, _) => style ^= bit,
            Tok::Set(true) => style |= UNDERLINE,
            Tok::Set(false) => style &= !UNDERLINE,
            Tok::Link(l) => link = l,
        }
        out[from..].iter_mut().for_each(|c| c.l = link);
    }
    out
}

/// Byte length of the text before the next run of exactly `ticks` backticks.
fn closing_ticks(text: &str, ticks: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
        if run == ticks {
            return Some(i);
        }
        i += run;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(blocks: Blocks) {
        let md = to_page(&blocks);
        assert_eq!(from_page(&md), blocks, "markdown was:\n{md}");
    }

    #[test]
    fn reads_ordinary_markdown() {
        let d = from_page("# Trip\n\nHello **big** *world*\n\n- a\n    - [x] b\n1. c\n> q\n---\n```rust\nfn x() {}\n```\n");
        let kinds: Vec<_> = d.iter().map(|b| (b.kind, b.indent)).collect();
        assert_eq!(
            kinds,
            [
                (Kind::Title, 0),
                (Kind::Text, 0),
                (Kind::Bullet, 0),
                (Kind::Todo { done: true }, 1),
                (Kind::Number, 0),
                (Kind::Quote, 0),
                (Kind::Divider, 0),
                (Kind::Code, 0)
            ]
        );
        assert_eq!(d[1].plain(), "Hello big world");
        assert_eq!(d[1].text[6].s, BOLD);
        assert_eq!(d[7].lang, "rust");
    }

    #[test]
    fn unpaired_markers_stay_as_text() {
        assert_eq!(from_page("# t\n\n5 * 3 and `x")[1].plain(), "5 * 3 and `x");
        assert_eq!(from_clipboard("2 * 3 * 4")[0].plain(), "2 * 3 * 4");
        assert_eq!(from_clipboard("snake_case C:\\Users")[0].plain(), "snake_case C:\\Users");
    }

    #[test]
    fn links_to_pages_are_blocks_and_other_links_stay_text() {
        let d = from_page("# t\n\n[A \\[b\\]](12.md)\n\n[x](<my notes (1).md>)\n");
        assert_eq!((d[1].link(), d[2].link()), (Some(("12.md", "A [b]")), Some(("my notes (1).md", "x"))));
        for text in ["[a](../b.md)", "[a](b.md) and more", "[a](b.txt)", "[a]"] {
            let d = from_page(&format!("# t\n\n{text}\n"));
            assert_eq!((d[1].kind, d[1].plain().as_str()), (Kind::Text, text));
        }
        round_trip(vec![d[0].clone(), Rc::new(Block::new(Kind::Text, 0, "[a](12.md)"))]);
    }

    #[test]
    fn links_read_like_ordinary_markdown() {
        let d = from_page("# t\n\nSee **[the \\[big\\] `x]` one](https://a.b/c_(d))** or [mail](mailto:a@b.c).\n\n[x](https://a.b/c.md)\n");
        assert_eq!(d[1].plain(), "See the [big] x] one or mail.");
        let found = links(&d[1].text);
        assert_eq!(found, [(4, 20, "https://a.b/c_(d)".into()), (24, 28, "mailto:a@b.c".into())]);
        assert!(d[1].text[4..20].iter().all(|c| c.s & BOLD != 0));
        assert_eq!((d[2].kind, d[2].plain().as_str()), (Kind::Text, "x"));
        assert!(to_page(&d).contains("[**the \\[big\\] `x]` one**](<https://a.b/c_(d)>) or [mail](mailto:a@b.c)."));
        round_trip(d);
        // Not ours to interpret, and left exactly as they were written.
        for text in [
            "![cat](https://a.b/c.png) x",
            "[![cat](https://a.b/c.png)](https://a.b)",
            "[a](javascript:alert)",
            "[a](https://a.b \"title\")",
            "a [b] c](d)",
        ] {
            let page = format!("# t\n\nx {text}\n");
            let d = from_page(&page);
            assert_eq!((d[1].plain(), to_page(&d)), (format!("x {text}"), page));
        }
    }

    #[test]
    fn file_without_title_keeps_its_body() {
        let d = from_page("just text");
        assert_eq!((d.len(), d[1].plain()), (2, "just text".to_string()));
    }

    /// Random documents made of the nastiest characters must survive a save and reload.
    #[test]
    fn random_documents_round_trip() {
        const ALPHABET: &[char] = &[
            'a', 'b', ' ', ' ', '\\', '*', '_', '~', '`', '`', '<', '>', '#', '-', '+', '.', '1', '[', ']', 'x', '\t',
            '\n', '/', 'u', 'r', '💡', '▸', '▾', 'é', '=', '|', '[', ']', '(', ')', '!',
        ];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut rnd = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as usize % n
        };
        for _ in 0..20_000 {
            let mut blocks: Blocks = vec![Rc::new(Block::new(Kind::Title, 0, "T *x* #"))];
            for i in 0..1 + rnd(5) {
                let kind = [
                    Kind::Text,
                    Kind::Text,
                    Kind::H1,
                    Kind::H2,
                    Kind::H3,
                    Kind::Bullet,
                    Kind::Number,
                    Kind::Todo { done: true },
                    Kind::Todo { done: false },
                    Kind::Toggle { open: true },
                    Kind::Toggle { open: false },
                    Kind::Quote,
                    Kind::Callout,
                    Kind::Code,
                    Kind::Divider,
                    Kind::Page,
                ][rnd(16)];
                let max = if i == 0 { 0 } else { blocks[i].indent as usize + 1 };
                let mut b = Block::new(kind, rnd(max.min(8) + 1) as u8, "");
                if kind == Kind::Page {
                    let title: String = (0..rnd(6)).map(|_| ALPHABET[rnd(ALPHABET.len())]).filter(|&c| c != '\n').collect();
                    b = Block::page_link(b.indent, ["1.md", "a b.md", "(x.md", "é)=.md"][rnd(4)], &title);
                }
                if !kind.is_solid() {
                    let (mut style, mut l) = (0, 0);
                    for _ in 0..rnd(12) {
                        if kind.is_styled() && rnd(4) == 0 {
                            l = [0, 0, link_to("https://a.b"), link_to("mailto:x"), link_to("https://a.b/(c)")][rnd(5)];
                        }
                        // Addresses that are text, right where they could be taken for a link.
                        if rnd(8) == 0 {
                            let bait = ["](https://a)", "](mailto:", "](<https://a>)", "[a](https://a(", "![a](https://a)"][rnd(5)];
                            b.text.extend(chars(bait, if kind.is_styled() { style } else { 0 }));
                        }
                        if kind.is_styled() && rnd(3) == 0 {
                            style = rnd(32) as u8;
                        }
                        let c = ALPHABET[rnd(ALPHABET.len())];
                        // A line break cannot itself be code.
                        b.text.push(Ch { c, s: if c == '\n' { style & !CODE } else { style }, l });
                    }
                }
                blocks.push(Rc::new(b));
            }
            round_trip(blocks);
        }
    }
}
