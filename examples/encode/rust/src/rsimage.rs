//! rsimage.dll の呼び出し。使い終わったものは、自動で解放する

use std::ffi::c_void;
use std::fmt;
use std::mem::MaybeUninit;
use std::ptr;

const RGBA: i32 = 0;

#[repr(C)]
struct RSIDecodedImage {
    width: u32,
    height: u32,
    size: usize,
    image_data: *mut u8,
    image_object_handle: *mut c_void,
}

#[repr(C)]
struct RSIPixels {
    data: *const u8,
    size: usize,
    width: u32,
    height: u32,
    stride: usize,
    format: i32,
}

#[repr(C)]
#[derive(Default)]
struct RSIEncodeOptions {
    struct_size: u32,
    format: i32,
    quality: i32,
    effort: i32,
    lossless: i32,
    subsampling: i32,
    compression: i32,
    background: u32,
}

#[repr(C)]
struct RSIEncodedData {
    data: *mut u8,
    size: usize,
}

// raw-dylib を指定すると、インポートライブラリ（.lib）が要らない
#[link(name = "rsimage", kind = "raw-dylib")]
unsafe extern "system" {
    fn rsimage_generic_decode_memory(
        data: *const u8,
        size: u32,
        format: i32,
        allocator: *const c_void,
        output: *mut RSIDecodedImage,
    ) -> i32;
    fn rsimage_encode_memory(
        pixels: *const RSIPixels,
        options: *const RSIEncodeOptions,
        allocator: *const c_void,
        output: *mut RSIEncodedData,
    ) -> i32;
    fn rsimage_free(data: *mut u8);
}

/// `RSIResult` の 0 以外の値
#[derive(Debug)]
pub struct RsimageError(i32);

impl fmt::Display for RsimageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "処理できませんでした（エラー {}）", self.0)
    }
}

impl std::error::Error for RsimageError {}

/// 成功した場合だけ、書き込まれた値を取り出す
fn call<T>(action: impl FnOnce(*mut T) -> i32) -> Result<T, RsimageError> {
    let mut value = MaybeUninit::uninit();
    match action(value.as_mut_ptr()) {
        0 => Ok(unsafe { value.assume_init() }),
        error => Err(RsimageError(error)),
    }
}

/// 展開した画像
pub struct Image(RSIDecodedImage);

impl Image {
    pub fn decode(data: &[u8]) -> Result<Self, RsimageError> {
        let size = u32::try_from(data.len()).map_err(|_| RsimageError(-1))?;
        call(|x| unsafe { rsimage_generic_decode_memory(data.as_ptr(), size, RGBA, ptr::null(), x) }).map(Self)
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe { rsimage_free(self.0.image_data) };
    }
}

/// 圧縮した画像ファイルの内容
pub struct EncodedFile(RSIEncodedData);

impl EncodedFile {
    pub fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0.data, self.0.size) }
    }
}

impl Drop for EncodedFile {
    fn drop(&mut self) {
        unsafe { rsimage_free(self.0.data) };
    }
}

/// 画像を圧縮する。`format` は `RSIFileFormat` の値
pub fn encode(image: &Image, format: i32, quality: i32) -> Result<EncodedFile, RsimageError> {
    let image = &image.0;
    let pixels = RSIPixels {
        data: image.image_data,
        size: image.size,
        width: image.width,
        height: image.height,
        stride: 0,
        format: RGBA,
    };
    // 指定しない設定は 0 になり、既定値が使われる
    let options =
        RSIEncodeOptions { struct_size: size_of::<RSIEncodeOptions>() as u32, format, quality, ..Default::default() };
    call(|x| unsafe { rsimage_encode_memory(&pixels, &options, ptr::null(), x) }).map(EncodedFile)
}
