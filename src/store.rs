//! Pages on disk: one Markdown file each, plus a small settings file.

use crate::markdown;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const WELCOME: &str = include_str!("welcome.md");

pub struct Page {
    pub file: String,
    pub title: String,
}

/// One line of the page tree in the side bar.
pub struct Branch {
    pub page: usize,
    pub depth: usize,
    pub has_children: bool,
    pub open: bool,
}

pub struct Store {
    pub dir: PathBuf,
    /// In side bar order: newest first, until someone moves them.
    pub pages: Vec<Page>,
    settings: BTreeMap<String, String>,
    /// Page file to the file of the page it lives in. Kept for pages in the trash as well,
    /// so moving a file back by hand puts it where it was.
    parents: BTreeMap<String, String>,
    /// Pages whose subpages are shown in the side bar.
    open: BTreeSet<String>,
}

impl Store {
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let settings = read_settings(&dir.join("settings.txt"));
        // `|` and `>` cannot occur in Windows file names, which makes them safe separators.
        let list = |key: &str| settings.get(key).map(String::as_str).unwrap_or_default().split('|');
        let parents = list("tree").filter_map(|l| l.split_once('>')).map(|(c, p)| (c.into(), p.into())).collect();
        let open = list("open").filter(|f| !f.is_empty()).map(String::from).collect();
        let mut s = Self { pages: Vec::new(), dir, parents, open, settings };
        s.cut_loops();
        for entry in fs::read_dir(&s.dir)?.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if file.ends_with(".md") {
                let title = fs::read_to_string(entry.path()).map(|t| title_of(&t)).unwrap_or_default();
                s.pages.push(Page { file, title });
            }
        }
        s.pages.sort_by(|a, b| b.file.cmp(&a.file));
        // Pages someone moved keep their place; ones added since come first, newest on top.
        let order = s.settings.get("order").cloned().unwrap_or_default();
        let rank: HashMap<&str, usize> = order.split('|').enumerate().map(|(n, f)| (f, n + 1)).collect();
        s.pages.sort_by_key(|p| rank.get(p.file.as_str()).copied().unwrap_or(0));
        if s.pages.is_empty() {
            s.create(WELCOME)?;
        }
        Ok(s)
    }

    /// Adds a page to the top of the list, at index 0.
    pub fn create(&mut self, text: &str) -> io::Result<()> {
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut n = 0;
        let file = loop {
            let name = if n == 0 { format!("{secs}.md") } else { format!("{secs}-{n}.md") };
            if !self.dir.join(&name).exists() {
                break name;
            }
            n += 1;
        };
        write_atomic(&self.dir.join(&file), text)?;
        // The name may have belonged to a page that is in the trash now.
        self.parents.remove(&file);
        self.pages.insert(0, Page { file, title: title_of(text) });
        Ok(())
    }

    pub fn index(&self, file: &str) -> Option<usize> {
        self.pages.iter().position(|p| p.file == file)
    }

    // ------------------------------------------------------------ page tree

    /// A settings file edited by hand could put a page inside itself.
    fn cut_loops(&mut self) {
        for file in self.parents.keys().cloned().collect::<Vec<_>>() {
            let (mut at, mut steps) = (file.clone(), 0);
            while let Some(up) = self.parents.get(&at) {
                at = up.clone();
                steps += 1;
                if at == file || steps > self.parents.len() {
                    self.parents.remove(&file);
                    break;
                }
            }
        }
    }

    pub fn parent(&self, i: usize) -> Option<usize> {
        self.index(self.parents.get(&self.pages[i].file)?)
    }

    /// The pages this one lives in, outermost first, ending with the page itself.
    pub fn path(&self, i: usize) -> Vec<usize> {
        let mut path = vec![i];
        while let Some(up) = self.parent(path[0]) {
            path.insert(0, up);
        }
        path
    }

    fn children(&self) -> (Vec<usize>, Vec<Vec<usize>>) {
        let at: HashMap<&str, usize> = self.pages.iter().enumerate().map(|(i, p)| (p.file.as_str(), i)).collect();
        let (mut roots, mut children) = (Vec::new(), vec![Vec::new(); self.pages.len()]);
        for (i, p) in self.pages.iter().enumerate() {
            match self.parents.get(&p.file).and_then(|up| at.get(up.as_str())) {
                Some(&up) => children[up].push(i),
                None => roots.push(i),
            }
        }
        (roots, children)
    }

    pub fn children_of(&self, i: usize) -> Vec<usize> {
        self.children().1.swap_remove(i)
    }

    /// The page and everything inside it, each page before its own subpages.
    pub fn subtree(&self, i: usize) -> Vec<usize> {
        let (_, children) = self.children();
        let mut all = vec![i];
        let mut n = 0;
        while n < all.len() {
            all.extend(&children[all[n]]);
            n += 1;
        }
        all
    }

    /// Pages in side bar order, without those inside a closed page.
    pub fn tree(&self) -> Vec<Branch> {
        let (roots, children) = self.children();
        let mut todo: Vec<(usize, usize)> = roots.into_iter().rev().map(|i| (i, 0)).collect();
        let mut out = Vec::new();
        while let Some((page, depth)) = todo.pop() {
            let has_children = !children[page].is_empty();
            let open = has_children && self.open.contains(&self.pages[page].file);
            if open {
                todo.extend(children[page].iter().rev().map(|&i| (i, depth + 1)));
            }
            out.push(Branch { page, depth, has_children, open });
        }
        out
    }

    /// Moves a page into another one, or to the top level.
    pub fn set_parent(&mut self, i: usize, parent: Option<usize>) {
        let file = self.pages[i].file.clone();
        match parent {
            Some(p) if self.subtree(i).contains(&p) => return,
            Some(p) => drop(self.parents.insert(file, self.pages[p].file.clone())),
            None => drop(self.parents.remove(&file)),
        }
        let tree: Vec<String> = self.parents.iter().map(|(c, p)| format!("{c}>{p}")).collect();
        self.set("tree", tree.join("|"));
    }

    /// Moves a page into `parent`, right above `before` or else below everything there.
    /// This changes the positions of other pages.
    pub fn place(&mut self, i: usize, parent: Option<usize>, before: Option<usize>) {
        if before == Some(i) || parent.is_some_and(|p| self.subtree(i).contains(&p)) {
            return;
        }
        self.set_parent(i, parent);
        let before = before.map(|b| self.pages[b].file.clone());
        let page = self.pages.remove(i);
        let at = before.and_then(|b| self.index(&b)).unwrap_or(self.pages.len());
        self.pages.insert(at, page);
        let files: Vec<&str> = self.pages.iter().map(|p| p.file.as_str()).collect();
        self.set("order", files.join("|"));
    }

    pub fn set_open(&mut self, i: usize, open: bool) {
        let file = self.pages[i].file.clone();
        let changed = if open { self.open.insert(file) } else { self.open.remove(&file) };
        if changed {
            let files: Vec<&str> = self.open.iter().map(String::as_str).collect();
            self.set("open", files.join("|"));
        }
    }

    pub fn is_open(&self, i: usize) -> bool {
        self.open.contains(&self.pages[i].file)
    }

    /// Opens every page around this one, so it shows in the side bar.
    pub fn reveal(&mut self, i: usize) {
        let path = self.path(i);
        for &up in &path[..path.len() - 1] {
            self.set_open(up, true);
        }
    }

    pub fn read(&self, i: usize) -> io::Result<String> {
        fs::read_to_string(self.dir.join(&self.pages[i].file))
    }

    pub fn write(&self, i: usize, text: &str) -> io::Result<()> {
        write_atomic(&self.dir.join(&self.pages[i].file), text)
    }

    /// Moves the page into the `trash` folder, where it can be recovered by hand.
    pub fn trash(&mut self, i: usize) -> io::Result<()> {
        let trash = self.dir.join("trash");
        fs::create_dir_all(&trash)?;
        let file = &self.pages[i].file;
        let mut to = trash.join(file);
        let mut n = 1;
        while to.exists() {
            to = trash.join(format!("{n}-{file}"));
            n += 1;
        }
        fs::rename(self.dir.join(file), to)?;
        self.pages.remove(i);
        Ok(())
    }

    /// Pages whose title (first) or text contains the query, with the matching line.
    pub fn search(&self, query: &str) -> Vec<(usize, String)> {
        let q = query.trim().to_lowercase();
        let (mut titles, mut bodies) = (Vec::new(), Vec::new());
        for (i, p) in self.pages.iter().enumerate() {
            if p.title.to_lowercase().contains(&q) {
                titles.push((i, String::new()));
            } else if let Ok(text) = self.read(i) {
                let blocks = markdown::from_page(&text);
                if let Some(b) = blocks.iter().skip(1).find(|b| b.plain().to_lowercase().contains(&q)) {
                    bodies.push((i, b.plain().replace('\n', " ")));
                }
            }
        }
        titles.extend(bodies);
        titles
    }

    pub fn set(&mut self, key: &str, value: impl ToString) {
        let value = value.to_string();
        if self.settings.get(key) != Some(&value) {
            self.settings.insert(key.into(), value);
            let text: String = self.settings.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
            // Losing a preference is harmless, so a failure here is not reported.
            let _ = write_atomic(&self.dir.join("settings.txt"), &text);
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
    }
}

