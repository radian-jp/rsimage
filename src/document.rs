//! 複数のページがある形式（PDF、TIFF）を、ページを指定して展開する

use crate::decoder::{self, Output, Resize, Result, write_output};
use crate::pdf::PdfPages;
use crate::rsimage_common::*;
use crate::tiff_pages::{self, TiffPage};
use image::{ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// 文書の形式
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RSIDocumentFormat {
    /// 1 枚の画像（TIFF 以外）。1 ページの文書として扱う
    Image = 0,
    Tiff = 1,
    Pdf = 2,
}

/// ページの種類
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RSIPageKind {
    /// 決まった画素数がある画像。大きさの単位はピクセル
    Raster = 0,
    /// 任意の大きさで描画できるページ。大きさの単位はポイント（1/72 インチ）
    Vector = 1,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RSIDocumentInfo {
    pub format: RSIDocumentFormat,
    pub page_count: u32,
}

/// ページの情報。大きさは、回転などの向きを反映したもの
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RSIPageInfo {
    pub kind: RSIPageKind,
    pub width: f32,
    pub height: f32,
}

/// 呼び出し側のメモリにあるファイルの内容。文書を閉じるまで有効であることは、呼び出し側が保証する
#[derive(Clone, Copy)]
struct ExternalData {
    data: *const u8,
    size: usize,
}

// 読み取るだけなので、複数のスレッドから使える
unsafe impl Send for ExternalData {}
unsafe impl Sync for ExternalData {}

impl AsRef<[u8]> for ExternalData {
    fn as_ref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.data, self.size) }
    }
}

enum Pages {
    Image(ImageFormat),
    Tiff(Vec<TiffPage>),
    Pdf(PdfPages),
}

/// 開いた文書。複数のスレッドから同時に展開できる
pub struct RSIDocument {
    data: ExternalData,
    pages: Pages,
}

impl RSIDocument {
    fn open(data: ExternalData) -> Result<Self> {
        let bytes = data.as_ref();
        let pages = match decoder::guess_format(bytes) {
            Ok(ImageFormat::Tiff) => Pages::Tiff(tiff_pages::find_pages(bytes)?),
            Ok(format) => Pages::Image(format),
            // PDF は、先頭に余分なデータが付いていることがある
            Err(_) if bytes[..bytes.len().min(1024)].windows(5).any(|x| x == b"%PDF-") => {
                Pages::Pdf(PdfPages::open(data)?)
            }
            Err(_) => return Err(RSIDecodeResult::UnsupportedFormat),
        };
        Ok(Self { data, pages })
    }

    fn info(&self) -> RSIDocumentInfo {
        let (format, page_count) = match &self.pages {
            Pages::Image(_) => (RSIDocumentFormat::Image, 1),
            Pages::Tiff(pages) => (RSIDocumentFormat::Tiff, pages.len()),
            Pages::Pdf(pdf) => (RSIDocumentFormat::Pdf, pdf.len()),
        };
        RSIDocumentInfo { format, page_count: page_count as u32 }
    }

    fn check_index(&self, index: usize) -> Result<()> {
        if index < self.info().page_count as usize { Ok(()) } else { Err(RSIDecodeResult::InvalidInput) }
    }

    fn page_info(&self, index: usize) -> Result<RSIPageInfo> {
        self.check_index(index)?;
        let raster = |(width, height): (u32, u32)| RSIPageInfo {
            kind: RSIPageKind::Raster,
            width: width as f32,
            height: height as f32,
        };
        match &self.pages {
            Pages::Image(format) => {
                let data = self.data.as_ref();
                let mut decoder = ImageReader::with_format(Cursor::new(data), *format)
                    .into_decoder()
                    .map_err(decoder::to_result)?;
                let size = decoder.dimensions();
                Ok(raster(decoder::oriented_size(size, decoder::orientation(&mut decoder, *format, data))))
            }
            Pages::Tiff(pages) => Ok(raster(decoder::oriented_size(pages[index].size, pages[index].orientation))),
            Pages::Pdf(pdf) => {
                let (width, height) = pdf.page_size(index)?;
                Ok(RSIPageInfo { kind: RSIPageKind::Vector, width, height })
            }
        }
    }

