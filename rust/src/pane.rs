//! 탐색 창 하나의 상태(목록, 이력, 선택, 정렬, 필터)와 그에 관한 계산.
use pathdock::explorer::{self, FileItem, FolderStats, History, SortKey};
use pathdock::{loc, paths};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

pub struct Row {
    pub item: FileItem,
    pub stats: Option<FolderStats>,
    /// 오래된 값을 보여 주며 다시 계산 중.
    pub stale: bool,
}

impl Row {
    pub fn size_value(&self) -> Option<u64> {
        if self.item.is_dir { self.stats.map(|s| s.total_size) } else { Some(self.item.size) }
    }

    pub fn size_text(&self) -> String {
        if !self.item.is_dir {
            return explorer::format_size(self.item.size);
        }
        let Some(s) = self.stats else { return loc::t("계산 중…", "Calculating…").into() };
        let mut text = if s.total_size >= explorer::SIZE_LIMIT {
            loc::t("5 GB 이상", "5 GB or more").to_string()
        } else {
            explorer::format_size(s.total_size) + if s.incomplete { "+" } else { "" }
        };
        if self.stale {
            text += loc::t(" (갱신 중)", " (updating)");
        }
        text
    }

    pub fn count_text(&self) -> String {
        let Some(s) = self.stats.filter(|_| self.item.is_dir) else { return String::new() };
        let over = s.total_size >= explorer::SIZE_LIMIT;
        if loc::is_korean() {
            format!(
                "파일 {} · 폴더 {}",
                explorer::count_part(s.files, over, "", ""),
                explorer::count_part(s.folders, over, "", "")
            )
        } else {
            format!(
                "{} · {}",
                explorer::count_part(s.files, over, "file", "files"),
                explorer::count_part(s.folders, over, "folder", "folders")
            )
        }
    }
}

/// 왼쪽에 보여 주는 상위 폴더 한 단계.
pub struct Ancestor {
    pub path: String,
    pub dirs: Vec<FileItem>,
    /// 현재 경로로 이어지는 하위 폴더 이름.
    pub child: String,
}

#[derive(Clone, Copy)]
pub struct ImageView {
    /// None이면 창에 맞춤.
    pub zoom: Option<f32>,
    /// 화면 중심에 오는 이미지 좌표(원본 픽셀).
    pub center: (f32, f32),
}

impl Default for ImageView {
    fn default() -> Self {
        Self { zoom: None, center: (0.5, 0.5) }
    }
}

#[derive(Default)]
pub struct Pane {
    pub history: History,
    /// 주소창 내용.
    pub path_text: String,
    pub rows: Vec<Row>,
    /// 화면에 보이는 순서(rows의 인덱스).
    pub view: Vec<usize>,
    pub selected: BTreeSet<String>,
    /// 키보드 이동의 기준(view 인덱스).
    pub cursor: usize,
    pub anchor: usize,
    pub scroll_to_cursor: bool,
    pub ancestors: Vec<Ancestor>,
    /// 늦게 도착한 결과를 버리기 위한 번호.
    pub generation: u64,
    pub loading: bool,
    pub loaded_once: bool,
    pub cancel: Arc<AtomicBool>,
    pub sort: Option<(SortKey, bool)>,
    pub filter: String,
    pub focus_filter: bool,
    pub image_mode: bool,
    pub image_selected: usize,
    pub image_view: ImageView,
    pub copied_at: Option<Instant>,
}

impl Pane {
    pub fn path(&self) -> &str {
        self.history.current().unwrap_or("")
    }

    /// 진행 중인 크기 계산을 버리고 새 취소 신호를 만든다.
    pub fn restart_jobs(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
    }

    pub fn set_listing(&mut self, rows: Vec<Row>, same_folder: bool) {
        let marks = self.marks(); // 행을 바꾸기 전에 이름을 기억한다.
        self.rows = rows;
        if same_folder {
            let names: BTreeSet<&str> = self.rows.iter().map(|r| r.item.name.as_str()).collect();
            self.selected.retain(|n| names.contains(n.as_str()));
        } else {
            self.selected.clear();
            self.filter.clear();
            self.cursor = 0;
            self.anchor = 0;
            self.image_selected = 0;
            self.image_view = ImageView::default();
            self.scroll_to_cursor = true;
        }
        self.rebuild_view(if same_folder { marks } else { [None, None] });
    }

    /// 키보드 커서와 Shift 선택 기준점이 가리키는 항목의 이름.
    fn marks(&self) -> [Option<String>; 2] {
        [self.cursor, self.anchor].map(|i| self.row_at(i).map(|r| r.item.name.clone()))
    }

    pub fn refresh_view(&mut self) {
        let marks = self.marks();
        self.rebuild_view(marks);
    }

    fn rebuild_view(&mut self, marks: [Option<String>; 2]) {
        let needle = self.filter.to_lowercase();
        self.view = (0..self.rows.len())
            .filter(|i| needle.is_empty() || self.rows[*i].item.name.to_lowercase().contains(&needle))
            .collect();
        if let Some((key, ascending)) = self.sort {
            let rows = &self.rows;
            let fields = |i: usize| {
                let r = &rows[i];
                (r.item.is_dir, r.item.name.as_str(), r.item.modified, r.size_value())
            };
            self.view.sort_by(|a, b| explorer::compare(fields(*a), fields(*b), key, ascending));
        }
        // 순서가 바뀌어도 같은 항목을 가리킨다. 사라졌으면 비슷한 위치에 둔다.
        let last = self.view.len().saturating_sub(1);
        let [cursor, anchor] = marks.map(|name| name.and_then(|n| self.view.iter().position(|i| self.rows[*i].item.name == n)));
        self.cursor = cursor.unwrap_or(self.cursor.min(last));
        self.anchor = anchor.unwrap_or(self.anchor.min(last));
    }

