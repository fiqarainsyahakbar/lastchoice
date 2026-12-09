#![windows_subsystem = "windows"]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::fs;
use std::mem::{size_of, zeroed};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, FillRect, GetDC, GetDIBits,
    GetStockObject, InvalidateRect, LineTo, MoveToEx, ReleaseDC, RoundRect, ScreenToClient,
    SelectObject, SetBkMode, SetTextColor, TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HDC, NULL_BRUSH, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, RegisterHotKey, SendInput, HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD,
    KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MAP_VIRTUAL_KEY_TYPE, VIRTUAL_KEY, VK_BACK,
    VK_ESCAPE, VK_F2, VK_MENU, VK_RETURN, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW, GetWindowRect,
    PostMessageW, PostQuitMessage, RegisterClassW, SetLayeredWindowAttributes, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, LWA_ALPHA, LWA_COLORKEY, MSG, SW_SHOW, WM_APP,
    WM_CHAR, WM_DESTROY, WM_ERASEBKGND, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEWHEEL,
    WM_NCHITTEST, WM_PAINT, WM_SIZE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
    WS_POPUP, WS_VISIBLE,
};

const WIN_W: i32 = 348;
const WIN_H: i32 = 514;
const VISIBLE_ROWS: usize = 10;
const SCAN_W: i32 = 260;
const SCAN_H: i32 = 132;
const WM_OCR_UPDATE: u32 = WM_APP + 1;

const RAW_DICT: &str = include_str!("words.txt");
static IS_TYPING: AtomicBool = AtomicBool::new(false);

fn cache_file_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("learned_glyphs.bin")))
        .unwrap_or_else(|| PathBuf::from("learned_glyphs.bin"))
}

struct FastRng(u64);

impl FastRng {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e3779b97f4a7c15);
        let addr = &nanos as *const u64 as u64;
        Self(nanos ^ addr.rotate_left(17) ^ 0xda942042e4dd58b5)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range_u64(&mut self, min: u64, max: u64) -> u64 {
        if max <= min {
            return min;
        }
        min + (self.next_u64() % (max - min + 1))
    }
}

fn is_left_hand(ch: char) -> bool {
    matches!(
        ch.to_ascii_lowercase(),
        'q' | 'w' | 'e' | 'r' | 't' | 'a' | 's' | 'd' | 'f' | 'g' | 'z' | 'x' | 'c' | 'v' | 'b'
    )
}

unsafe fn make_key_input(vk: u16, key_up: bool) -> INPUT {
    let scan = MapVirtualKeyW(vk as u32, MAP_VIRTUAL_KEY_TYPE(0)) as u16;
    let flags = if key_up {
        KEYEVENTF_KEYUP
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

unsafe fn send_vk_human(vk: u16, rng: &mut FastRng) {
    let down = [make_key_input(vk, false)];
    let _ = SendInput(&down, size_of::<INPUT>() as i32);
    thread::sleep(Duration::from_millis(rng.range_u64(28, 42)));
    let up = [make_key_input(vk, true)];
    let _ = SendInput(&up, size_of::<INPUT>() as i32);
}

unsafe fn send_alt_tab(rng: &mut FastRng) {
    let alt_vk = VK_MENU.0;
    let tab_vk = VK_TAB.0;
    let _ = SendInput(&[make_key_input(alt_vk, false)], size_of::<INPUT>() as i32);
    thread::sleep(Duration::from_millis(rng.range_u64(20, 30)));
    let _ = SendInput(&[make_key_input(tab_vk, false)], size_of::<INPUT>() as i32);
    thread::sleep(Duration::from_millis(rng.range_u64(22, 32)));
    let _ = SendInput(&[make_key_input(tab_vk, true)], size_of::<INPUT>() as i32);
    thread::sleep(Duration::from_millis(rng.range_u64(18, 28)));
    let _ = SendInput(&[make_key_input(alt_vk, true)], size_of::<INPUT>() as i32);
}

fn auto_type_to_roblox(word: &str, raw_hint: &str) {
    if IS_TYPING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    let hint_prefix: String = raw_hint
        .split('.')
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_lowercase())
        .collect();

    let word_lower = word.to_ascii_lowercase();
    let skip_chars = if !hint_prefix.is_empty() && word_lower.starts_with(&hint_prefix) {
        hint_prefix.chars().count()
    } else {
        1
    };

    let remaining_text: String = word
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .skip(skip_chars)
        .collect();

    thread::spawn(move || unsafe {
        let mut rng = FastRng::new();

        send_alt_tab(&mut rng);
        thread::sleep(Duration::from_millis(rng.range_u64(165, 210)));

        let mut prev_char: Option<char> = None;

        for ch in remaining_text.chars() {
            let lc = ch.to_ascii_lowercase();
            let vk = ch.to_ascii_uppercase() as u16;
            send_vk_human(vk, &mut rng);

            let delay_ms = match prev_char {
                Some(prev) if prev == lc => rng.range_u64(100, 135),
                Some(prev) if is_left_hand(prev) != is_left_hand(lc) => rng.range_u64(58, 86),
                _ => rng.range_u64(72, 108),
            };
            thread::sleep(Duration::from_millis(delay_ms));
            prev_char = Some(lc);
        }

        thread::sleep(Duration::from_millis(rng.range_u64(70, 105)));
        send_vk_human(VK_RETURN.0, &mut rng);

        IS_TYPING.store(false, Ordering::SeqCst);
    });
}

struct WordEngine {
    index: HashMap<char, Vec<&'static str>>,
    session_id: usize,
    used_in_session: HashSet<String>,
}

impl WordEngine {
    fn new(raw: &'static str) -> Self {
        let mut index: HashMap<char, Vec<&'static str>> = HashMap::new();
        let mut seen: HashSet<String> = HashSet::new();

        for line in raw.lines() {
            let trimmed = line.trim();
            let word = if let Some(after_quote) = trimmed.strip_prefix('"') {
                after_quote.split('"').next().unwrap_or("")
            } else {
                trimmed
            };

            if word.len() >= 2 && word.chars().all(|c| c.is_ascii_alphabetic()) {
                let lw = word.to_ascii_lowercase();
                if seen.insert(lw.clone()) {
                    if let Some(first) = lw.chars().next() {
                        index.entry(first).or_default().push(word);
                    }
                }
            }
        }

        for list in index.values_mut() {
            list.sort_by(|a, b| {
                let score_a = trap_score(a);
                let score_b = trap_score(b);
                score_b.cmp(&score_a).then_with(|| a.len().cmp(&b.len()))
            });
        }

        Self {
            index,
            session_id: 1,
            used_in_session: HashSet::new(),
        }
    }

    fn search(&self, query: &str, limit: usize) -> Vec<&'static str> {
        let q = query.trim().to_ascii_lowercase();
        let Some(first) = q.chars().next() else {
            return Vec::new();
        };

        let (prefix, required_end) = if let Some((p, e)) = q.split_once('.') {
            (p, e.chars().next())
        } else {
            (q.as_str(), None)
        };

        let Some(candidates) = self.index.get(&first) else {
            return Vec::new();
        };

        let mut matching: Vec<&'static str> = candidates
            .iter()
            .copied()
            .filter(|&w| {
                let lw = w.to_ascii_lowercase();
                lw.len() > prefix.len()
                    && !self.used_in_session.contains(&lw)
                    && lw.starts_with(prefix)
                    && required_end.map_or(true, |end| lw.ends_with(end))
            })
            .collect();

        if required_end.is_none() {
            let mut ses_top: Vec<&'static str> = matching
                .iter()
                .copied()
                .filter(|w| w.to_ascii_lowercase().ends_with("ses"))
                .collect();
            ses_top.sort_by_key(|w| w.len());
            ses_top.truncate(3);

            if !ses_top.is_empty() {
                let mut result = Vec::with_capacity(limit.min(matching.len()));
                result.extend_from_slice(&ses_top);

                for w in matching {
                    if result.len() >= limit {
                        break;
                    }
                    if !ses_top.contains(&w) {
                        result.push(w);
                    }
                }
                return result;
            }
        }

        matching.truncate(limit);
        matching
    }

    fn consume_word(&mut self, word: &str) -> bool {
        let lw = word.to_ascii_lowercase();
        if self.used_in_session.contains(&lw) {
            return false;
        }
        self.used_in_session.insert(lw);
        true
    }

    fn reset_session(&mut self) {
        self.used_in_session.clear();
        self.session_id += 1;
    }
}

