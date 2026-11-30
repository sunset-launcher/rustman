//! Split-pane raw-termios TUI engine matching official `archinstall` UX.

use std::io::{self, Write};
use std::mem::MaybeUninit;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Enter,
    Space,
    Tab,
    Esc,
    Backspace,
    Char(char),
    Unknown,
}

/// Restores cooked terminal mode, cursor visibility, and main screen buffer on Drop.
pub struct TermGuard {
    orig: Option<libc::termios>,
}

impl TermGuard {
    pub fn enter() -> io::Result<Self> {
        let is_tty = unsafe { libc::isatty(libc::STDIN_FILENO) == 1 };
        let orig = if is_tty {
            let mut t = MaybeUninit::<libc::termios>::uninit();
            if unsafe { libc::tcgetattr(libc::STDIN_FILENO, t.as_mut_ptr()) } == 0 {
                let orig = unsafe { t.assume_init() };
                let mut raw = orig;
                unsafe { libc::cfmakeraw(&mut raw) };
                // Keep OPOST so '\n' and '\r\n' render predictably, and keep ISIG disabled cleanly in TUI
                raw.c_oflag |= libc::OPOST;
                raw.c_lflag &= !libc::ECHO;
                unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &raw) };
                Some(orig)
            } else {
                None
            }
        } else {
            None
        };

        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H");
        let _ = out.flush();
        Ok(Self { orig })
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        if let Some(orig) = &self.orig {
            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, orig) };
        }
        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[?25h\x1b[?1049l\x1b[0m");
        let _ = out.flush();
    }
}

pub fn term_size() -> (usize, usize) {
    let mut ws = libc::winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) == 0 };
    if ok && ws.ws_col >= 40 && ws.ws_row >= 12 {
        (ws.ws_col as usize, ws.ws_row as usize)
    } else {
        (80, 24)
    }
}

/// Reads one byte directly from kernel `STDIN_FILENO` (bypassing Rust's `BufReader` in `io::stdin()`
/// so `libc::poll(STDIN_FILENO)` accurately reflects queued escape-sequence bytes).
fn read_raw_byte() -> Option<u8> {
    let mut b = 0u8;
    loop {
        let n = unsafe { libc::read(libc::STDIN_FILENO, (&mut b as *mut u8).cast(), 1) };
        if n == 1 {
            return Some(b);
        }
        if n == 0 {
            return None;
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return None;
        }
    }
}

pub fn read_key() -> Key {
    let Some(first) = read_raw_byte() else {
        return Key::Esc;
    };
    match first {
        b'\r' | b'\n' => Key::Enter,
        b' ' => Key::Space,
        b'\t' => Key::Tab,
        127 | 8 => Key::Backspace,
        3 => Key::Esc, // Ctrl-C exits cleanly via Esc handling
        27 => read_escape_seq(),
        c if c < 32 => Key::Unknown,
        first => {
            if first < 0x80 {
                Key::Char(first as char)
            } else {
                let len = if first & 0xE0 == 0xC0 {
                    2
                } else if first & 0xF0 == 0xE0 {
                    3
                } else if first & 0xF8 == 0xF0 {
                    4
                } else {
                    1
                };
                let mut utf = [0u8; 4];
                utf[0] = first;
                for slot in utf.iter_mut().take(len).skip(1) {
                    let Some(next) = read_raw_byte() else {
                        return Key::Unknown;
                    };
                    *slot = next;
                }
                std::str::from_utf8(&utf[..len])
                    .ok()
                    .and_then(|s| s.chars().next())
                    .map(Key::Char)
                    .unwrap_or(Key::Unknown)
            }
        }
    }
}

