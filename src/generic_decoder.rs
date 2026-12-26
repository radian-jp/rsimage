use crate::decoder::{Output, Resize, decode, export};
use crate::rsimage_common::*;
use image::imageops::FilterType;
use std::ffi::c_void;

impl RSIResizeFilter {
    pub(crate) fn to_image_filter(self) -> FilterType {
        match self {
            RSIResizeFilter::Nearest => FilterType::Nearest,
            RSIResizeFilter::Triangle => FilterType::Triangle,
            RSIResizeFilter::CatmullRom => FilterType::CatmullRom,
            RSIResizeFilter::Gaussian => FilterType::Gaussian,
            RSIResizeFilter::Lanczos3 => FilterType::Lanczos3,
        }
    }
}

/// 画像を元のサイズで展開する。Exif などの向きの情報がある場合は、向きを直す。
///
/// # 引数
/// - `image_data`: 画像データのポインタ（形式は自動判別）
/// - `image_data_size`: 画像データのサイズ（バイト数）
/// - `format`: 出力フォーマット (RGBA / BGRA)
/// - `allocator`: メモリの確保関数（null の場合は `rsimage_alloc` で確保する）
/// - `output`: 結果を格納するポインタ
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_generic_decode_memory(
    image_data: *const u8,
    image_data_size: u32,
    format: RSIPixelFormat,
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIDecodedImage,
) -> RSIDecodeResult {
    unsafe {
        export(image_data, image_data_size, Output::Memory(allocator), output, |data| {
            decode(data, None, format)
        })
    }
}

/// 縦横比を維持して、`image_width` × `image_height` に収まるように縮小して展開する。
/// 元の画像が範囲内に収まっている場合は、元のサイズで展開する。
///
/// 他の引数は `rsimage_generic_decode_memory` と同じ
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_generic_decode_resize_memory(
    image_data: *const u8,
    image_data_size: u32,
    image_width: u32,
    image_height: u32,
    filter: RSIResizeFilter,
    format: RSIPixelFormat,
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIDecodedImage,
) -> RSIDecodeResult {
    if image_width == 0 || image_height == 0 {
        return RSIDecodeResult::InvalidInput;
    }

    let resize = Resize { width: image_width, height: image_height, filter: filter.to_image_filter() };
    unsafe {
        export(image_data, image_data_size, Output::Memory(allocator), output, |data| {
            decode(data, Some(resize), format)
        })
    }
}

/// `rsimage_generic_decode_memory` と同じ処理で、コールバックで受け取った外部バッファに書き込む
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_generic_decode_callback(
    image_data: *const u8,
    image_data_size: u32,
    format: RSIPixelFormat,
    allocate_callback: Option<RSIAllocateExternalBufferFn>,
    user_data: *mut c_void,
    output: *mut RSIDecodedImage,
) -> RSIDecodeResult {
    let destination = Output::Callback(allocate_callback, user_data);
    unsafe {
        export(image_data, image_data_size, destination, output, |data| {
            decode(data, None, format)
        })
    }
}

/// `rsimage_generic_decode_resize_memory` と同じ処理で、コールバックで受け取った外部バッファに書き込む
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_generic_decode_resize_callback(
    image_data: *const u8,
    image_data_size: u32,
    image_width: u32,
    image_height: u32,
    filter: RSIResizeFilter,
    format: RSIPixelFormat,
    allocate_callback: Option<RSIAllocateExternalBufferFn>,
    user_data: *mut c_void,
    output: *mut RSIDecodedImage,
) -> RSIDecodeResult {
    if image_width == 0 || image_height == 0 {
        return RSIDecodeResult::InvalidInput;
    }

    let resize = Resize { width: image_width, height: image_height, filter: filter.to_image_filter() };
    let destination = Output::Callback(allocate_callback, user_data);
    unsafe {
        export(image_data, image_data_size, destination, output, |data| {
            decode(data, Some(resize), format)
        })
    }
}