fn trap_score(word: &str) -> u8 {
    match word.chars().last().map(|c| c.to_ascii_lowercase()) {
        Some('x' | 'z' | 'q') => 10,
        Some('y' | 'v' | 'k' | 'j') => 7,
        Some('w' | 'h' | 'f') => 4,
        _ => 1,
    }
}

#[derive(Clone)]
struct CapturedGlyph {
    grid: [u8; 1024],
    aspect: f32,
    holes: u8,
}

#[derive(Clone)]
struct LearnedGlyph {
    ch: char,
    grid: [u8; 1024],
    blur: [i32; 1024],
    ink_count: i32,
    aspect: f32,
    holes: u8,
}

impl LearnedGlyph {
    fn from_captured(ch: char, cap: &CapturedGlyph) -> Self {
        let blur = make_blur_map(&cap.grid);
        let ink_count = cap.grid.iter().map(|&v| v as i32).sum::<i32>().max(1);
        Self {
            ch: ch.to_ascii_lowercase(),
            grid: cap.grid,
            blur,
            ink_count,
            aspect: cap.aspect,
            holes: cap.holes,
        }
    }
}

fn load_learned_glyphs() -> Vec<LearnedGlyph> {
    let Ok(data) = fs::read(cache_file_path()) else {
        return Vec::new();
    };
    let chunk_size = 1030;
    let mut out = Vec::new();
    for chunk in data.chunks_exact(chunk_size) {
        let ch = chunk[0] as char;
        if !ch.is_ascii_lowercase() {
            continue;
        }
        let holes = chunk[1];
        let aspect = f32::from_le_bytes([chunk[2], chunk[3], chunk[4], chunk[5]]);
        let mut grid = [0u8; 1024];
        grid.copy_from_slice(&chunk[6..1030]);
        let blur = make_blur_map(&grid);
        let ink_count = grid.iter().map(|&v| v as i32).sum::<i32>().max(1);
        out.push(LearnedGlyph {
            ch,
            grid,
            blur,
            ink_count,
            aspect,
            holes,
        });
    }
    out
}

fn save_learned_glyphs(list: &[LearnedGlyph]) {
    let mut buf = Vec::with_capacity(list.len() * 1030);
    for g in list {
        buf.push(g.ch as u8);
        buf.push(g.holes);
        buf.extend_from_slice(&g.aspect.to_le_bytes());
        buf.extend_from_slice(&g.grid);
    }
    let _ = fs::write(cache_file_path(), buf);
}

struct AppState {
    engine: WordEngine,
    input: String,
    matches: Vec<&'static str>,
    scroll_offset: usize,
    auto_enabled: Arc<AtomicBool>,
    latest_ocr: Arc<Mutex<String>>,
    latest_glyphs: Arc<Mutex<Vec<CapturedGlyph>>>,
    learned_templates: Arc<Mutex<Vec<LearnedGlyph>>>,
    ocr_status: Arc<Mutex<String>>,
    last_applied_ocr: String,
    active_frame_glyphs: Vec<CapturedGlyph>,
    learned_count: usize,
}

impl AppState {
    fn new(
        auto_enabled: Arc<AtomicBool>,
        latest_ocr: Arc<Mutex<String>>,
        latest_glyphs: Arc<Mutex<Vec<CapturedGlyph>>>,
        learned_templates: Arc<Mutex<Vec<LearnedGlyph>>>,
        ocr_status: Arc<Mutex<String>>,
    ) -> Self {
        let count = learned_templates.lock().unwrap().len();
        Self {
            engine: WordEngine::new(RAW_DICT),
            input: String::new(),
            matches: Vec::new(),
            scroll_offset: 0,
            auto_enabled,
            latest_ocr,
            latest_glyphs,
            learned_templates,
            ocr_status,
            last_applied_ocr: String::new(),
            active_frame_glyphs: Vec::new(),
            learned_count: count,
        }
    }

    fn update_query(&mut self) {
        self.matches = self.engine.search(&self.input, 250);
        self.scroll_offset = 0;

        let typed_prefix = self.input.split('.').next().unwrap_or("");
        if !typed_prefix.is_empty()
            && typed_prefix.len() == self.active_frame_glyphs.len()
            && typed_prefix.chars().all(|c| c.is_ascii_alphabetic())
            && !typed_prefix.eq_ignore_ascii_case(&self.last_applied_ocr)
        {
            let mut guard = self.learned_templates.lock().unwrap();
            let mut changed = false;
            for (i, ch) in typed_prefix.chars().enumerate() {
                let lc = ch.to_ascii_lowercase();
                if self.last_applied_ocr.chars().nth(i) != Some(lc) {
                    guard.push(LearnedGlyph::from_captured(lc, &self.active_frame_glyphs[i]));
                    changed = true;
                }
            }
            if changed {
                if guard.len() > 260 {
                    let drain_n = guard.len() - 260;
                    guard.drain(0..drain_n);
                }
                self.learned_count = guard.len();
                save_learned_glyphs(&guard);
                self.last_applied_ocr = typed_prefix.to_ascii_lowercase();
            }
        }
    }

    fn select_index(&mut self, idx: usize) {
        if let Some(&word) = self.matches.get(idx) {
            if !self.engine.consume_word(word) {
                self.update_query();
                return;
            }
            let hints = if self.input.is_empty() {
                word.chars().take(1).collect::<String>()
            } else {
                self.input.clone()
            };
            auto_type_to_roblox(word, &hints);
            self.input.clear();
            self.matches.clear();
            self.scroll_offset = 0;
        }
    }

    fn reset_session(&mut self) {
        self.engine.reset_session();
        self.input.clear();
        self.matches.clear();
        self.scroll_offset = 0;
        self.last_applied_ocr.clear();
    }

