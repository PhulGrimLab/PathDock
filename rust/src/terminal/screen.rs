//! 터미널 화면 버퍼(셀 격자 + 스크롤백 + 대체 화면). 잠금은 소유자(Mutex)가 맡는다.
use std::collections::VecDeque;

pub const BOLD: u8 = 1;
pub const UNDERLINE: u8 = 2;
pub const INVERSE: u8 = 4;
pub const WIDE_TRAIL: u8 = 8;
pub const ITALIC: u8 = 16;
const MAX_SCROLLBACK: usize = 2000;
const TAB_WIDTH: usize = 8;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Cell {
    /// 0은 빈 칸.
    pub ch: u32,
    /// 0은 기본색, 그 밖에는 0xFFRRGGBB.
    pub fg: u32,
    pub bg: u32,
    pub attr: u8,
}

pub type Row = Vec<Cell>;

/// 글자가 차지하는 칸 수.
pub fn char_width(cp: u32) -> usize {
    match cp {
        0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F => 0,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE6F
        | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

fn new_screen(cols: usize, rows: usize) -> Vec<Row> {
    vec![vec![Cell::default(); cols]; rows]
}

pub struct Screen {
    screen: Vec<Row>,
    saved_main: Option<Vec<Row>>,
    scrollback: VecDeque<Row>,
    top: usize,
    bottom: usize,
    saved: (usize, usize),
    main_saved: (usize, usize),
    pub cols: usize,
    pub rows: usize,
    /// 줄 끝에 막 쓴 뒤에는 cols와 같을 수 있다.
    pub cursor_x: usize,
    pub cursor_y: usize,
    pub cursor_visible: bool,
    /// 내용이 바뀔 때마다 증가.
    pub version: u64,
    /// 화면 위로 밀려난 줄의 누적 수(선택 영역 따라가기).
    pub scrolled_lines: u64,
    pub cur_fg: u32,
    pub cur_bg: u32,
    pub cur_attr: u8,
}

impl Screen {
    pub fn new(cols: usize, rows: usize) -> Self {
        let (cols, rows) = (cols.max(1), rows.max(1));
        Self {
            screen: new_screen(cols, rows),
            saved_main: None,
            scrollback: VecDeque::new(),
            top: 0,
            bottom: rows - 1,
            saved: (0, 0),
            main_saved: (0, 0),
            cols,
            rows,
            cursor_x: 0,
            cursor_y: 0,
            cursor_visible: true,
            version: 0,
            scrolled_lines: 0,
            cur_fg: 0,
            cur_bg: 0,
            cur_attr: 0,
        }
    }

    fn touch(&mut self) {
        self.version += 1;
    }

    pub fn is_alternate(&self) -> bool {
        self.saved_main.is_some()
    }

    pub fn scrollback_len(&self) -> usize {
        self.scrollback.len()
    }

    fn blank(&self) -> Cell {
        Cell { bg: self.cur_bg, ..Cell::default() }
    }

    fn blank_row(&self) -> Row {
        vec![self.blank(); self.cols]
    }

    fn clamped_x(&self) -> usize {
        self.cursor_x.min(self.cols - 1)
    }

    pub fn put(&mut self, cp: u32) {
        let w = char_width(cp);
        if w == 0 {
            return; // 결합 문자는 격자 모델에 담지 못한다.
        }
        if self.cursor_x + w > self.cols {
            self.carriage_return();
            self.line_feed();
        }
        let (x, y) = (self.clamped_x(), self.cursor_y);
        let cell = Cell { ch: cp, fg: self.cur_fg, bg: self.cur_bg, attr: self.cur_attr };
        self.screen[y][x] = cell;
        if w == 2 && x + 1 < self.cols {
            self.screen[y][x + 1] = Cell { ch: 0, attr: self.cur_attr | WIDE_TRAIL, ..cell };
        }
        self.cursor_x += w;
        self.touch();
    }

    pub fn carriage_return(&mut self) {
        self.cursor_x = 0;
        self.touch();
    }

    pub fn backspace(&mut self) {
        if self.cursor_x > 0 {
            self.cursor_x = self.cursor_x.min(self.cols) - 1;
        }
        self.touch();
    }

    pub fn tab(&mut self) {
        self.cursor_x = ((self.cursor_x / TAB_WIDTH + 1) * TAB_WIDTH).min(self.cols - 1);
        self.touch();
    }

    pub fn line_feed(&mut self) {
        if self.cursor_y == self.bottom {
            self.scroll_up(1);
        } else if self.cursor_y + 1 < self.rows {
            self.cursor_y += 1;
        }
        self.touch();
    }

    pub fn reverse_index(&mut self) {
        if self.cursor_y == self.top {
            self.scroll_down(1);
        } else {
            self.cursor_y = self.cursor_y.saturating_sub(1);
        }
        self.touch();
    }

    fn push_scrollback(&mut self, row: Row) {
        self.scrollback.push_back(row);
        self.scrolled_lines += 1;
        if self.scrollback.len() > MAX_SCROLLBACK {
            self.scrollback.pop_front();
        }
    }

    pub fn scroll_up(&mut self, n: usize) {
        // 영역 높이 이상 밀어도 결과는 같다: 긴 반복으로 잠금을 오래 잡지 않는다.
        for _ in 0..n.min(self.bottom - self.top + 1) {
            let blank = self.blank_row();
            self.screen[self.top..=self.bottom].rotate_left(1);
            let removed = std::mem::replace(&mut self.screen[self.bottom], blank);
            if self.top == 0 && self.bottom == self.rows - 1 && !self.is_alternate() {
                self.push_scrollback(removed);
            }
        }
        self.touch();
    }

    pub fn scroll_down(&mut self, n: usize) {
        for _ in 0..n.min(self.bottom - self.top + 1) {
            self.screen[self.top..=self.bottom].rotate_right(1);
            self.screen[self.top] = self.blank_row();
        }
        self.touch();
    }

    pub fn set_scroll_region(&mut self, top: usize, bottom: usize) {
        (self.top, self.bottom) = if bottom < self.rows && top < bottom { (top, bottom) } else { (0, self.rows - 1) };
        self.cursor_x = 0;
        self.cursor_y = 0;
        self.touch();
    }

    pub fn move_to(&mut self, x: isize, y: isize) {
        self.cursor_x = x.clamp(0, self.cols as isize - 1) as usize;
        self.cursor_y = y.clamp(0, self.rows as isize - 1) as usize;
        self.touch();
    }

    pub fn move_by(&mut self, dx: isize, dy: isize) {
        self.move_to(self.clamped_x() as isize + dx, self.cursor_y as isize + dy);
    }

    pub fn save_cursor(&mut self) {
        self.saved = (self.cursor_x, self.cursor_y);
    }

    pub fn restore_cursor(&mut self) {
        self.move_to(self.saved.0 as isize, self.saved.1 as isize);
    }

    fn clear_range(&mut self, row: usize, from: usize, to: usize) {
        let blank = self.blank();
        let to = to.min(self.cols);
        if from < to {
            self.screen[row][from..to].fill(blank);
        }
    }

    pub fn erase_display(&mut self, mode: u32) {
        let (x, cy) = (self.clamped_x(), self.cursor_y);
        match mode {
            0 => {
                self.clear_range(cy, x, self.cols);
                (cy + 1..self.rows).for_each(|y| self.clear_range(y, 0, self.cols));
            }
            1 => {
                (0..cy).for_each(|y| self.clear_range(y, 0, self.cols));
                self.clear_range(cy, 0, x + 1);
            }
            _ => {
                (0..self.rows).for_each(|y| self.clear_range(y, 0, self.cols));
                if mode == 3 {
                    self.scrolled_lines += self.scrollback.len() as u64;
                    self.scrollback.clear();
                }
            }
        }
        self.touch();
    }

    pub fn erase_line(&mut self, mode: u32) {
        let (x, y) = (self.clamped_x(), self.cursor_y);
        match mode {
            0 => self.clear_range(y, x, self.cols),
            1 => self.clear_range(y, 0, x + 1),
            _ => self.clear_range(y, 0, self.cols),
        }
        self.touch();
    }

    pub fn erase_chars(&mut self, n: usize) {
        let x = self.clamped_x();
        self.clear_range(self.cursor_y, x, x + n);
        self.touch();
    }

    pub fn insert_chars(&mut self, n: usize) {
        let (x, y) = (self.clamped_x(), self.cursor_y);
        let n = n.min(self.cols - x);
        self.screen[y][x..].rotate_right(n);
        self.clear_range(y, x, x + n);
        self.touch();
    }

    pub fn delete_chars(&mut self, n: usize) {
        let (x, y) = (self.clamped_x(), self.cursor_y);
        let n = n.min(self.cols - x);
        self.screen[y][x..].rotate_left(n);
        self.clear_range(y, self.cols - n, self.cols);
        self.touch();
    }

    pub fn insert_lines(&mut self, n: usize) {
        let y = self.cursor_y;
        if y < self.top || y > self.bottom {
            return;
        }
        let n = n.min(self.bottom - y + 1);
        self.screen[y..=self.bottom].rotate_right(n);
        for i in y..y + n {
            self.screen[i] = self.blank_row();
        }
        self.touch();
    }

    pub fn delete_lines(&mut self, n: usize) {
        let y = self.cursor_y;
        if y < self.top || y > self.bottom {
            return;
        }
        let n = n.min(self.bottom - y + 1);
        self.screen[y..=self.bottom].rotate_left(n);
        for i in self.bottom + 1 - n..=self.bottom {
            self.screen[i] = self.blank_row();
        }
        self.touch();
    }

    pub fn set_alternate(&mut self, on: bool) {
        if on == self.is_alternate() {
            return;
        }
        if on {
            self.main_saved = (self.cursor_x, self.cursor_y);
            self.saved_main = Some(std::mem::replace(&mut self.screen, new_screen(self.cols, self.rows)));
        } else if let Some(main) = self.saved_main.take() {
            self.screen = main;
            // 대체 화면에 있는 동안 크기가 바뀌었을 수 있다.
            self.cursor_x = self.main_saved.0.min(self.cols - 1);
            self.cursor_y = self.main_saved.1.min(self.rows - 1);
        }
        self.top = 0;
        self.bottom = self.rows - 1;
        self.touch();
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(1), rows.max(1));
        if cols == self.cols && rows == self.rows {
            return;
        }
        // 줄 수가 줄어 커서가 밖으로 나가면 윗줄을 스크롤백으로 올린다(주 화면만).
        if !self.is_alternate() {
            while self.cursor_y >= rows {
                let row = self.screen.remove(0);
                self.push_scrollback(row);
                self.cursor_y -= 1;
            }
        }
        let fit = |screen: &mut Vec<Row>| {
            screen.resize(rows, Vec::new());
            screen.iter_mut().for_each(|r| r.resize(cols, Cell::default()));
        };
        fit(&mut self.screen);
        if let Some(main) = &mut self.saved_main {
            fit(main);
        }
        self.cols = cols;
        self.rows = rows;
        self.top = 0;
        self.bottom = rows - 1;
        self.cursor_x = self.cursor_x.min(cols - 1);
        self.cursor_y = self.cursor_y.min(rows - 1);
        self.touch();
    }

    /// 0 이상은 화면 줄, 음수는 스크롤백(-1이 가장 최근).
    pub fn line(&self, index: isize) -> &[Cell] {
        if index >= 0 {
            return &self.screen[(index as usize).min(self.rows - 1)];
        }
        match self.scrollback.len().checked_sub(index.unsigned_abs()) {
            Some(i) => &self.scrollback[i],
            None => &self.screen[0],
        }
    }

    pub fn visible_text(&self) -> String {
        let lines: Vec<String> = self.screen.iter().map(|r| row_text(r).trim_end().to_string()).collect();
        lines.join("\n").trim_end_matches('\n').to_string()
    }

    pub fn all_text(&self) -> String {
        let lines: Vec<String> =
            self.scrollback.iter().chain(&self.screen).map(|r| row_text(r).trim_end().to_string()).collect();
        lines.join("\n").trim_end_matches('\n').to_string()
    }
}

pub fn row_text(cells: &[Cell]) -> String {
    cells
        .iter()
        .filter(|c| c.attr & WIDE_TRAIL == 0)
        .map(|c| if c.ch == 0 { ' ' } else { char::from_u32(c.ch).unwrap_or(' ') })
        .collect()
}