fn read_escape_seq() -> Key {
    // Poll briefly to distinguish bare Esc from CSI sequences like ESC [ A
    let mut pfd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    let ready = unsafe { libc::poll(&mut pfd, 1, 80) };
    if ready <= 0 {
        return Key::Esc;
    }
    let Some(next) = read_raw_byte() else {
        return Key::Esc;
    };
    if next != b'[' && next != b'O' {
        return Key::Esc;
    }
    let Some(code) = read_raw_byte() else {
        return Key::Esc;
    };
    if code.is_ascii_digit() {
        let mut cur = code;
        // Consume CSI sequence until final byte (0x40..=0x7E) so no stray '~' stays queued
        while !(0x40..=0x7e).contains(&cur) {
            let Some(b) = read_raw_byte() else {
                break;
            };
            cur = b;
        }
        return match (code, cur) {
            (b'5', b'~') => Key::PageUp,
            (b'6', b'~') => Key::PageDown,
            _ => Key::Unknown,
        };
    }
    match code {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' => Key::Right,
        b'D' => Key::Left,
        _ => Key::Unknown,
    }
}

pub fn clip_str(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars == 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

pub fn pad_str(s: &str, width: usize) -> String {
    let clipped = clip_str(s, width);
    let len = clipped.chars().count();
    if len >= width {
        clipped
    } else {
        format!("{clipped}{}", " ".repeat(width - len))
    }
}

fn draw_header(out: &mut impl Write, cols: usize, title: &str, subtitle: &str) {
    let _ = write!(out, "\x1b[H\x1b[0m");
    let _ = write!(
        out,
        "\x1b[1;38;5;220m  ☀  {}\x1b[0m  \x1b[38;5;245m{}\x1b[K\r\n",
        clip_str(title, cols.saturating_sub(10)),
        clip_str(subtitle, cols / 2)
    );
    let _ = write!(out, "\x1b[38;5;208m{}\x1b[0m\r\n", "─".repeat(cols));
}

fn draw_footer(out: &mut impl Write, rows: usize, cols: usize, hint: &str) {
    let _ = write!(out, "\x1b[{};1H\x1b[0m", rows.saturating_sub(1));
    let _ = write!(out, "\x1b[38;5;238m{}\x1b[0m\x1b[K\r\n", "─".repeat(cols));
    let _ = write!(
        out,
        "\x1b[38;5;250m {}\x1b[0m\x1b[K",
        clip_str(hint, cols.saturating_sub(2))
    );
}

#[derive(Clone, Debug)]
pub struct GlobalMenuEntry {
    pub label: String,
    pub configured: bool,
    pub mandatory: bool,
    pub separator: bool,
    pub preview: Vec<String>,
}

/// Renders the archinstall-style two-pane GlobalMenu and returns the selected item index or `None` on Esc/Abort.
pub fn global_menu_step(
    title: &str,
    subtitle: &str,
    entries: &[GlobalMenuEntry],
    cursor: &mut usize,
) -> Option<usize> {
    let mut out = io::stdout();
    let mut scroll = 0usize;
    loop {
        let (cols, rows) = term_size();
        let body_rows = rows.saturating_sub(5).max(5);
        let left_w = ((cols * 42) / 100).max(26).min(cols.saturating_sub(20));
        let right_w = cols.saturating_sub(left_w + 4);

        if *cursor < scroll {
            scroll = *cursor;
        }
        if *cursor >= scroll + body_rows {
            scroll = *cursor + 1 - body_rows;
        }

        draw_header(&mut out, cols, title, subtitle);

        let cur_preview = entries
            .get(*cursor)
            .map(|e| e.preview.as_slice())
            .unwrap_or(&[]);

        for r in 0..body_rows {
            let idx = scroll + r;
            let left_cell = if let Some(ent) = entries.get(idx) {
                if ent.separator {
                    format!("\x1b[38;5;238m{}\x1b[0m", "─".repeat(left_w))
                } else {
                    let check = if ent.configured {
                        "\x1b[32m✓\x1b[0m"
                    } else if ent.mandatory {
                        "\x1b[31m*\x1b[0m"
                    } else {
                        " "
                    };
                    let text = pad_str(&ent.label, left_w.saturating_sub(7));
                    if idx == *cursor {
                        format!("\x1b[48;5;237;1;38;5;220m > [{check}\x1b[48;5;237;1;38;5;220m] {text}\x1b[0m")
                    } else {
                        format!("   [{check}] {text}")
                    }
                }
            } else {
                " ".repeat(left_w)
            };

            let right_cell = if let Some(line) = cur_preview.get(r) {
                pad_str(line, right_w)
            } else {
                " ".repeat(right_w)
            };
            let _ = write!(
                out,
                "{left_cell} \x1b[38;5;238m│\x1b[0m \x1b[38;5;252m{right_cell}\x1b[0m\r\n"
            );
        }

        draw_footer(
            &mut out,
            rows,
            cols,
            "↑/↓ / j/k: Move   Enter: Select   * Mandatory   ✓ Configured   q/Esc: Abort",
        );
        let _ = out.flush();

        match read_key() {
            Key::Up | Key::Char('k') => {
                if *cursor > 0 {
                    *cursor -= 1;
                    while *cursor > 0 && entries[*cursor].separator {
                        *cursor -= 1;
                    }
                }
            }
            Key::Down | Key::Char('j') => {
                if *cursor + 1 < entries.len() {
                    *cursor += 1;
                    while *cursor + 1 < entries.len() && entries[*cursor].separator {
                        *cursor += 1;
                    }
                }
            }
            Key::Enter => return Some(*cursor),
            Key::Esc | Key::Char('q') => return None,
            _ => {}
        }
    }
}

/// Interactive single-choice list with live `/` search filter (as in `archinstall`).
pub fn select_one(
    header: &str,
    items: &[(String, Vec<String>)],
    default_idx: usize,
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let mut out = io::stdout();
    let mut search = String::new();
    let mut filtering = false;
    let mut cursor = default_idx.min(items.len().saturating_sub(1));
    let mut scroll = 0usize;

    loop {
        let filtered: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, (label, _))| {
                search.is_empty()
                    || label
                        .to_ascii_lowercase()
                        .contains(&search.to_ascii_lowercase())
            })
            .map(|(i, _)| i)
            .collect();

        if cursor >= filtered.len() {
            cursor = filtered.len().saturating_sub(1);
        }
        let (cols, rows) = term_size();
        let has_preview = items.iter().any(|(_, p)| !p.is_empty());
        let body_rows = rows.saturating_sub(7).max(5);
        if cursor < scroll {
            scroll = cursor;
        }
        if cursor >= scroll + body_rows {
            scroll = cursor + 1 - body_rows;
        }

        draw_header(&mut out, cols, "Sunrise Linux Installer", header);
        let filter_line = if filtering {
            format!("\x1b[38;5;220m  {}\x1b[0m", clip_str(&format!("Filter: {search}_"), cols.saturating_sub(3)))
        } else if !search.is_empty() {
            format!(
                "\x1b[38;5;214m  {}\x1b[0m",
                clip_str(&format!("Filter: {search}  (/ to edit, Esc to clear)"), cols.saturating_sub(3))
            )
        } else {
            "\x1b[38;5;244m  Press '/' to filter...\x1b[0m".to_string()
        };
        let _ = write!(out, "{filter_line}\x1b[K\r\n");

        let left_w = if has_preview {
            ((cols * 45) / 100).max(26).min(cols.saturating_sub(20))
        } else {
            cols.saturating_sub(2)
        };
        let right_w = cols.saturating_sub(left_w + 4);
        let preview = filtered
            .get(cursor)
            .and_then(|&orig| items.get(orig))
            .map(|(_, p)| p.as_slice())
            .unwrap_or(&[]);

        for r in 0..body_rows {
            let line = if let Some(&orig_idx) = filtered.get(scroll + r) {
                let lbl = pad_str(&items[orig_idx].0, left_w.saturating_sub(3));
                if scroll + r == cursor {
                    format!("\x1b[48;5;237;1;38;5;220m > {lbl}\x1b[0m")
                } else {
                    format!("   {lbl}")
                }
            } else {
                " ".repeat(left_w)
            };
            if has_preview {
                let pr = preview.get(r).map(|s| pad_str(s, right_w)).unwrap_or_else(|| " ".repeat(right_w));
                let _ = write!(out, "{line} \x1b[38;5;238m│\x1b[0m {pr}\r\n");
            } else {
                let _ = write!(out, "{line}\x1b[K\r\n");
            }
        }

        draw_footer(&mut out, rows, cols, "↑/↓: Move   Enter: Confirm   /: Search   Esc: Back");
        let _ = out.flush();

        match read_key() {
            Key::Up => cursor = cursor.saturating_sub(1),
            Key::Down => {
                if cursor + 1 < filtered.len() {
                    cursor += 1;
                }
            }
            Key::PageUp => cursor = cursor.saturating_sub(body_rows),
            Key::PageDown => {
                if !filtered.is_empty() {
                    cursor = (cursor + body_rows).min(filtered.len() - 1);
                }
            }
            Key::Enter => {
                if filtering {
                    filtering = false;
                } else {
                    return filtered.get(cursor).copied();
                }
            }
            Key::Char('/') if !filtering => {
                filtering = true;
            }
            Key::Char('k') if !filtering => cursor = cursor.saturating_sub(1),
            Key::Char('j') if !filtering => {
                if cursor + 1 < filtered.len() {
                    cursor += 1;
                }
            }
            Key::Backspace if filtering => {
                search.pop();
                cursor = 0;
                scroll = 0;
            }
            Key::Char(c) if filtering => {
                search.push(c);
                cursor = 0;
                scroll = 0;
            }
            Key::Esc => {
                if filtering {
                    filtering = false;
                } else if !search.is_empty() {
                    search.clear();
                    cursor = 0;
                    scroll = 0;
                } else {
                    return None;
                }
            }
            _ => {}
        }
    }
}