    fn scroll_by(&mut self, delta_rows: isize) {
        if self.matches.len() <= VISIBLE_ROWS {
            self.scroll_offset = 0;
            return;
        }
        let max_offset = self.matches.len() - VISIBLE_ROWS;
        let next = (self.scroll_offset as isize + delta_rows).clamp(0, max_offset as isize);
        self.scroll_offset = next as usize;
    }
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

#[derive(Clone, Copy)]
struct LetterBox {
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
    holes: u8,
}

fn compute_holes(is_ink: &[bool], w: usize, h: usize, b: LetterBox) -> u8 {
    let x0 = (b.min_x - 1).max(0) as usize;
    let y0 = (b.min_y - 1).max(0) as usize;
    let x1 = (b.max_x + 1).min(w as i32 - 1) as usize;
    let y1 = (b.max_y + 1).min(h as i32 - 1) as usize;

    let bw = x1 - x0 + 1;
    let bh = y1 - y0 + 1;
    let mut visited = vec![false; bw * bh];
    let mut q = VecDeque::new();

    for lx in 0..bw {
        for ly in [0, bh - 1] {
            let lidx = ly * bw + lx;
            if !is_ink[(y0 + ly) * w + (x0 + lx)] && !visited[lidx] {
                visited[lidx] = true;
                q.push_back((lx, ly));
            }
        }
    }
    for ly in 0..bh {
        for lx in [0, bw - 1] {
            let lidx = ly * bw + lx;
            if !is_ink[(y0 + ly) * w + (x0 + lx)] && !visited[lidx] {
                visited[lidx] = true;
                q.push_back((lx, ly));
            }
        }
    }

    while let Some((cx, cy)) = q.pop_front() {
        for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
            let nx = cx as isize + dx;
            let ny = cy as isize + dy;
            if nx >= 0 && nx < bw as isize && ny >= 0 && ny < bh as isize {
                let nlx = nx as usize;
                let nly = ny as usize;
                let lidx = nly * bw + nlx;
                if !is_ink[(y0 + nly) * w + (x0 + nlx)] && !visited[lidx] {
                    visited[lidx] = true;
                    q.push_back((nlx, nly));
                }
            }
        }
    }

    let mut hole_count = 0u8;
    for ly in 1..bh.saturating_sub(1) {
        for lx in 1..bw.saturating_sub(1) {
            let lidx = ly * bw + lx;
            if !is_ink[(y0 + ly) * w + (x0 + lx)] && !visited[lidx] {
                visited[lidx] = true;
                q.push_back((lx, ly));
                let mut area = 0usize;

                while let Some((cx, cy)) = q.pop_front() {
                    area += 1;
                    for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                        let nx = cx as isize + dx;
                        let ny = cy as isize + dy;
                        if nx >= 0 && nx < bw as isize && ny >= 0 && ny < bh as isize {
                            let nlx = nx as usize;
                            let nly = ny as usize;
                            let n_lidx = nly * bw + nlx;
                            if !is_ink[(y0 + nly) * w + (x0 + nlx)] && !visited[n_lidx] {
                                visited[n_lidx] = true;
                                q.push_back((nlx, nly));
                            }
                        }
                    }
                }

                if area >= 4 {
                    hole_count = hole_count.saturating_add(1);
                }
            }
        }
    }

    hole_count
}

fn resample_32x32(
    is_ink: &[bool],
    w: usize,
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
) -> [u8; 1024] {
    let mut grid = [0u8; 1024];
    let bw = (max_x - min_x + 1).max(1);
    let bh = (max_y - min_y + 1).max(1);

    for ty in 0..32i32 {
        let sy0 = min_y + (ty * bh) / 32;
        let sy1 = (min_y + ((ty + 1) * bh) / 32).max(sy0 + 1).min(max_y + 1);
        for tx in 0..32i32 {
            let sx0 = min_x + (tx * bw) / 32;
            let sx1 = (min_x + ((tx + 1) * bw) / 32).max(sx0 + 1).min(max_x + 1);

            let mut ink = 0i32;
            let mut total = 0i32;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    total += 1;
                    if is_ink[sy as usize * w + sx as usize] {
                        ink += 1;
                    }
                }
            }
            if ink * 2 >= total.max(1) {
                grid[(ty * 32 + tx) as usize] = 1;
            }
        }
    }
    grid
}

fn make_blur_map(grid: &[u8; 1024]) -> [i32; 1024] {
    let mut blur = [0i32; 1024];
    for y in 0..32i32 {
        for x in 0..32i32 {
            let mut best = 0i32;
            for dy in -2..=2i32 {
                for dx in -2..=2i32 {
                    let nx = x + dx;
                    let ny = y + dy;
                    if (0..32).contains(&nx) && (0..32).contains(&ny) {
                        if grid[(ny * 32 + nx) as usize] == 1 {
                            let dist = dx.abs().max(dy.abs());
                            let w = match dist {
                                0 => 4,
                                1 => 2,
                                _ => 1,
                            };
                            if w > best {
                                best = w;
                            }
                        }
                    }
                }
            }
            blur[(y * 32 + x) as usize] = best;
        }
    }
    blur
}

struct GlyphMatcher {
    base_templates: Vec<LearnedGlyph>,
    learned_templates: Arc<Mutex<Vec<LearnedGlyph>>>,
}

