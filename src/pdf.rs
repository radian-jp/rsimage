//! PDF のページの描画

use crate::decoder::{MAX_IMAGE_BYTES, Output, Result, write_output};
use crate::rsimage_common::*;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::font::{FallbackFontQuery, FontData, FontQuery};
use hayro::hayro_interpret::hayro_cmap::CidFamily;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::RgbaImage;
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

/// 1 ページの幅と高さの上限（ピクセル）。描画に使うライブラリは u16 で扱う
const MAX_PAGE_PIXELS: u32 = 16384;

/// 開いた PDF。複数のスレッドから同時に描画できる
pub struct RSIPdfDocument {
    pdf: Pdf,
    settings: InterpreterSettings,
}

impl RSIPdfDocument {
    fn open(data: Vec<u8>) -> Result<Self> {
        let pdf = Pdf::new(data).map_err(|x| match x {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => RSIDecodeResult::PasswordRequired,
            LoadPdfError::Decryption(_) => RSIDecodeResult::UnsupportedFormat,
            LoadPdfError::Invalid => RSIDecodeResult::HeaderParseFailure,
        })?;
        let settings = InterpreterSettings { font_resolver: Arc::new(resolve_font), ..Default::default() };
        Ok(Self { pdf, settings })
    }

    /// ページの大きさ（ポイント）。回転の指定を反映した向きで返す
    fn page_size(&self, index: usize) -> Result<(f32, f32)> {
        let page = self.pdf.pages().get(index).ok_or(RSIDecodeResult::InvalidInput)?;
        let (width, height) = page.render_dimensions();
        if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
            Ok((width, height))
        } else {
            Err(RSIDecodeResult::HeaderParseFailure)
        }
    }

    /// 縦横比を維持して、`max_width` × `max_height` に収まる最大の大きさで描画する。背景は白
    fn render(&self, index: usize, max_width: u32, max_height: u32, format: RSIPixelFormat) -> Result<RgbaImage> {
        let (page_width, page_height) = self.page_size(index)?;
        let (max_width, max_height) = (max_width.min(MAX_PAGE_PIXELS), max_height.min(MAX_PAGE_PIXELS));
        let scale = (max_width as f32 / page_width).min(max_height as f32 / page_height);
        let width = ((page_width * scale).round() as u32).clamp(1, max_width);
        let height = ((page_height * scale).round() as u32).clamp(1, max_height);
        if width as u64 * height as u64 * 4 > MAX_IMAGE_BYTES {
            return Err(RSIDecodeResult::AllocationFailure);
        }

        // 描画後のサイズは「ページの大きさ × 倍率」の切り捨てで決まるため、誤差で 1 小さくならないように少し足す
        let settings = PixmapSettings {
            x_scale: (width as f32 + 0.01) / page_width,
            y_scale: (height as f32 + 0.01) / page_height,
            bg_color: WHITE,
        };
        let page = &self.pdf.pages()[index];
        let pixmap = render(page, &RenderCache::new(), &self.settings, &RenderSettings::default(), &settings);

        // 背景が不透明なので、アルファを掛けた値と掛ける前の値は同じ
        let mut pixels = pixmap.data_as_u8_slice().to_vec();
        if format == RSIPixelFormat::BGRA {
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
        }
        RgbaImage::from_raw(pixmap.width() as u32, pixmap.height() as u32, pixels).ok_or(RSIDecodeResult::InternalError)
    }
}

/// 埋め込まれていないフォントの代わりを選ぶ
fn resolve_font(query: &FontQuery) -> Option<(FontData, u32)> {
    match query {
        FontQuery::Standard(font) => Some(font.get_font_data()),
        FontQuery::Fallback(font) => {
            find_cjk_font(font).or_else(|| Some(font.pick_standard_font().get_font_data()))
        }
    }
}

/// 日本語などの文字は同梱のフォントにないため、Windows のフォントを使う
fn find_cjk_font(query: &FallbackFontQuery) -> Option<(FontData, u32)> {
    // 書体の情報が付いていないこともあるため、名前でも判断する
    let name = query.post_script_name.as_deref().or(query.font_name.as_deref()).unwrap_or("");
    let is_serif = query.is_serif || ["Mincho", "Ryumin", "Song", "Ming", "Myeongjo", "Batang"].iter().any(|x| name.contains(x));

    // 環境によって入っていないフォントもあるため、順に探す
    let files: &[&str] = match (&query.character_collection.as_ref()?.family, is_serif) {
        (CidFamily::AdobeJapan1, true) => &["msmincho.ttc", "yumin.ttf", "msgothic.ttc"],
        (CidFamily::AdobeJapan1, false) => &["msgothic.ttc", "YuGothM.ttc"],
        (CidFamily::AdobeGB1, true) => &["simsun.ttc", "msyh.ttc"],
        (CidFamily::AdobeGB1, false) => &["msyh.ttc", "simsun.ttc"],
        (CidFamily::AdobeCNS1, true) => &["mingliub.ttc", "msjh.ttc"],
        (CidFamily::AdobeCNS1, false) => &["msjh.ttc", "mingliub.ttc"],
        (CidFamily::AdobeKorea1, _) => &["malgun.ttf"],
        _ => return None,
    };
    files.iter().find_map(|x| load_system_font(x)).map(|x| (x, 0))
}

