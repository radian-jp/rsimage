use crate::decoder::{Output, decode_jpeg, export};
use crate::rsimage_common::*;

/// JPEG データを turbojpeg だけで展開するエクスポート関数.
///
/// `rsimage_generic_decode_memory` も JPEG は turbojpeg で展開するため、通常はそちらを使用する。
/// `turbojpeg` 機能を外してビルドした場合は、image クレートで展開する。
///
/// # 引数
/// - `jpeg_data`: JPEG データのポインタ
/// - `jpeg_data_size`: JPEG データのサイズ（バイト数）
/// - `format`: 出力フォーマット (RGBA / BGRA)
/// - `allocator`: メモリの確保関数（null の場合は `rsimage_alloc` で確保する）
/// - `output`: デコード結果を格納するポインタ
///
/// # 戻り値
/// - `RSIDecodeResult::Ok` (0): 正常終了
/// - その他の負の値: 各種エラー
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_jpg_decode_memory(
    jpeg_data: *const u8,
    jpeg_data_size: u32,
    format: RSIPixelFormat,
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIDecodedImage,
) -> RSIDecodeResult {
    unsafe {
        export(jpeg_data, jpeg_data_size, Output::Memory(allocator), output, |data| {
            decode_jpeg(data, None, format)
        })
    }
}