impl GlyphMatcher {
    unsafe fn new(learned_templates: Arc<Mutex<Vec<LearnedGlyph>>>) -> Self {
        let mut base_templates = Vec::new();
        let fonts = [
            w!("Fredoka"),
            w!("Arial Rounded MT Bold"),
            w!("Segoe UI Black"),
            w!("Arial Black"),
            w!("Comic Sans MS"),
            w!("Trebuchet MS"),
            w!("Verdana"),
            w!("Arial"),
        ];

        let screen_dc = GetDC(HWND::default());
        let dc = CreateCompatibleDC(screen_dc);
        let bmp = CreateCompatibleBitmap(screen_dc, 72, 72);
        let old_bmp = SelectObject(dc, bmp);

        let white_brush = CreateSolidBrush(rgb(255, 255, 255));
        let black_brush = CreateSolidBrush(rgb(0, 0, 0));
        let rect = RECT {
            left: 0,
            top: 0,
            right: 72,
            bottom: 72,
        };
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, rgb(0, 0, 0));

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 72,
                biHeight: -72,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; 72 * 72 * 4];

        let extract_template = |buf: &[u8], ch: char| -> Option<LearnedGlyph> {
            let mut is_ink = vec![false; 72 * 72];
            let mut min_x = 72i32;
            let mut min_y = 72i32;
            let mut max_x = 0i32;
            let mut max_y = 0i32;

            for y in 0..72i32 {
                for x in 0..72i32 {
                    let idx = (y * 72 + x) as usize;
                    let px = idx * 4;
                    let luma = ((buf[px + 2] as i32) * 77
                        + (buf[px + 1] as i32) * 150
                        + (buf[px] as i32) * 29)
                        >> 8;
                    if luma < 140 {
                        is_ink[idx] = true;
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                }
            }

            if max_x >= min_x && max_y >= min_y {
                let tw = (max_x - min_x + 1).max(1) as f32;
                let th = (max_y - min_y + 1).max(1) as f32;
                let grid = resample_32x32(&is_ink, 72, min_x, min_y, max_x, max_y);
                let blur = make_blur_map(&grid);
                let ink_count = grid.iter().map(|&v| v as i32).sum::<i32>().max(1);
                let holes = compute_holes(
                    &is_ink,
                    72,
                    72,
                    LetterBox {
                        min_x,
                        min_y,
                        max_x,
                        max_y,
                        holes: 0,
                    },
                );
                Some(LearnedGlyph {
                    ch,
                    grid,
                    blur,
                    ink_count,
                    aspect: tw / th,
                    holes,
                })
            } else {
                None
            }
        };

        for &font_name in &fonts {
            let font = CreateFontW(52, 0, 0, 0, 800, 0, 0, 0, 0, 0, 0, 0, 0, font_name);
            let old_font = SelectObject(dc, font);

            for up_ch in 'A'..='Z' {
                FillRect(dc, &rect, white_brush);
                let s = up_ch.to_string();
                let wide: Vec<u16> = s.encode_utf16().collect();
                let _ = TextOutW(dc, 12, 8, &wide);

                GetDIBits(
                    dc,
                    bmp,
                    0,
                    72,
                    Some(buf.as_mut_ptr() as *mut c_void),
                    &mut bmi,
                    DIB_RGB_COLORS,
                );

                if let Some(t) = extract_template(&buf, up_ch.to_ascii_lowercase()) {
                    base_templates.push(t);
                }

                if up_ch == 'J' {
                    let bar_rect = RECT {
                        left: 16,
                        top: 16,
                        right: 42,
                        bottom: 23,
                    };
                    FillRect(dc, &bar_rect, black_brush);
                    GetDIBits(
                        dc,
                        bmp,
                        0,
                        72,
                        Some(buf.as_mut_ptr() as *mut c_void),
                        &mut bmi,
                        DIB_RGB_COLORS,
                    );
                    if let Some(t) = extract_template(&buf, 'j') {
                        base_templates.push(t);
                    }
                }
            }

            SelectObject(dc, old_font);
            let _ = DeleteObject(font);
        }

        let _ = DeleteObject(black_brush);
        let _ = DeleteObject(white_brush);
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(dc);
        ReleaseDC(HWND::default(), screen_dc);

        Self {
            base_templates,
            learned_templates,
        }
    }

    fn classify(&self, is_ink: &[bool], w: usize, b: LetterBox) -> (char, CapturedGlyph) {
        let bw = (b.max_x - b.min_x + 1).max(1);
        let bh = (b.max_y - b.min_y + 1).max(1);
        let aspect = bw as f32 / bh as f32;

        let grid = resample_32x32(is_ink, w, b.min_x, b.min_y, b.max_x, b.max_y);
        let blur = make_blur_map(&grid);
        let cap_ink = grid.iter().map(|&v| v as i32).sum::<i32>().max(1);

        let captured = CapturedGlyph {
            grid,
            aspect,
            holes: b.holes,
        };

        let mut best_scores = [i32::MIN; 26];

        let score_template = |tmpl: &LearnedGlyph, bonus: i32, best_scores: &mut [i32; 26]| {
            let mut fwd = 0i32;
            for i in 0..1024 {
                if grid[i] == 1 {
                    fwd += tmpl.blur[i];
                }
            }
            let mut bwd = 0i32;
            for i in 0..1024 {
                if tmpl.grid[i] == 1 {
                    bwd += blur[i];
                }
            }

            let fwd_norm = (fwd * 500) / (cap_ink * 4);
            let bwd_norm = (bwd * 500) / (tmpl.ink_count * 4);
            let aspect_penalty = ((aspect - tmpl.aspect).abs() * 180.0) as i32;

            let hole_penalty = if b.holes == tmpl.holes {
                0
            } else if (b.holes as i32 - tmpl.holes as i32).abs() == 1 {
                75
            } else {
                150
            };

            let score = fwd_norm + bwd_norm + bonus - aspect_penalty - hole_penalty;
            let idx = (tmpl.ch as u8 - b'a') as usize;
            if score > best_scores[idx] {
                best_scores[idx] = score;
            }
        };

        for tmpl in &self.base_templates {
            score_template(tmpl, 0, &mut best_scores);
        }

        if let Ok(learned) = self.learned_templates.lock() {
            for tmpl in learned.iter() {
                score_template(tmpl, 140, &mut best_scores);
            }
        }

        let mut best_idx = 0usize;
        for i in 1..26 {
            if best_scores[i] > best_scores[best_idx] {
                best_idx = i;
            }
        }

        ((b'a' + best_idx as u8) as char, captured)
    }
}

enum ScanOutcome {
    Empty,
    Clipped,
    Detected(Vec<bool>, Vec<LetterBox>),
}

