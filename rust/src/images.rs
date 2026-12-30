//! 미리보기(이미지, PDF 첫 쪽, 텍스트)를 별도 스레드에서 읽고 최근 것만 보관한다.
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use pathdock::explorer::{self, FileItem, TextPreview};
use pathdock::{loc, win};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

pub const THUMBNAIL: u32 = 240;
pub const VIEWER: u32 = 1600;
pub const VIEWER_MAX: u32 = 6000;
const CACHE_LIMIT: usize = 80;
/// 보관하는 그림의 총 크기 상한.
const CACHE_BYTES: usize = 512 * 1024 * 1024;
const DECODE_LIMIT_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    modified: u64,
    size: u64,
    /// 0이면 텍스트.
    width: u32,
}

#[derive(Clone)]
pub struct Picture {
    pub texture: TextureHandle,
    /// 원본 픽셀 크기.
    pub width: u32,
    pub height: u32,
    pub file_bytes: u64,
    pub pages: u32,
}

impl Picture {
    pub fn info(&self) -> String {
        let size = explorer::format_size(self.file_bytes);
        if self.pages > 0 {
            let n = explorer::group_digits(u64::from(self.pages));
            loc::ts(format!("{n}쪽 · {size}"), format!("{n} {} · {size}", if self.pages == 1 { "page" } else { "pages" }))
        } else {
            format!("{}×{} · {size}", self.width, self.height)
        }
    }
}

#[derive(Clone)]
pub enum Preview {
    Loading,
    Picture(Picture),
    Text(TextPreview),
    Failed,
}

enum Loaded {
    Picture { image: ColorImage, width: u32, height: u32, pages: u32 },
    Text(TextPreview),
    Failed,
}

pub struct Previews {
    cache: HashMap<Key, Preview>,
    order: VecDeque<Key>,
    jobs: Sender<(Key, u32)>,
    results: Receiver<(Key, Loaded)>,
}

/// 긴 변이 max_side를 넘지 않고 폭이 max_width를 넘지 않게 줄인다.
fn decode(bytes: &[u8], max_width: u32, max_side: u32) -> Option<(ColorImage, u32, u32)> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(DECODE_LIMIT_BYTES);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    let (w, h) = (decoded.width(), decoded.height());
    // 썸네일은 아주 긴 그림도 폭의 4배 높이까지만.
    let max_side = if max_width <= THUMBNAIL { max_side.min(max_width.saturating_mul(4)) } else { max_side };
    let max_width = max_width.min(max_side);
    let small = if w > max_width || h > max_side { decoded.thumbnail(max_width, max_side) } else { decoded };
    let rgba = small.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some((ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()), w, h))
}

fn load(key: &Key, max_side: u32) -> Loaded {
    if key.width == 0 {
        return explorer::read_text_preview(&key.path).map_or(Loaded::Failed, Loaded::Text);
    }
    if key.size > explorer::PREVIEW_MAX_FILE_BYTES {
        return Loaded::Failed;
    }
    let (bytes, pages) = if explorer::is_pdf(&key.path) {
        match win::pdf_first_page(&key.path, key.width) {
            Some((png, pages)) => (png, pages),
            None => return Loaded::Failed, // 암호가 걸렸거나 손상된 PDF.
        }
    } else {
        match std::fs::read(&key.path) {
            Ok(b) => (b, 0),
            Err(_) => return Loaded::Failed,
        }
    };
    match decode(&bytes, key.width, max_side) {
        Some((image, width, height)) => Loaded::Picture { image, width, height, pages },
        None => Loaded::Failed,
    }
}

impl Previews {
    pub fn new(ctx: &egui::Context) -> Self {
        let (jobs, job_queue) = channel::<(Key, u32)>();
        let (done, results) = channel();
        let job_queue = Arc::new(Mutex::new(job_queue));
        for _ in 0..2 {
            let (queue, done, ctx) = (job_queue.clone(), done.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let Ok((key, max_side)) = queue.lock().unwrap().recv() else { break };
                    // 손상된 파일이 디코더를 패닉시켜도 작업 스레드는 살아 있어야 한다.
                    let loaded = std::panic::catch_unwind(|| load(&key, max_side)).unwrap_or(Loaded::Failed);
                    if done.send((key, loaded)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Self { cache: HashMap::new(), order: VecDeque::new(), jobs, results }
    }

    /// 읽기가 끝난 것을 텍스처로 만든다(UI 스레드).
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((key, loaded)) = self.results.try_recv() {
            let value = match loaded {
                Loaded::Picture { image, width, height, pages } => Preview::Picture(Picture {
                    texture: ctx.load_texture(&key.path, image, TextureOptions::LINEAR),
                    width,
                    height,
                    file_bytes: key.size,
                    pages,
                }),
                Loaded::Text(t) => Preview::Text(t),
                Loaded::Failed => Preview::Failed,
            };
            if let Some(slot) = self.cache.get_mut(&key) {
                *slot = value;
            }
            self.trim();
        }
    }

    fn trim(&mut self) {
        let sizes: Vec<usize> = self
            .order
            .iter()
            .map(|k| match self.cache.get(k) {
                Some(Preview::Picture(p)) => p.texture.byte_size(),
                _ => 0,
            })
            .collect();
        for _ in 0..evict_count(&sizes, CACHE_BYTES) {
            if let Some(old) = self.order.pop_front() {
                self.cache.remove(&old);
            }
        }
    }

    fn request(&mut self, key: Key, ctx: &egui::Context) -> Preview {
        if let Some(found) = self.cache.get(&key) {
            return found.clone();
        }
        self.cache.insert(key.clone(), Preview::Loading);
        self.order.push_back(key.clone());
        while self.order.len() > CACHE_LIMIT {
            if let Some(old) = self.order.pop_front() {
                self.cache.remove(&old);
            }
        }
        let max_side = ctx.input(|i| i.max_texture_side) as u32;
        let _ = self.jobs.send((key, max_side));
        Preview::Loading
    }

    fn key(item: &FileItem, width: u32) -> Key {
        Key { path: item.full_path.clone(), modified: item.modified, size: item.size, width }
    }

    /// 그림(이미지/PDF) 미리보기를 width 폭 이하로.
    pub fn picture(&mut self, item: &FileItem, width: u32, ctx: &egui::Context) -> Preview {
        self.request(Self::key(item, width), ctx)
    }

    pub fn text(&mut self, item: &FileItem, ctx: &egui::Context) -> Preview {
        self.request(Self::key(item, 0), ctx)
    }
}

/// 오래된 것부터 몇 개를 버려야 budget 이하가 되는지. 가장 최근 것은 남긴다.
fn evict_count(sizes: &[usize], budget: usize) -> usize {
    let mut total: usize = sizes.iter().sum();
    let mut count = 0;
    while total > budget && count + 1 < sizes.len() {
        total -= sizes[count];
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_is_bounded_by_bytes() {
        assert_eq!(evict_count(&[10, 10, 10], 30), 0);
        assert_eq!(evict_count(&[10, 10, 10], 25), 1);
        assert_eq!(evict_count(&[10, 10, 99], 25), 2);
    }

    #[test]
    fn tall_thumbnails_are_bounded() {
        let mut png = Vec::new();
        image::RgbaImage::new(10, 4000).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let (small, _, h) = decode(&png, THUMBNAIL, 16384).unwrap();
        assert!(small.height() <= 960 && h == 4000, "{}", small.height());
        assert_eq!(decode(&png, VIEWER, 16384).unwrap().0.height(), 4000);
    }
}