    pub fn row_at(&self, view_index: usize) -> Option<&Row> {
        self.view.get(view_index).map(|i| &self.rows[*i])
    }

    /// 화면 순서대로, 보이는 것 중 선택된 항목.
    pub fn selected_items(&self) -> Vec<&FileItem> {
        self.view.iter().map(|i| &self.rows[*i].item).filter(|i| self.selected.contains(&i.name)).collect()
    }

    pub fn selected_paths(&self) -> Vec<String> {
        self.selected_items().iter().map(|i| i.full_path.clone()).collect()
    }

    pub fn select_only(&mut self, view_index: usize) {
        self.selected.clear();
        if let Some(name) = self.row_at(view_index).map(|r| r.item.name.clone()) {
            self.selected.insert(name);
            self.cursor = view_index;
            self.anchor = view_index;
        }
    }

    pub fn click(&mut self, view_index: usize, ctrl: bool, shift: bool) {
        let Some(name) = self.row_at(view_index).map(|r| r.item.name.clone()) else { return };
        if shift {
            let (a, b) = (self.anchor.min(view_index), self.anchor.max(view_index));
            if !ctrl {
                self.selected.clear();
            }
            for i in a..=b {
                if let Some(n) = self.row_at(i).map(|r| r.item.name.clone()) {
                    self.selected.insert(n);
                }
            }
            self.cursor = view_index;
        } else if ctrl {
            if !self.selected.remove(&name) {
                self.selected.insert(name);
            }
            self.cursor = view_index;
            self.anchor = view_index;
        } else {
            self.select_only(view_index);
        }
    }

    pub fn move_cursor(&mut self, to: isize, extend: bool) {
        if self.view.is_empty() {
            return;
        }
        let to = to.clamp(0, self.view.len() as isize - 1) as usize;
        self.click(to, false, extend);
        self.scroll_to_cursor = true;
    }

    /// 이름으로 선택(새 폴더, 이름 변경 뒤).
    pub fn select_path(&mut self, path: &str) {
        let name = paths::leaf(path).to_string();
        if let Some(i) = self.view.iter().position(|i| self.rows[*i].item.name == name) {
            self.select_only(i);
            self.scroll_to_cursor = true;
        }
    }

    pub fn image_items(&self) -> Vec<FileItem> {
        self.view.iter().map(|i| &self.rows[*i].item).filter(|i| !i.is_dir && explorer::is_image(&i.name)).cloned().collect()
    }

    /// 이미지 보기에서는 화면에 보이는 그림이 곧 선택 항목이다(삭제·이름 변경·잘라내기의 대상).
    /// 선택된 그림이 있으면 그것을, 없으면 마지막 위치의 그림을 고르고 그 번호를 돌려준다.
    pub fn sync_image_selection(&mut self) -> Option<usize> {
        let images = self.image_items();
        let Some(last) = images.len().checked_sub(1) else {
            self.selected.clear(); // 보이지 않는 항목이 작업 대상이 되지 않게 한다.
            return None;
        };
        let index = images.iter().position(|i| self.selected.contains(&i.name)).unwrap_or(self.image_selected.min(last));
        self.show_image(&images[index].name, index);
        Some(index)
    }

    pub fn show_image(&mut self, name: &str, index: usize) {
        if self.image_selected != index {
            self.image_view = ImageView::default();
        }
        self.image_selected = index;
        if self.selected.len() != 1 || !self.selected.contains(name) {
            self.selected = [name.to_string()].into();
        }
    }

    pub fn step_image(&mut self, delta: isize) {
        let images = self.image_items();
        if images.is_empty() {
            return;
        }
        let index = (self.image_selected as isize + delta).clamp(0, images.len() as isize - 1) as usize;
        self.show_image(&images[index].name, index);
        self.scroll_to_cursor = true;
    }

    pub fn summary(&self) -> String {
        let (mut folders, mut files, mut size) = (0u64, 0u64, 0u64);
        let (mut calculating, mut over) = (0u64, false);
        for r in &self.rows {
            if r.item.is_dir {
                folders += 1;
                match r.stats {
                    Some(s) => over |= s.incomplete || s.total_size >= explorer::SIZE_LIMIT,
                    None => calculating += 1,
                }
            } else {
                files += 1;
            }
            size += r.size_value().unwrap_or(0);
        }
        let n = explorer::group_digits;
        let mut text = if loc::is_korean() {
            format!("폴더 {}개 · 파일 {}개 ({})", n(folders), n(files), explorer::format_size(self.files_size()))
        } else {
            format!(
                "{} · {} ({})",
                loc::plural(folders, "folder", "folders"),
                loc::plural(files, "file", "files"),
                explorer::format_size(self.files_size())
            )
        };
        if calculating > 0 {
            text += &loc::ts(
                format!(" · 폴더 크기 계산 중 {}/{}", folders - calculating, folders),
                format!(" · calculating folder sizes {}/{}", folders - calculating, folders),
            );
        } else if folders > 0 {
            let total = explorer::format_size(size);
            text += &loc::ts(
                format!(" · 전체 {total}{}", if over { " 이상" } else { "" }),
                format!(" · total {total}{}", if over { " or more" } else { "" }),
            );
        }
        if !self.filter.is_empty() {
            let matched = n(self.view.len() as u64);
            text = loc::ts(
                format!("'{}' 검색: {matched}개 일치 · {text}", self.filter),
                format!("'{}': {matched} matches · {text}", self.filter),
            );
        }
        text
    }

    fn files_size(&self) -> u64 {
        self.rows.iter().filter(|r| !r.item.is_dir).map(|r| r.item.size).sum()
    }
}