/// Ekstraksi siluet huruf dari kartu kotak putih:
/// 1. `card_bg`      : komponen piksel putih latar kartu.
/// 2. `outside_card` : area luar kartu (termasuk 4 sudut melengkung/rounded corners) yang terhubung ke padding luar.
/// 3. `inside_card`  : `!card_bg && !outside_card` -> 100% hanya bagian huruf (outline + isi + lubang tengah).
fn extract_tiled_letters(raw_buf: &[u8], w: usize, h: usize) -> ScanOutcome {
    let n_px = w * h;
    let mut is_white = vec![false; n_px];
    let mut is_dark = vec![false; n_px];

    for (i, px) in raw_buf.chunks_exact(4).enumerate() {
        let b = px[0] as i32;
        let g = px[1] as i32;
        let r = px[2] as i32;
        let luma = (r * 77 + g * 150 + b * 29) >> 8;
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        is_white[i] = luma >= 165 && (max_c - min_c) <= 60;
        is_dark[i] = luma < 115;
    }

    let mut visited = vec![false; n_px];
    let mut q = VecDeque::new();

    #[derive(Clone)]
    struct TileCandidate {
        min_x: i32,
        min_y: i32,
        max_x: i32,
        max_y: i32,
        glyph_box: LetterBox,
        glyph_pixels: Vec<usize>,
    }

    let mut tiles: Vec<TileCandidate> = Vec::new();
    let mut saw_clipped_card = false;

    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if !is_white[idx] || visited[idx] {
                continue;
            }
            visited[idx] = true;
            q.push_back((x, y));

            let mut min_x = x as i32;
            let mut min_y = y as i32;
            let mut max_x = x as i32;
            let mut max_y = y as i32;
            let mut pixels = Vec::new();

            while let Some((cx, cy)) = q.pop_front() {
                let cidx = cy * w + cx;
                pixels.push(cidx);
                min_x = min_x.min(cx as i32);
                min_y = min_y.min(cy as i32);
                max_x = max_x.max(cx as i32);
                max_y = max_y.max(cy as i32);

                for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = cx as isize + dx;
                    let ny = cy as isize + dy;
                    if nx >= 0 && nx < w as isize && ny >= 0 && ny < h as isize {
                        let nidx = ny as usize * w + nx as usize;
                        if is_white[nidx] && !visited[nidx] {
                            visited[nidx] = true;
                            q.push_back((nx as usize, ny as usize));
                        }
                    }
                }
            }

            let tw = max_x - min_x + 1;
            let th = max_y - min_y + 1;
            let aspect = tw as f32 / th.max(1) as f32;
            let box_area = (tw * th).max(1) as usize;

            if th < 26 || tw < 22 || pixels.len() * 100 < box_area * 38 {
                continue;
            }

            if min_x <= 0 || max_x >= w as i32 - 1 || !(0.58..=1.45).contains(&aspect) {
                if tw >= 30 && th >= 30 {
                    saw_clipped_card = true;
                }
                continue;
            }

            let x0 = min_x as usize;
            let y0 = min_y as usize;
            let lw = (tw + 2) as usize;
            let lh = (th + 2) as usize;

            let mut card_bg = vec![false; lw * lh];
            for &pidx in &pixels {
                let px = pidx % w;
                let py = pidx / w;
                card_bg[(py - y0 + 1) * lw + (px - x0 + 1)] = true;
            }

            let mut local_dark = vec![false; lw * lh];
            for ly in 1..lh - 1 {
                for lx in 1..lw - 1 {
                    let gidx = (y0 + ly - 1) * w + (x0 + lx - 1);
                    local_dark[ly * lw + lx] = is_dark[gidx];
                }
            }

            // 1. Flood-fill semua area di luar kartu (termasuk 4 rounded corners!) dari padding (0,0)
            let mut outside_card = vec![false; lw * lh];
            let mut lq = VecDeque::new();
            outside_card[0] = true;
            lq.push_back((0usize, 0usize));

            while let Some((cx, cy)) = lq.pop_front() {
                for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = cx as isize + dx;
                    let ny = cy as isize + dy;
                    if nx >= 0 && nx < lw as isize && ny >= 0 && ny < lh as isize {
                        let nlx = nx as usize;
                        let nly = ny as usize;
                        let lidx = nly * lw + nlx;
                        if !card_bg[lidx] && !outside_card[lidx] {
                            outside_card[lidx] = true;
                            lq.push_back((nlx, nly));
                        }
                    }
                }
            }

            // 2. Pisahkan outline luar, badan huruf putih, dan lubang tengah (O/D/B/A/P/R/Q)
            let mut outer_dark = vec![false; lw * lh];
            for ly in 1..lh - 1 {
                for lx in 1..lw - 1 {
                    let lidx = ly * lw + lx;
                    let inside_card = !card_bg[lidx] && !outside_card[lidx];
                    if inside_card && local_dark[lidx] {
                        let touches_bg = (-1isize..=1).any(|dy| {
                            (-1isize..=1).any(|dx| {
                                let nlx = (lx as isize + dx) as usize;
                                let nly = (ly as isize + dy) as usize;
                                card_bg[nly * lw + nlx]
                            })
                        });
                        if touches_bg {
                            outer_dark[lidx] = true;
                            lq.push_back((lx, ly));
                        }
                    }
                }
            }
            while let Some((cx, cy)) = lq.pop_front() {
                for dy in -1isize..=1 {
                    for dx in -1isize..=1 {
                        let nx = cx as isize + dx;
                        let ny = cy as isize + dy;
                        if nx >= 1 && nx < (lw - 1) as isize && ny >= 1 && ny < (lh - 1) as isize {
                            let nlx = nx as usize;
                            let nly = ny as usize;
                            let lidx = nly * lw + nlx;
                            let inside_card = !card_bg[lidx] && !outside_card[lidx];
                            if inside_card && local_dark[lidx] && !outer_dark[lidx] {
                                outer_dark[lidx] = true;
                                lq.push_back((nlx, nly));
                            }
                        }
                    }
                }
            }

            let mut letter_body_white = vec![false; lw * lh];
            for ly in 1..lh - 1 {
                for lx in 1..lw - 1 {
                    let lidx = ly * lw + lx;
                    let inside_card = !card_bg[lidx] && !outside_card[lidx];
                    if inside_card && !local_dark[lidx] {
                        let touches_outer = (-1isize..=1).any(|dy| {
                            (-1isize..=1).any(|dx| {
                                let nlx = (lx as isize + dx) as usize;
                                let nly = (ly as isize + dy) as usize;
                                outer_dark[nly * lw + nlx]
                            })
                        });
                        if touches_outer {
                            letter_body_white[lidx] = true;
                            lq.push_back((lx, ly));
                        }
                    }
                }
            }
            while let Some((cx, cy)) = lq.pop_front() {
                for (dx, dy) in [(-1isize, 0), (1, 0), (0, -1), (0, 1)] {
                    let nx = cx as isize + dx;
                    let ny = cy as isize + dy;
                    if nx >= 1 && nx < (lw - 1) as isize && ny >= 1 && ny < (lh - 1) as isize {
                        let nlx = nx as usize;
                        let nly = ny as usize;
                        let lidx = nly * lw + nlx;
                        let inside_card = !card_bg[lidx] && !outside_card[lidx];
                        if inside_card && !local_dark[lidx] && !letter_body_white[lidx] {
                            letter_body_white[lidx] = true;
                            lq.push_back((nlx, nly));
                        }
                    }
                }
            }

            let mut g_min_x = i32::MAX;
            let mut g_min_y = i32::MAX;
            let mut g_max_x = i32::MIN;
            let mut g_max_y = i32::MIN;
            let mut glyph_pixels = Vec::new();

            for ly in 1..lh - 1 {
                for lx in 1..lw - 1 {
                    let lidx = ly * lw + lx;
                    let inside_card = !card_bg[lidx] && !outside_card[lidx];
                    let is_enclosed_hole =
                        inside_card && !local_dark[lidx] && !letter_body_white[lidx];
                    if inside_card && !is_enclosed_hole {
                        let gx = (x0 + lx - 1) as i32;
                        let gy = (y0 + ly - 1) as i32;
                        g_min_x = g_min_x.min(gx);
                        g_min_y = g_min_y.min(gy);
                        g_max_x = g_max_x.max(gx);
                        g_max_y = g_max_y.max(gy);
                        glyph_pixels.push(gy as usize * w + gx as usize);
                    }
                }
            }

            if g_max_x >= g_min_x && g_max_y >= g_min_y {
                let gw = g_max_x - g_min_x + 1;
                let gh = g_max_y - g_min_y + 1;
                if gh * 3 >= th && gh <= (th * 95) / 100 && gw >= 6 && gw <= (tw * 95) / 100 {
                    tiles.push(TileCandidate {
                        min_x,
                        min_y,
                        max_x,
                        max_y,
                        glyph_box: LetterBox {
                            min_x: g_min_x,
                            min_y: g_min_y,
                            max_x: g_max_x,
                            max_y: g_max_y,
                            holes: 0,
                        },
                        glyph_pixels,
                    });
                }
            }
        }
    }

    if tiles.is_empty() {
        return if saw_clipped_card {
            ScanOutcome::Clipped
        } else {
            ScanOutcome::Empty
        };
    }

    tiles.sort_by_key(|t| t.min_x);

    let mut best_row: Vec<TileCandidate> = Vec::new();
    let mut best_th = 0i32;

    for anchor in &tiles {
        let ah = anchor.max_y - anchor.min_y + 1;
        let acy = (anchor.min_y + anchor.max_y) / 2;
        let row: Vec<TileCandidate> = tiles
            .iter()
            .filter(|t| {
                let th = t.max_y - t.min_y + 1;
                let cy = (t.min_y + t.max_y) / 2;
                (th - ah).abs() <= ah / 5 && (cy - acy).abs() <= ah / 5
            })
            .cloned()
            .collect();

        if (1..=4).contains(&row.len()) && ah > best_th {
            best_th = ah;
            best_row = row;
        }
    }

    if best_row.is_empty() {
        return ScanOutcome::Empty;
    }

    let mut solid_ink = vec![false; n_px];
    let mut boxes = Vec::with_capacity(best_row.len());
    for t in best_row {
        for idx in t.glyph_pixels {
            solid_ink[idx] = true;
        }
        boxes.push(t.glyph_box);
    }

    ScanOutcome::Detected(solid_ink, boxes)
}

enum ScanResult {
    Empty,
    Clipped,
    Detected(String, Vec<CapturedGlyph>),
}

struct FastScanner {
    raw_buf: Vec<u8>,
    last_hash: u64,
    last_result: Option<(String, Vec<CapturedGlyph>)>,
    matcher: GlyphMatcher,
}

impl FastScanner {
    unsafe fn new(learned_templates: Arc<Mutex<Vec<LearnedGlyph>>>) -> Self {
        Self {
            raw_buf: Vec::new(),
            last_hash: 0,
            last_result: None,
            matcher: GlyphMatcher::new(learned_templates),
        }
    }

