//! rsimage.dll の呼び出し。使い終わったものは、自動で解放する

use std::ffi::c_void;
use std::fmt;
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::ptr;

const TRIANGLE: i32 = 1;
const BGRA: i32 = 1;

#[repr(C)]
struct RSIDecodedImage {
    width: u32,
    height: u32,
    size: usize,
    image_data: *mut u8,
    image_object_handle: *mut c_void,
}

#[repr(C)]
struct RSIDocumentInfo {
    format: i32,
    page_count: u32,
}

/// ページの種類（0: 画像、1: PDF）と大きさ
#[repr(C)]
pub struct PageInfo {
    pub kind: i32,
    pub width: f32,
    pub height: f32,
}

// raw-dylib を指定すると、インポートライブラリ（.lib）が要らない
#[link(name = "rsimage", kind = "raw-dylib")]
unsafe extern "system" {
    fn rsimage_document_open(data: *const u8, size: usize, document: *mut *mut c_void, info: *mut RSIDocumentInfo) -> i32;
    fn rsimage_document_page_info(document: *const c_void, page_index: u32, info: *mut PageInfo) -> i32;
    fn rsimage_document_decode_page(
        document: *const c_void,
        page_index: u32,
        max_width: u32,
        max_height: u32,
        filter: i32,
        format: i32,
        allocator: *const c_void,
        output: *mut RSIDecodedImage,
    ) -> i32;
    fn rsimage_document_close(document: *mut c_void);
    fn rsimage_free(image_data: *mut u8);
}

/// `RSIDecodeResult` の 0 以外の値
#[derive(Debug)]
pub struct DecodeError(i32);

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "展開できませんでした（エラー {}）", self.0)
    }
}

impl std::error::Error for DecodeError {}

/// 成功した場合だけ、書き込まれた値を取り出す
fn call<T>(action: impl FnOnce(*mut T) -> i32) -> Result<T, DecodeError> {
    let mut value = MaybeUninit::uninit();
    match action(value.as_mut_ptr()) {
        0 => Ok(unsafe { value.assume_init() }),
        error => Err(DecodeError(error)),
    }
}

/// 開いた文書。元のデータは閉じるまで参照されるので、先に解放できないようにする
pub struct Document<'a> {
    handle: *mut c_void,
    page_count: u32,
    data: PhantomData<&'a [u8]>,
}

impl<'a> Document<'a> {
    pub fn open(data: &'a [u8]) -> Result<Self, DecodeError> {
        let mut handle = ptr::null_mut();
        let info = call(|x| unsafe { rsimage_document_open(data.as_ptr(), data.len(), &mut handle, x) })?;
        Ok(Self { handle, page_count: info.page_count, data: PhantomData })
    }

    pub fn page_count(&self) -> u32 {
        self.page_count
    }

    pub fn page_info(&self, index: u32) -> Result<PageInfo, DecodeError> {
        call(|x| unsafe { rsimage_document_page_info(self.handle, index, x) })
    }

    pub fn decode_page(&self, index: u32, max_width: u32, max_height: u32) -> Result<Image, DecodeError> {
        call(|x| unsafe {
            rsimage_document_decode_page(self.handle, index, max_width, max_height, TRIANGLE, BGRA, ptr::null(), x)
        })
        .map(Image)
    }
}

impl Drop for Document<'_> {
    fn drop(&mut self) {
        unsafe { rsimage_document_close(self.handle) };
    }
}

/// 展開した画像
pub struct Image(RSIDecodedImage);

impl Image {
    pub fn width(&self) -> u32 {
        self.0.width
    }

    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// 画素（BGRA）
    pub fn pixels(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0.image_data, self.0.size) }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe { rsimage_free(self.0.image_data) };
    }
}
