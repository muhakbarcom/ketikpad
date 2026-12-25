# SlashPad for Windows

**English** · [Bahasa Indonesia](README.id.md)

A free, open-source notepad for Windows that types like Notion: slash commands, Markdown shortcuts, and blocks you can drag. One portable `.exe` of about **700 KB**, no installer, no account, no Electron. Built natively with Rust and Direct2D.

**[Download for Windows](https://github.com/muhakbarcom/slash-pad/releases/latest/download/slash-pad.exe)** · [Website](https://muhakbarcom.github.io/slash-pad/)

![SlashPad with tabs, a breadcrumb, nested pages and a page of to-dos](docs/pages-light.png)

## Features

- **Slash menu**: type `/` and pick a block, or keep typing to filter (`/todo`, `/h2`, `/code`).
- **Markdown as you type**: `#`, `-`, `1.`, `[]`, `>` and friends turn into blocks; `**bold**`, `*italic*`, `~~strike~~` and `` `code` `` are styled as you close them.
- **Blocks**: text, three headings, bulleted, numbered and to-do lists, toggles, quotes, callouts, code and dividers, all of which can be nested.
- **Tables**: type `/table` and move through the cells with `Tab` and `Enter`. Add rows and columns along the edges, align them from the menu, or paste cells straight from a spreadsheet.
- **Pictures**: type `/image`, paste a screenshot or drop files on the page, then drag the edge to resize. They are copied to an `images` folder next to your pages.
- **Quick notes**: `Ctrl + J` opens today's page, and `Ctrl + M` does so in a small window that stays on top. Pick a shortcut under the note icon to open it from any app; SlashPad then keeps running next to the clock, and can start with Windows if you want.
- **Drag to rearrange**: hover a line and drag its dots, or click them to duplicate, delete or turn it into something else.
- **Tabs**: keep several pages open and drag them into order; each remembers its place and undo history, also when you switch back and forth.
- **Pages inside pages**: nest them as deep as you like; the breadcrumb shows where you are and leads back up. Type `/page` to add a subpage with a link to it, or drag pages in the side bar to nest and reorder them.
- **Pages with instant search**: `Ctrl + K` looks through titles and contents.
- **Find and replace**: `Ctrl + F` marks every match in the page, also inside closed toggles; `Ctrl + H` replaces one or all, and formatting stays.
- **Links with a title**: select some words and press `Ctrl + K`, paste an address over them, or type `[text](https://…)`.
- **Trash**: deleted pages wait there until you restore them, together with their subpages, or delete them for good.
- **Light and dark**: follows Windows until you choose.
- **Updates in one click**: the app tells you about a new version, shows what changed and installs it.
- **Your files stay yours**: every page is a plain `.md` file, saved as you type, and never leaves your PC. The app only goes online to look for updates.

| The slash menu | Blocks in the dark theme |
| --- | --- |
| ![The slash menu](docs/slash.png) | ![Blocks in the dark theme](docs/blocks-dark.png) |

![A page with a picture and a table](docs/table-light.png)

## Install

1. Download [`slash-pad.exe`](https://github.com/muhakbarcom/slash-pad/releases/latest/download/slash-pad.exe) and run it. The file is not code-signed, so Windows SmartScreen may appear: choose **More info** → **Run anyway**.
2. Pages are kept in `Documents\SlashPad`. To carry them along with the app instead, create a folder named `data` next to `slash-pad.exe` before starting it.
3. From version 0.2.0 on, the app updates itself: use the button at the bottom of the side bar. It asks GitHub for a newer version once a day, which you can turn off there. See the [changelog](CHANGELOG.md).

## Typing shortcuts

| Type at the start of a line | You get |
| --- | --- |
| `#` `##` `###` + space | Heading 1, 2, 3 |
| `-` or `*` + space | Bulleted list |
| `1.` + space | Numbered list |
| `[]` + space | To-do |
| `>` + space | Toggle |
| `"` + space | Quote |
| `!` + space | Callout |
| ` ``` ` | Code block |
| `---` | Divider |

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl + K` | Find a page, or link the selected text |
| `Ctrl + F` / `H` | Find / replace in the page |
| `F3` / `Shift + F3` | Next / previous match |
| `Ctrl + N` | New page |
| `Ctrl + T` / `W` | New tab / close tab |
| `Ctrl + Tab`, `Ctrl + 1` … `9` | Switch tabs |
| `Alt + ←` / `→`, or the side buttons of the mouse | Back / forward |
| `Ctrl + click` or middle click on a page | Open it in a new tab |
| `Ctrl + B` / `I` / `U` / `E` | Bold / italic / underline / code |
| `Ctrl + Shift + S` | Strikethrough |
| `Ctrl + Shift + 0` … `8` | Turn into text, heading 1–3, to-do, bullet, number, toggle, code |
| `Ctrl + J` | Today's page |
| `Ctrl + M` | Small window with today's page, and back; `Esc` puts it away |
| `Tab` / `Shift + Tab` | Nest / un-nest, or the next / previous cell of a table |
| `Shift + Enter` | Line break inside a block or cell |
| `Ctrl + Enter` | Check a to-do, open a toggle, or leave a code block or table |
| `Ctrl + Shift + ↑` / `↓` | Move the block |
| `Ctrl + D` | Duplicate the block |
| `Ctrl + Shift + V` | Paste as plain text |
| Double-click a picture | Open it in your picture viewer |
| `Ctrl + click` | Open a link |
| `Ctrl + Shift + L` | Light / dark |
| `Ctrl + \` | Show / hide the side bar |

## Build from source

Needs [Rust](https://rustup.rs) with the Windows MSVC toolchain.

```powershell
cargo test
cargo build --release
```

The result is `target/release/slash-pad.exe`.

## License

[MIT](LICENSE). SlashPad is an independent project and is not affiliated with Notion Labs, Inc.
