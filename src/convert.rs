//! 画像ファイルを、別の形式の画像ファイルに変換する処理

use crate::decoder::{Resize, decode, icc_profile};
use crate::encoder::{Format, RSIEncodeOptions, RSIEncodeResult, RSIEncodedData, encode, export};
use crate::rsimage_common::*;
use image::RgbaImage;
use image::imageops::FilterType;
use moxcms::{CmsError, ColorProfile, Layout, TransformOptions};

/// 変換の結果。展開と圧縮のどちらで失敗したかを区別できる
///
/// `RSIDecodeResult` と共通するエラーは、同じ値にする
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RSIConvertResult {
    Ok = 0,
    /// 引数の誤り
    InvalidInput = -1,
    /// 元のファイルの構造を読み取れない
    HeaderParseFailure = -2,
    /// 元のファイルの画素を展開できない
    FrameDecodeFailure = -3,
    /// 大きさの上限を超えた、またはメモリを確保できない
    AllocationFailure = -4,
    /// 元のファイルが、対応していない形式
    UnsupportedInput = -5,
    /// 想定外のエラー
    InternalError = -6,
    /// 画素を圧縮できない
    EncodeFailure = -8,
    /// 変換後の形式や設定に対応していない
    UnsupportedOutput = -9,
}

impl From<RSIDecodeResult> for RSIConvertResult {
    fn from(result: RSIDecodeResult) -> Self {
        match result {
            RSIDecodeResult::Ok => Self::Ok,
            RSIDecodeResult::InvalidInput => Self::InvalidInput,
            RSIDecodeResult::HeaderParseFailure => Self::HeaderParseFailure,
            RSIDecodeResult::FrameDecodeFailure => Self::FrameDecodeFailure,
            RSIDecodeResult::AllocationFailure => Self::AllocationFailure,
            // PDF には対応していないので、パスワードを求めることはない
            RSIDecodeResult::UnsupportedFormat | RSIDecodeResult::PasswordRequired => Self::UnsupportedInput,
            RSIDecodeResult::InternalError => Self::InternalError,
        }
    }
}

impl From<RSIEncodeResult> for RSIConvertResult {
    fn from(result: RSIEncodeResult) -> Self {
        match result {
            RSIEncodeResult::Ok => Self::Ok,
            RSIEncodeResult::InvalidInput => Self::InvalidInput,
            RSIEncodeResult::EncodeFailure => Self::EncodeFailure,
            RSIEncodeResult::AllocationFailure => Self::AllocationFailure,
            RSIEncodeResult::UnsupportedFormat => Self::UnsupportedOutput,
            RSIEncodeResult::InternalError => Self::InternalError,
        }
    }
}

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
) -> RSIConvertResult {
    unsafe {
        export(allocator, output, || {
            // 展開には時間がかかるため、先に設定を調べる
            let format = Format::read(options)?;
            let filter = match filter {
                0 => FilterType::Nearest,
                1 => FilterType::Triangle,
                2 => FilterType::CatmullRom,
                3 => FilterType::Gaussian,
                4 => FilterType::Lanczos3,
                _ => return Err(RSIConvertResult::InvalidInput),
            };
            if data.is_null() || size == 0 || size > isize::MAX as usize || (max_width == 0) != (max_height == 0) {
                return Err(RSIConvertResult::InvalidInput);
            }
            let data = std::slice::from_raw_parts(data, size);
            let resize = (max_width > 0).then_some(Resize { width: max_width, height: max_height, filter });
            convert(data, resize, format)
        })
    }
}

fn convert(data: &[u8], resize: Option<Resize>, format: Format) -> Result<Vec<u8>, RSIConvertResult> {
    let mut image = decode(data, resize, RSIPixelFormat::RGBA)?;
    let icc = icc_profile(data);
    if let (Format::Bmp | Format::Avif { .. }, Some(icc)) = (&format, &icc) {
        // 壊れているプロファイルは、無視する
        let _ = to_srgb(&mut image, icc);
    }
    Ok(encode(&(&image).into(), format, icc.as_deref())?)
}

/// 画素の色を、ICC プロファイルが表す色から sRGB に変換する
fn to_srgb(image: &mut RgbaImage, icc: &[u8]) -> Result<(), CmsError> {
    let transform = ColorProfile::new_from_slice(icc)?.create_transform_8bit(
        Layout::Rgba,
        &ColorProfile::new_srgb(),
        Layout::Rgba,
        TransformOptions::default(),
    )?;
    let size = image.width() as usize * 4;
    let mut source = vec![0; size];
    for row in image.chunks_exact_mut(size) {
        source.copy_from_slice(row);
        transform.transform(&source, row)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