fn title_of(text: &str) -> String {
    markdown::from_page(text.lines().next().unwrap_or_default())[0].plain().trim().to_string()
}

fn read_settings(path: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect()
}

/// Writes next to the target and swaps it in, so a crash never leaves half a file.
fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    use io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_live_as_markdown_and_deleting_is_recoverable() {
        let dir = std::env::temp_dir().join(format!("slash-pad-store-{}", std::process::id()));
        let mut s = Store::open(dir.clone()).unwrap();
        assert_eq!(s.pages.len(), 1);
        s.create("# Groceries\n\n- milk\n").unwrap();
        s.create("# Other\n\nmilk tea\n").unwrap();
        assert_eq!(s.search("grocer").len(), 1);
        assert_eq!(s.search("milk").len(), 2);
        s.set("theme", "dark");
        s.trash(1).unwrap();
        assert_eq!(fs::read_dir(dir.join("trash")).unwrap().count(), 1);

        let again = Store::open(dir.clone()).unwrap();
        assert_eq!(again.pages.len(), 2);
        assert_eq!(again.get("theme"), Some("dark"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn moved_pages_keep_their_place() {
        let dir = std::env::temp_dir().join(format!("slash-pad-order-{}", std::process::id()));
        let mut s = Store::open(dir.clone()).unwrap();
        for name in ["C", "B", "A"] {
            s.create(&format!("# {name}\n")).unwrap();
        }
        s.trash(3).unwrap();
        let names = |s: &Store| s.tree().iter().map(|b| s.pages[b.page].title.clone()).collect::<String>();
        s.place(0, None, Some(2));
        assert_eq!(names(&s), "BAC");
        s.place(0, None, None);
        assert_eq!(names(&s), "ACB");
        s.create("# D\n").unwrap();
        assert_eq!((names(&s).as_str(), names(&Store::open(dir.clone()).unwrap()).as_str()), ("DACB", "DACB"));
        s.place(3, Some(1), None);
        s.place(1, Some(3), None);
        s.reveal(3);
        assert_eq!(names(&s), "DABC", "a page never goes into its own subpage");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pages_nest_and_never_inside_themselves() {
        let dir = std::env::temp_dir().join(format!("slash-pad-tree-{}", std::process::id()));
        let mut s = Store::open(dir.clone()).unwrap();
        for name in ["C", "B", "A"] {
            s.create(&format!("# {name}\n")).unwrap();
        }
        s.set_parent(1, Some(0));
        s.set_parent(2, Some(1));
        s.set_parent(0, Some(2));
        assert_eq!((s.path(2), s.subtree(0)), (vec![0, 1, 2], vec![0, 1, 2]));
        let rows = |s: &Store| s.tree().iter().map(|b| (b.page, b.depth)).collect::<Vec<_>>();
        assert_eq!(rows(&s), [(0, 0), (3, 0)]);
        s.reveal(2);
        assert_eq!(rows(&s), [(0, 0), (1, 1), (2, 2), (3, 0)]);

        let mut again = Store::open(dir.clone()).unwrap();
        assert_eq!(again.tree().len(), 4);
        let (a, b) = (again.pages[0].file.clone(), again.pages[1].file.clone());
        again.set("tree", format!("{a}>{b}|{b}>{a}|{a}x>{a}"));
        let looped = Store::open(dir.clone()).unwrap();
        assert_eq!(looped.subtree(0).len() + looped.subtree(1).len(), 3, "one of the two links is dropped");
        assert_eq!(looped.path(0).len() + looped.path(1).len(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn welcome_page_survives_a_save_unchanged() {
        let d = markdown::from_page(WELCOME);
        assert_eq!(markdown::from_page(&markdown::to_page(&d)), d);
    }
}