    /// `resize` が None の場合は元の大きさ。元の大きさがない PDF では指定が必要
    fn decode_page(&self, index: usize, resize: Option<Resize>, format: RSIPixelFormat) -> Result<RgbaImage> {
        self.check_index(index)?;
        let data = self.data.as_ref();
        match &self.pages {
            Pages::Image(_) => decoder::decode(data, resize, format),
            Pages::Tiff(pages) => {
                decoder::decode_reader(pages[index].reader(data), ImageFormat::Tiff, data, resize, format)
            }
            Pages::Pdf(pdf) => {
                let size = resize.ok_or(RSIDecodeResult::InvalidInput)?;
                pdf.render(index, size.width, size.height, format)
            }
        }
    }
}

/// パニックが起きてもエラーとして返し、呼び出し元のプロセスを終了させない
fn guard(action: impl FnOnce() -> Result<()>) -> RSIDecodeResult {
    match catch_unwind(AssertUnwindSafe(action)) {
        Ok(Ok(())) => RSIDecodeResult::Ok,
        Ok(Err(error)) => error,
        Err(_) => RSIDecodeResult::InternalError,
    }
}

/// メモリ上のファイルを文書として開く。形式は自動判別。
///
/// # 引数
/// - `data`: ファイルの内容。コピーしないため、`rsimage_document_close` を呼び出すまで、解放や書き換えをしないこと
/// - `size`: ファイルの内容のサイズ（バイト数）
/// - `document`: 開いた文書を格納するポインタ（`rsimage_document_close` での解放が必要）
/// - `info`: 形式とページ数を格納するポインタ。壊れた PDF などでは、ページ数が 0 になることがある
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_document_open(
    data: *const u8,
    size: usize,
    document: *mut *mut RSIDocument,
    info: *mut RSIDocumentInfo,
) -> RSIDecodeResult {
    if data.is_null() || size == 0 || size > isize::MAX as usize || document.is_null() || info.is_null() {
        return RSIDecodeResult::InvalidInput;
    }

    guard(|| {
        let opened = RSIDocument::open(ExternalData { data, size })?;
        unsafe {
            *info = opened.info();
            *document = Box::into_raw(Box::new(opened));
        }
        Ok(())
    })
}

/// ページの種類と大きさを取得する。
///
/// # 引数
/// - `page_index`: ページの番号（0 から）
/// - `info`: 結果を格納するポインタ
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_document_page_info(
    document: *const RSIDocument,
    page_index: u32,
    info: *mut RSIPageInfo,
) -> RSIDecodeResult {
    if document.is_null() || info.is_null() {
        return RSIDecodeResult::InvalidInput;
    }

    guard(|| {
        let result = unsafe { &*document }.page_info(page_index as usize)?;
        unsafe { *info = result };
        Ok(())
    })
}

/// 縦横比を維持して、`max_width` × `max_height` に収まるようにページを展開する。
/// 同じ文書を、複数のスレッドから同時に展開できる。
///
/// - `Raster` のページ: 範囲より大きい場合だけ縮小する。両方に 0 を指定すると、元の大きさで展開する
/// - `Vector` のページ: 範囲に収まる最大の大きさで描画する。0 は指定できない
///
/// # 引数
/// - `page_index`: ページの番号（0 から）
/// - `filter`: 縮小の方法。`Vector` のページでは使わない
/// - `format`: 出力フォーマット (RGBA / BGRA)
/// - `allocator`: メモリの確保関数（null の場合は `rsimage_alloc` で確保する）
/// - `output`: 結果を格納するポインタ
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_document_decode_page(
    document: *const RSIDocument,
    page_index: u32,
    max_width: u32,
    max_height: u32,
    filter: RSIResizeFilter,
    format: RSIPixelFormat,
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIDecodedImage,
) -> RSIDecodeResult {
    if document.is_null() || output.is_null() || (max_width == 0) != (max_height == 0) {
        return RSIDecodeResult::InvalidInput;
    }

    guard(|| {
        let resize = (max_width > 0).then(|| Resize {
            width: max_width,
            height: max_height,
            filter: filter.to_image_filter(),
        });
        let image = unsafe { &*document }.decode_page(page_index as usize, resize, format)?;
        unsafe { write_output(&image, Output::Memory(allocator), output) }
    })
}

/// 文書を閉じる。展開中のスレッドがないときに呼び出すこと
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_document_close(document: *mut RSIDocument) {
    if !document.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(document) })));
    }
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;