    unsafe fn scan(&mut self, scan_hwnd: HWND) -> ScanResult {
        let mut rect = RECT::default();
        if GetWindowRect(scan_hwnd, &mut rect).is_err() {
            return match &self.last_result {
                Some((s, g)) => ScanResult::Detected(s.clone(), g.clone()),
                None => ScanResult::Empty,
            };
        }

        let cap_x = rect.left + 6;
        let cap_y = rect.top + 24;
        let cap_w = (rect.right - rect.left) - 12;
        let cap_h = (rect.bottom - rect.top) - 30;

        if cap_w <= 12 || cap_h <= 12 {
            return ScanResult::Empty;
        }

        let screen_dc = GetDC(HWND::default());
        let small_dc = CreateCompatibleDC(screen_dc);
        let small_bmp = CreateCompatibleBitmap(screen_dc, cap_w, cap_h);
        let old_small = SelectObject(small_dc, small_bmp);

        let _ = BitBlt(small_dc, 0, 0, cap_w, cap_h, screen_dc, cap_x, cap_y, SRCCOPY);

        let mut small_bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: cap_w,
                biHeight: -cap_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let n_px = (cap_w * cap_h) as usize;
        let raw_len = n_px * 4;
        if self.raw_buf.len() != raw_len {
            self.raw_buf.resize(raw_len, 0);
        }

        GetDIBits(
            small_dc,
            small_bmp,
            0,
            cap_h as u32,
            Some(self.raw_buf.as_mut_ptr() as *mut c_void),
            &mut small_bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(small_dc, old_small);
        let _ = DeleteObject(small_bmp);
        let _ = DeleteDC(small_dc);
        ReleaseDC(HWND::default(), screen_dc);

        let w = cap_w as usize;
        let h = cap_h as usize;

        let (is_ink, mut letters) = match extract_tiled_letters(&self.raw_buf, w, h) {
            ScanOutcome::Empty => {
                self.last_hash = 0;
                self.last_result = None;
                return ScanResult::Empty;
            }
            ScanOutcome::Clipped => {
                self.last_hash = 0;
                self.last_result = None;
                return ScanResult::Clipped;
            }
            ScanOutcome::Detected(ink, boxes) => (ink, boxes),
        };

        let mut hash: u64 = 0xcbf29ce484222325;
        for lb in &letters {
            for y in lb.min_y..=lb.max_y {
                for x in lb.min_x..=lb.max_x {
                    let idx = y as usize * w + x as usize;
                    if is_ink[idx] {
                        hash ^= (idx as u64).wrapping_mul(0x9e3779b97f4a7c15);
                    }
                }
            }
        }

        if hash == self.last_hash {
            return match &self.last_result {
                Some((s, g)) => ScanResult::Detected(s.clone(), g.clone()),
                None => ScanResult::Empty,
            };
        }
        self.last_hash = hash;

        for lb in &mut letters {
            lb.holes = compute_holes(&is_ink, w, h, *lb);
        }

        let mut recognized = String::with_capacity(letters.len());
        let mut captured_list = Vec::with_capacity(letters.len());

        for lb in &letters {
            let (ch, cap) = self.matcher.classify(&is_ink, w, *lb);
            recognized.push(ch);
            captured_list.push(cap);
        }

        if recognized.is_empty() {
            self.last_result = None;
            ScanResult::Empty
        } else {
            self.last_result = Some((recognized.clone(), captured_list.clone()));
            ScanResult::Detected(recognized, captured_list)
        }
    }
}

unsafe fn draw_card(
    hdc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
    fill: COLORREF,
    border: COLORREF,
) {
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_SOLID, 1, border);
    let old_brush = SelectObject(hdc, brush);
    let old_pen = SelectObject(hdc, pen);

    let _ = RoundRect(hdc, x, y, x + w, y + h, radius, radius);

    SelectObject(hdc, old_brush);
    SelectObject(hdc, old_pen);
    let _ = DeleteObject(brush);
    let _ = DeleteObject(pen);
}

unsafe fn draw_text(hdc: HDC, x: i32, y: i32, text: &str, color: COLORREF) {
    SetTextColor(hdc, color);
    let wide: Vec<u16> = text.encode_utf16().collect();
    let _ = TextOutW(hdc, x, y, &wide);
}

