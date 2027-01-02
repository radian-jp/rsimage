//! 画像ファイルを、別の形式の画像ファイルに変換する処理

use crate::color::to_srgb;
use crate::decoder::{Resize, decode_raw, icc_profile};
use crate::encoder::{Format, RSIEncodeOptions, RSIEncodedData, encode, export};
use crate::rsimage_common::*;
use image::imageops::FilterType;

/// 画像ファイルを展開し、必要なら縮小して、別の形式に圧縮する。向きの情報がある場合は、向きを直す。
///
/// ICC プロファイルは変換後のファイルに引き継ぐ。BMP と AVIF には付けられないため、画素を sRGB に変換する。
/// Exif などの、ほかの情報は引き継がない
///
/// # 引数
/// - `data`: 元のファイルの内容（形式は自動判別）
/// - `size`: `data` のバイト数
/// - `max_width`, `max_height`: 縦横比を維持して、この大きさに収まるように縮小する。両方 0 の場合は元の大きさ
/// - `filter`: 縮小の方法。`RSIResizeFilter` の値
/// - `options`: 圧縮の設定
/// - `allocator`: メモリの確保関数（null の場合は `rsimage_alloc` で確保する）
/// - `output`: 結果を格納するポインタ。失敗した場合は、`data` が null になる
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_convert_memory(
    data: *const u8,
    size: usize,
    max_width: u32,
    max_height: u32,
    filter: i32,
    options: *const RSIEncodeOptions,
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIEncodedData,
) -> RSIResult {
    unsafe {
        export(allocator, output, || {
            // 展開には時間がかかるため、先に設定を調べる
            let format = Format::read(options)?;
            let filter = read_filter(filter)?;
            if data.is_null() || size == 0 || size > isize::MAX as usize || (max_width == 0) != (max_height == 0) {
                return Err(RSIResult::InvalidInput);
            }
            let data = std::slice::from_raw_parts(data, size);
            let resize = (max_width > 0).then_some(Resize { width: max_width, height: max_height, filter });
            convert(data, resize, format)
        })
    }
}

/// `RSIResizeFilter` の値を調べて変換する
pub(crate) fn read_filter(filter: i32) -> Result<FilterType> {
    match filter {
        0 => Ok(FilterType::Nearest),
        1 => Ok(FilterType::Triangle),
        2 => Ok(FilterType::CatmullRom),
        3 => Ok(FilterType::Gaussian),
        4 => Ok(FilterType::Lanczos3),
        _ => Err(RSIResult::InvalidInput),
    }
}

fn convert(data: &[u8], resize: Option<Resize>, format: Format) -> Result<Vec<u8>> {
    // プロファイルを引き継ぐ場合は、画素をそのまま使う
    let mut image = decode_raw(data, resize, RSIPixelFormat::RGBA)?;
    let icc = icc_profile(data);
    if let Some(icc) = &icc
        && !format.supports_icc()
    {
        to_srgb(&mut image, icc, RSIPixelFormat::RGBA);
    }
    encode(&(&image).into(), format, icc.as_deref())
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