/// Interactive multi-select list (`Space`/`Tab` toggles `[x]`, `Enter` confirms).
pub fn select_multi(
    header: &str,
    items: &[(String, Vec<String>)],
    initially_selected: &[usize],
) -> Option<Vec<usize>> {
    if items.is_empty() {
        return Some(Vec::new());
    }
    let mut selected = vec![false; items.len()];
    for &idx in initially_selected {
        if idx < selected.len() {
            selected[idx] = true;
        }
    }
    let mut out = io::stdout();
    let mut cursor = 0usize;
    let mut scroll = 0usize;

    loop {
        let (cols, rows) = term_size();
        let body_rows = rows.saturating_sub(6).max(5);
        if cursor < scroll {
            scroll = cursor;
        }
        if cursor >= scroll + body_rows {
            scroll = cursor + 1 - body_rows;
        }

        draw_header(&mut out, cols, "Sunrise Linux Installer", header);
        let left_w = ((cols * 50) / 100).max(28).min(cols.saturating_sub(20));
        let right_w = cols.saturating_sub(left_w + 4);
        let preview = items.get(cursor).map(|(_, p)| p.as_slice()).unwrap_or(&[]);

        for r in 0..body_rows {
            let idx = scroll + r;
            let left = if let Some((lbl, _)) = items.get(idx) {
                let mark = if selected[idx] { "\x1b[32mx\x1b[0m" } else { " " };
                let text = pad_str(lbl, left_w.saturating_sub(7));
                if idx == cursor {
                    format!("\x1b[48;5;237;1;38;5;220m > [{mark}\x1b[48;5;237;1;38;5;220m] {text}\x1b[0m")
                } else {
                    format!("   [{mark}] {text}")
                }
            } else {
                " ".repeat(left_w)
            };
            let pr = preview
                .get(r)
                .map(|s| pad_str(s, right_w))
                .unwrap_or_else(|| " ".repeat(right_w));
            let _ = write!(out, "{left} \x1b[38;5;238m│\x1b[0m {pr}\r\n");
        }

        draw_footer(
            &mut out,
            rows,
            cols,
            "↑/↓: Move   Space/Tab: Toggle   Enter: Confirm selection   Esc: Cancel",
        );
        let _ = out.flush();

        match read_key() {
            Key::Up | Key::Char('k') => cursor = cursor.saturating_sub(1),
            Key::Down | Key::Char('j') => {
                if cursor + 1 < items.len() {
                    cursor += 1;
                }
            }
            Key::Space | Key::Tab => {
                selected[cursor] = !selected[cursor];
            }
            Key::Enter => {
                let res = selected
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &s)| if s { Some(i) } else { None })
                    .collect();
                return Some(res);
            }
            Key::Esc | Key::Char('q') => return None,
            _ => {}
        }
    }
}