unsafe fn render_main_ui(hdc: HDC) {
    let bg = CreateSolidBrush(rgb(17, 19, 24));
    let full = RECT {
        left: 0,
        top: 0,
        right: WIN_W,
        bottom: WIN_H,
    };
    FillRect(hdc, &full, bg);
    let _ = DeleteObject(bg);

    SetBkMode(hdc, TRANSPARENT);

    let font_title = CreateFontW(14, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
    let font_input = CreateFontW(19, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
    let font_item = CreateFontW(16, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
    let font_muted = CreateFontW(12, 0, 0, 0, 500, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));

    STATE.with(|s| {
        let borrow = s.borrow();
        let Some(state) = borrow.as_ref() else {
            return;
        };

        SelectObject(hdc, font_title);
        draw_text(hdc, 18, 15, "LAST CHOICE", rgb(148, 163, 184));

        SelectObject(hdc, font_muted);
        let session_lbl = format!("Sesi #{} • {} pola", state.engine.session_id, state.learned_count);
        draw_text(hdc, 108, 16, &session_lbl, rgb(56, 189, 248));

        let is_auto = state.auto_enabled.load(Ordering::Relaxed);
        let (pill_fill, pill_border, pill_text, pill_col) = if is_auto {
            (rgb(18, 46, 40), rgb(45, 160, 125), "AUTO: ON", rgb(110, 242, 190))
        } else {
            (rgb(30, 34, 43), rgb(55, 62, 78), "AUTO: OFF", rgb(148, 163, 184))
        };
        draw_card(hdc, WIN_W - 124, 11, 74, 22, 8, pill_fill, pill_border);
        draw_text(hdc, WIN_W - 114, 15, pill_text, pill_col);

        draw_text(hdc, WIN_W - 28, 14, "×", rgb(148, 163, 184));

        let box_border = if state.input.is_empty() {
            rgb(38, 43, 54)
        } else {
            rgb(56, 189, 248)
        };
        draw_card(hdc, 16, 44, WIN_W - 32, 42, 12, rgb(24, 27, 34), box_border);

        SelectObject(hdc, font_input);
        if state.input.is_empty() {
            draw_text(hdc, 28, 55, "Menunggu kartu huruf...", rgb(90, 100, 118));
        } else {
            let display = format!("Hint: {}", state.input.to_ascii_uppercase());
            draw_text(hdc, 28, 55, &display, rgb(248, 250, 252));
        }

        SelectObject(hdc, font_muted);
        let status_lbl = if !state.matches.is_empty() {
            format!("{} opsi", state.matches.len())
        } else {
            format!("{} hangus", state.engine.used_in_session.len())
        };
        draw_text(hdc, WIN_W - 84, 58, &status_lbl, rgb(100, 116, 139));

        if state.matches.is_empty() {
            SelectObject(hdc, font_muted);
            let status_text = if state.input.is_empty() {
                state.ocr_status.lock().unwrap().clone()
            } else {
                format!(
                    "Tidak ada kata tersedia untuk '{}'",
                    state.input.to_ascii_uppercase()
                )
            };
            draw_text(hdc, 18, 106, &status_text, rgb(100, 116, 139));
            draw_text(
                hdc,
                18,
                126,
                "Jika huruf keliru: Backspace + ketik huruf benar (auto-learn)",
                rgb(82, 91, 108),
            );
        } else {
            let total = state.matches.len();
            let has_scroll = total > VISIBLE_ROWS;
            let card_w = if has_scroll { WIN_W - 42 } else { WIN_W - 32 };

            for (vis_idx, word) in state
                .matches
                .iter()
                .skip(state.scroll_offset)
                .take(VISIBLE_ROWS)
                .enumerate()
            {
                let actual_idx = state.scroll_offset + vis_idx;
                let y = 96 + (vis_idx as i32 * 38);
                let is_top = vis_idx == 0;

                let (card_fill, card_border, text_col) = if is_top {
                    (rgb(20, 42, 38), rgb(45, 160, 125), rgb(110, 242, 190))
                } else {
                    (rgb(23, 26, 33), rgb(35, 39, 49), rgb(226, 232, 240))
                };

                draw_card(hdc, 16, y, card_w, 33, 9, card_fill, card_border);

                SelectObject(hdc, font_item);
                draw_text(
                    hdc,
                    28,
                    y + 8,
                    &format!("{}. {}", actual_idx + 1, word),
                    text_col,
                );

                if let Some(last_ch) = word.chars().last() {
                    SelectObject(hdc, font_muted);
                    let is_ses = word.to_ascii_lowercase().ends_with("ses");
                    let badge = if is_ses {
                        "→ SES".to_string()
                    } else {
                        format!("→ {}", last_ch.to_ascii_uppercase())
                    };
                    let badge_col = if is_top || is_ses {
                        rgb(110, 242, 190)
                    } else {
                        rgb(120, 132, 150)
                    };
                    let badge_offset = if is_ses { 48 } else { 38 };
                    draw_text(hdc, 16 + card_w - badge_offset, y + 10, &badge, badge_col);
                }
            }

            if has_scroll {
                let track_x = WIN_W - 18;
                let track_y = 96;
                let track_h = (VISIBLE_ROWS as i32 * 38) - 5;
                draw_card(
                    hdc,
                    track_x,
                    track_y,
                    4,
                    track_h,
                    2,
                    rgb(26, 30, 38),
                    rgb(26, 30, 38),
                );

                let thumb_h = ((track_h * VISIBLE_ROWS as i32) / total as i32).max(24);
                let max_offset = (total - VISIBLE_ROWS).max(1) as i32;
                let thumb_y =
                    track_y + ((track_h - thumb_h) * state.scroll_offset as i32) / max_offset;
                draw_card(
                    hdc,
                    track_x,
                    thumb_y,
                    4,
                    thumb_h,
                    2,
                    rgb(56, 189, 248),
                    rgb(56, 189, 248),
                );
            }
        }

        SelectObject(hdc, font_muted);
        draw_text(
            hdc,
            18,
            WIN_H - 24,
            "Scroll: Geser • Klik/1-0: Ketik • Spasi: Reset Sesi",
            rgb(82, 91, 108),
        );
    });

    SelectObject(hdc, GetStockObject(NULL_BRUSH));
    let _ = DeleteObject(font_title);
    let _ = DeleteObject(font_input);
    let _ = DeleteObject(font_item);
    let _ = DeleteObject(font_muted);
}

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let hit = DefWindowProcW(hwnd, msg, wparam, lparam);
            if hit == LRESULT(1) {
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                if pt.y < 40 && pt.x < WIN_W - 130 {
                    return LRESULT(HTCAPTION as isize);
                }
            }
            hit
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let step: isize = if delta > 0 { -2 } else { 2 };
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    state.scroll_by(step);
                }
            });
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

            if y < 40 && x >= WIN_W - 42 {
                PostQuitMessage(0);
                return LRESULT(0);
            }

            if (10..=36).contains(&y) && (WIN_W - 126..=WIN_W - 48).contains(&x) {
                STATE.with(|s| {
                    if let Some(state) = s.borrow_mut().as_mut() {
                        let cur = state.auto_enabled.load(Ordering::Relaxed);
                        state.auto_enabled.store(!cur, Ordering::Relaxed);
                    }
                });
                let _ = InvalidateRect(hwnd, None, false);
                return LRESULT(0);
            }

            if y >= 96 {
                let vis_idx = ((y - 96) / 38) as usize;
                if vis_idx < VISIBLE_ROWS {
                    STATE.with(|s| {
                        if let Some(state) = s.borrow_mut().as_mut() {
                            let target = state.scroll_offset + vis_idx;
                            state.select_index(target);
                        }
                    });
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 == 1 {
                STATE.with(|s| {
                    if let Some(state) = s.borrow_mut().as_mut() {
                        let cur = state.auto_enabled.load(Ordering::Relaxed);
                        state.auto_enabled.store(!cur, Ordering::Relaxed);
                    }
                });
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_OCR_UPDATE => {
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    let detected = state.latest_ocr.lock().unwrap().clone();
                    let glyphs = state.latest_glyphs.lock().unwrap().clone();

                    if detected.is_empty() {
                        if !state.last_applied_ocr.is_empty() {
                            state.last_applied_ocr.clear();
                            state.active_frame_glyphs.clear();
                            state.input.clear();
                            state.matches.clear();
                            state.scroll_offset = 0;
                        }
                    } else if detected != state.last_applied_ocr {
                        let manual_suffix = state
                            .input
                            .split_once('.')
                            .and_then(|(p, suf)| {
                                if p.eq_ignore_ascii_case(&detected) {
                                    Some(suf.to_string())
                                } else {
                                    None
                                }
                            });

                        state.last_applied_ocr = detected.clone();
                        state.active_frame_glyphs = glyphs;
                        state.input = match manual_suffix {
                            Some(suf) => format!("{}.{}", detected, suf),
                            None => detected,
                        };
                        state.matches = state.engine.search(&state.input, 250);
                        state.scroll_offset = 0;
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                }
            });
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    if vk == VK_BACK.0 {
                        state.input.pop();
                        state.matches = state.engine.search(&state.input, 250);
                        state.scroll_offset = 0;
                        let _ = InvalidateRect(hwnd, None, false);
                    } else if vk == VK_RETURN.0 {
                        let target = state.scroll_offset;
                        state.select_index(target);
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_CHAR => {
            let ch = char::from_u32(wparam.0 as u32).unwrap_or('\0');
            STATE.with(|s| {
                if let Some(state) = s.borrow_mut().as_mut() {
                    if ch == ' ' {
                        state.reset_session();
                        let _ = InvalidateRect(hwnd, None, false);
                    } else if ('1'..='9').contains(&ch) {
                        let vis_idx = (ch as u8 - b'1') as usize;
                        let target = state.scroll_offset + vis_idx;
                        state.select_index(target);
                        let _ = InvalidateRect(hwnd, None, false);
                    } else if ch == '0' {
                        let target = state.scroll_offset + 9;
                        state.select_index(target);
                        let _ = InvalidateRect(hwnd, None, false);
                    } else if ch.is_ascii_alphabetic() || ch == '.' {
                        state.input.push(ch);
                        state.update_query();
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);

            let mem_dc = CreateCompatibleDC(hdc);
            let mem_bmp = CreateCompatibleBitmap(hdc, WIN_W, WIN_H);
            let old_bmp = SelectObject(mem_dc, mem_bmp);

            render_main_ui(mem_dc);
            let _ = BitBlt(hdc, 0, 0, WIN_W, WIN_H, mem_dc, 0, 0, SRCCOPY);

            SelectObject(mem_dc, old_bmp);
            let _ = DeleteObject(mem_bmp);
            let _ = DeleteDC(mem_dc);

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn scan_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = ScreenToClient(hwnd, &mut pt);

            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right;
            let h = rc.bottom;

            let left = pt.x <= 8;
            let right = pt.x >= w - 8;
            let top = pt.y <= 6;
            let bottom = pt.y >= h - 8;

            if top && left {
                return LRESULT(HTTOPLEFT as isize);
            }
            if top && right {
                return LRESULT(HTTOPRIGHT as isize);
            }
            if bottom && left {
                return LRESULT(HTBOTTOMLEFT as isize);
            }
            if bottom && right || (pt.x >= w - 18 && pt.y >= h - 18) {
                return LRESULT(HTBOTTOMRIGHT as isize);
            }
            if left {
                return LRESULT(HTLEFT as isize);
            }
            if right {
                return LRESULT(HTRIGHT as isize);
            }
            if top {
                return LRESULT(HTTOP as isize);
            }
            if bottom {
                return LRESULT(HTBOTTOM as isize);
            }
            if pt.y <= 22 {
                return LRESULT(HTCAPTION as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZE => {
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);

            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let w = rc.right;
            let h = rc.bottom;

            let key_brush = CreateSolidBrush(rgb(1, 2, 3));
            FillRect(hdc, &rc, key_brush);
            let _ = DeleteObject(key_brush);

            let border_pen = CreatePen(PS_SOLID, 2, rgb(56, 189, 248));
            let old_pen = SelectObject(hdc, border_pen);
            let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
            let _ = RoundRect(hdc, 1, 1, w - 1, h - 1, 8, 8);

            let _ = MoveToEx(hdc, w - 14, h - 4, None);
            let _ = LineTo(hdc, w - 4, h - 14);
            let _ = MoveToEx(hdc, w - 9, h - 4, None);
            let _ = LineTo(hdc, w - 4, h - 9);

            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(border_pen);

            let bar_brush = CreateSolidBrush(rgb(20, 28, 40));
            let bar_rect = RECT {
                left: 2,
                top: 2,
                right: w - 2,
                bottom: 22,
            };
            FillRect(hdc, &bar_rect, bar_brush);
            let _ = DeleteObject(bar_brush);

            SetBkMode(hdc, TRANSPARENT);
            let font = CreateFontW(13, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
            let old_font = SelectObject(hdc, font);
            draw_text(hdc, 10, 4, "✥ BIDIK HURUF ROBLOX", rgb(56, 189, 248));
            SelectObject(hdc, old_font);
            let _ = DeleteObject(font);

            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let auto_enabled = Arc::new(AtomicBool::new(true));
        let latest_ocr = Arc::new(Mutex::new(String::new()));
        let latest_glyphs = Arc::new(Mutex::new(Vec::new()));
        let learned_templates = Arc::new(Mutex::new(load_learned_glyphs()));
        let ocr_status = Arc::new(Mutex::new("Pemindai Template Aktif • Siap".to_string()));

        STATE.with(|s| {
            *s.borrow_mut() = Some(AppState::new(
                auto_enabled.clone(),
                latest_ocr.clone(),
                latest_glyphs.clone(),
                learned_templates.clone(),
                ocr_status.clone(),
            ));
        });

        let instance = GetModuleHandleW(None).unwrap();

        let main_class = w!("LastChoiceMainWindow");
        let wc_main = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(main_wndproc),
            hInstance: instance.into(),
            lpszClassName: main_class,
            ..zeroed()
        };
        RegisterClassW(&wc_main);

        let main_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED,
            main_class,
            w!("Last Choice"),
            WS_POPUP | WS_VISIBLE,
            40,
            40,
            WIN_W,
            WIN_H,
            HWND::default(),
            None,
            instance,
            None,
        )
        .unwrap();

        let _ = SetLayeredWindowAttributes(main_hwnd, COLORREF(0), 242, LWA_ALPHA);

        let corner_pref: u32 = 2;
        let _ = DwmSetWindowAttribute(
            main_hwnd,
            DWMWINDOWATTRIBUTE(33),
            &corner_pref as *const _ as *const c_void,
            size_of::<u32>() as u32,
        );
        let border_col = rgb(48, 54, 68);
        let _ = DwmSetWindowAttribute(
            main_hwnd,
            DWMWINDOWATTRIBUTE(34),
            &border_col as *const _ as *const c_void,
            size_of::<COLORREF>() as u32,
        );

        let scan_class = w!("LastChoiceScanBox");
        let wc_scan = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(scan_wndproc),
            hInstance: instance.into(),
            lpszClassName: scan_class,
            ..zeroed()
        };
        RegisterClassW(&wc_scan);

        let scan_hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_NOACTIVATE,
            scan_class,
            w!("Bidik Huruf"),
            WS_POPUP | WS_VISIBLE,
            380,
            180,
            SCAN_W,
            SCAN_H,
            HWND::default(),
            None,
            instance,
            None,
        )
        .unwrap();

        let _ = SetLayeredWindowAttributes(scan_hwnd, rgb(1, 2, 3), 0, LWA_COLORKEY);
        let _ = RegisterHotKey(main_hwnd, 1, HOT_KEY_MODIFIERS(0), VK_F2.0 as u32);

        let _ = ShowWindow(main_hwnd, SW_SHOW);
        let _ = ShowWindow(scan_hwnd, SW_SHOW);

        let main_hwnd_raw = main_hwnd.0 as isize;
        let scan_hwnd_raw = scan_hwnd.0 as isize;

        thread::spawn(move || {
            let target_main = HWND(main_hwnd_raw as *mut c_void);
            let target_scan = HWND(scan_hwnd_raw as *mut c_void);

            let mut scanner = FastScanner::new(learned_templates);
            let mut empty_streak: u8 = 0;

            loop {
                if auto_enabled.load(Ordering::Relaxed) {
                    match scanner.scan(target_scan) {
                        ScanResult::Empty => {
                            empty_streak = empty_streak.saturating_add(1);
                            if empty_streak >= 3 {
                                *ocr_status.lock().unwrap() =
                                    "Pemindai Template Aktif • Mencari kartu...".to_string();
                                let mut guard = latest_ocr.lock().unwrap();
                                if !guard.is_empty() {
                                    guard.clear();
                                    latest_glyphs.lock().unwrap().clear();
                                }
                                let _ =
                                    PostMessageW(target_main, WM_OCR_UPDATE, WPARAM(0), LPARAM(0));
                            }
                        }
                        ScanResult::Clipped => {
                            *ocr_status.lock().unwrap() =
                                "Kartu terpotong tepi kotak biru — perbesar kotak bidik"
                                    .to_string();
                            let _ = PostMessageW(target_main, WM_OCR_UPDATE, WPARAM(0), LPARAM(0));
                        }
                        ScanResult::Detected(current, glyphs) => {
                            empty_streak = 0;
                            *ocr_status.lock().unwrap() =
                                format!("Terdeteksi: {}", current.to_ascii_uppercase());
                            let mut guard = latest_ocr.lock().unwrap();
                            if *guard != current {
                                *guard = current;
                                *latest_glyphs.lock().unwrap() = glyphs;
                            }
                            let _ = PostMessageW(target_main, WM_OCR_UPDATE, WPARAM(0), LPARAM(0));
                        }
                    }
                }
                thread::sleep(Duration::from_millis(30));
            }
        });

        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}