/// Windows のフォントを読み込む。一度読み込んだフォントは使い回す
fn load_system_font(file_name: &str) -> Option<FontData> {
    static FOLDER: LazyLock<PathBuf> = LazyLock::new(|| {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        Path::new(&windows).join("Fonts")
    });
    static FONTS: LazyLock<Mutex<HashMap<String, Option<FontData>>>> = LazyLock::new(Default::default);

    let mut fonts = FONTS.lock().unwrap_or_else(|x| x.into_inner());
    fonts
        .entry(file_name.to_string())
        .or_insert_with(|| std::fs::read(FOLDER.join(file_name)).ok().map(|x| Arc::new(x) as FontData))
        .clone()
}

/// パニックが起きてもエラーとして返し、呼び出し元のプロセスを終了させない
fn guard(action: impl FnOnce() -> Result<()>) -> RSIDecodeResult {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(Ok(())) => RSIDecodeResult::Ok,
        Ok(Err(error)) => error,
        Err(_) => RSIDecodeResult::InternalError,
    }
}

/// PDF を開く。ファイルはすべてメモリに読み込み、開いたままにしない。
///
/// # 引数
/// - `path`: ファイルのパス（null 終端の UTF-16）
/// - `document`: 開いた PDF を格納するポインタ（`rsimage_pdf_close` での解放が必要）
/// - `page_count`: ページ数を格納するポインタ
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_pdf_open(
    path: *const u16,
    document: *mut *mut RSIPdfDocument,
    page_count: *mut u32,
) -> RSIDecodeResult {
    if path.is_null() || document.is_null() || page_count.is_null() {
        return RSIDecodeResult::InvalidInput;
    }

    guard(|| {
        let path = unsafe {
            let length = (0..).take_while(|&x| *path.add(x) != 0).count();
            OsString::from_wide(std::slice::from_raw_parts(path, length))
        };
        let data = std::fs::read(path).map_err(|_| RSIDecodeResult::FileReadFailure)?;
        let opened = RSIPdfDocument::open(data)?;
        unsafe {
            *page_count = opened.pdf.pages().len() as u32;
            *document = Box::into_raw(Box::new(opened));
        }
        Ok(())
    })
}

/// ページの大きさ（ポイント、1/72 インチ）を取得する。
///
/// # 引数
/// - `page_index`: ページの番号（0 から）
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_pdf_page_size(
    document: *const RSIPdfDocument,
    page_index: u32,
    width: *mut f32,
    height: *mut f32,
) -> RSIDecodeResult {
    if document.is_null() || width.is_null() || height.is_null() {
        return RSIDecodeResult::InvalidInput;
    }

    guard(|| {
        let size = unsafe { &*document }.page_size(page_index as usize)?;
        unsafe { (*width, *height) = size };
        Ok(())
    })
}

/// 縦横比を維持して、`max_width` × `max_height` に収まる最大の大きさでページを描画する。
/// 画像の縮小と違い、元の大きさより拡大することもある。同じ PDF を、複数のスレッドから同時に描画できる。
///
/// # 引数
/// - `page_index`: ページの番号（0 から）
/// - `allocator`: メモリの確保関数（null の場合は `rsimage_alloc` で確保する）
/// - `output`: 結果を格納するポインタ
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_pdf_render_page(
    document: *const RSIPdfDocument,
    page_index: u32,
    max_width: u32,
    max_height: u32,
    format: RSIPixelFormat,
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIDecodedImage,
) -> RSIDecodeResult {
    if document.is_null() || max_width == 0 || max_height == 0 || output.is_null() {
        return RSIDecodeResult::InvalidInput;
    }

    guard(|| {
        let image = unsafe { &*document }.render(page_index as usize, max_width, max_height, format)?;
        unsafe { write_output(&image, Output::Memory(allocator), output) }
    })
}

/// PDF を閉じる。描画中のスレッドがないときに呼び出すこと
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_pdf_close(document: *mut RSIPdfDocument) {
    if !document.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(document) })));
    }
}

#[cfg(test)]
#[path = "pdf_tests.rs"]
mod tests;