pub fn input_text(header: &str, prompt: &str, initial: &str, secret: bool) -> Option<String> {
    let mut out = io::stdout();
    let mut val = initial.to_string();
    loop {
        let (cols, rows) = term_size();
        draw_header(&mut out, cols, "Sunrise Linux Installer", header);
        let _ = write!(out, "\r\n  \x1b[1;38;5;220m{prompt}\x1b[0m\x1b[K\r\n");
        let shown = if secret {
            "*".repeat(val.chars().count())
        } else {
            val.clone()
        };
        let _ = write!(
            out,
            "  \x1b[48;5;236m {}_ \x1b[0m\x1b[K\r\n",
            clip_str(&shown, cols.saturating_sub(8))
        );
        for _ in 0..rows.saturating_sub(9) {
            let _ = write!(out, "\x1b[K\r\n");
        }
        draw_footer(&mut out, rows, cols, "Enter: Confirm   Backspace: Delete   Esc: Cancel");
        let _ = out.flush();

        match read_key() {
            Key::Enter => return Some(val),
            Key::Backspace => {
                val.pop();
            }
            Key::Char(c) => val.push(c),
            Key::Esc => return None,
            _ => {}
        }
    }
}

pub fn confirm_modal(header: &str, lines: &[String]) -> bool {
    let mut out = io::stdout();
    let mut scroll = 0usize;
    let mut yes_selected = true;
    loop {
        let (cols, rows) = term_size();
        let body_rows = rows.saturating_sub(8).max(4);
        draw_header(&mut out, cols, "Sunrise Linux Installer", header);
        for r in 0..body_rows {
            let line = lines.get(scroll + r).map(|s| s.as_str()).unwrap_or("");
            let _ = write!(
                out,
                "  {}\x1b[K\r\n",
                clip_str(line, cols.saturating_sub(4))
            );
        }
        let btn_yes = if yes_selected {
            "\x1b[48;5;208;30;1m [ Proceed / Yes ] \x1b[0m"
        } else {
            "   Proceed / Yes   "
        };
        let btn_no = if !yes_selected {
            "\x1b[48;5;238;97;1m [ Back / No ] \x1b[0m"
        } else {
            "   Back / No   "
        };
        let _ = write!(out, "\r\n    {btn_yes}     {btn_no}\x1b[K\r\n");
        draw_footer(
            &mut out,
            rows,
            cols,
            "←/→/Tab: Switch button   ↑/↓: Scroll   Enter: Confirm   Esc: Cancel",
        );
        let _ = out.flush();

        match read_key() {
            Key::Left | Key::Right | Key::Tab => yes_selected = !yes_selected,
            Key::Up => scroll = scroll.saturating_sub(1),
            Key::Down => {
                if scroll + body_rows < lines.len() {
                    scroll += 1;
                }
            }
            Key::Enter => return yes_selected,
            Key::Esc => return false,
            _ => {}
        }
    }
}

pub fn show_message(header: &str, lines: &[String]) {
    let mut out = io::stdout();
    let (cols, rows) = term_size();
    let body_rows = rows.saturating_sub(6).max(4);
    draw_header(&mut out, cols, "Sunrise Linux Installer", header);
    for r in 0..body_rows {
        let line = lines.get(r).map(|s| s.as_str()).unwrap_or("");
        let _ = write!(out, "  {}\x1b[K\r\n", clip_str(line, cols.saturating_sub(4)));
    }
    draw_footer(&mut out, rows, cols, "Press any key to continue...");
    let _ = out.flush();
    let _ = read_key();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_and_pad_handle_utf8_cleanly() {
        assert_eq!(clip_str("hello world", 5), "hell…");
        assert_eq!(pad_str("hi", 5), "hi   ");
        assert_eq!(clip_str("привет", 4), "при…");
    }
}
