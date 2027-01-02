//! 画素を 1 枚ずつ受け取り、アニメーション WebP を作る処理

use crate::convert::read_filter;
use crate::decoder::MAX_OUTPUT_BYTES;
use crate::encoder::{RSIEncodedData, RSIPixels, Source, export, webp_method};
use crate::rsimage_common::*;
use crate::webp;
use image::imageops::{FilterType, resize};
use image::{ImageBuffer, Rgba};
use libwebp_sys::*;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// アニメーションの設定。`struct_size`、`width`、`height` 以外は、0 の場合に既定値を使う
///
/// 項目を増やす場合は末尾に追加し、`struct_size` が小さい呼び出し元でも動くようにする
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RSIAnimationOptions {
    /// この構造体のバイト数
    pub struct_size: u32,

    /// 出力の大きさ。縦横それぞれ 1～16383
    pub width: u32,
    pub height: u32,

    /// 品質（1～100）。既定値は 85。可逆圧縮では使わない
    pub quality: i32,

    /// 圧縮にかける手間（1=速い ～ 9=小さい）。既定値は 6
    pub effort: i32,

    /// 1 の場合は可逆圧縮
    pub lossless: i32,

    /// 繰り返す回数（65535 まで）。0 の場合は無限
    pub loop_count: u32,

    /// 出力と大きさが違うフレームを拡大、縮小する方法。`RSIResizeFilter` の値
    pub filter: i32,
}

/// 書き出しの途中の状態。1 つを、複数のスレッドから同時に使わないこと
pub struct RSIAnimation {
    encoder: *mut WebPAnimEncoder,
    config: WebPConfig,
    width: u32,
    height: u32,
    filter: FilterType,

    /// 最後に加えたフレームの時刻
    last_timestamp: Option<i32>,

    /// 書き出しを終えたか、途中で失敗した。あとは閉じることだけができる
    done: bool,
}

impl Drop for RSIAnimation {
    fn drop(&mut self) {
        unsafe { WebPAnimEncoderDelete(self.encoder) };
    }
}

impl RSIAnimation {
    fn new(options: &RSIAnimationOptions) -> Result<Self> {
        let RSIAnimationOptions { width, height, quality, effort, lossless, loop_count, filter, .. } = *options;
        if width == 0
            || height == 0
            || !(0..=100).contains(&quality)
            || !(0..=9).contains(&effort)
            || !(0..=1).contains(&lossless)
            || loop_count > 65535
        {
            return Err(RSIResult::InvalidInput);
        }
        let filter = read_filter(filter)?;
        if width.max(height) > webp::MAX_SIDE || width as u64 * height as u64 * 4 > MAX_OUTPUT_BYTES {
            return Err(RSIResult::AllocationFailure);
        }

        let quality = if quality == 0 { 85 } else { quality };
        let effort = if effort == 0 { 6 } else { effort };
        let mut config = webp::config(quality as f32, webp_method(effort))?;
        unsafe {
            if lossless == 1 && WebPConfigLosslessPreset(&mut config, effort) == 0 {
                return Err(RSIResult::InternalError);
            }
            let mut options: WebPAnimEncoderOptions = std::mem::zeroed();
            // 宣言とライブラリの版が合わない場合だけ失敗する
            let version = WEBP_MUX_ABI_VERSION as i32;
            if WebPAnimEncoderOptionsInitInternal(&mut options, version) == 0 {
                return Err(RSIResult::InternalError);
            }
            options.anim_params.loop_count = loop_count as i32;
            let encoder = WebPAnimEncoderNewInternal(width as i32, height as i32, &options, version);
            if encoder.is_null() {
                return Err(RSIResult::AllocationFailure);
            }
            Ok(Self { encoder, config, width, height, filter, last_timestamp: None, done: false })
        }
    }

    /// 次に加える時刻として正しいかどうか
    fn check_timestamp(&self, timestamp: i32) -> Result<()> {
        if self.done || timestamp < 0 || self.last_timestamp.is_some_and(|x| timestamp <= x) {
            return Err(RSIResult::InvalidInput);
        }
        Ok(())
    }

    fn add(&mut self, source: &Source, timestamp: i32) -> Result<()> {
        self.check_timestamp(timestamp)?;
        // 途中で失敗した場合や、パニックが起きた場合に、続きを受け付けないようにする
        self.done = true;
        if (source.width, source.height) == (self.width, self.height) {
            self.add_pixels(source.data, source.stride, source.bgra, timestamp)?;
        } else {
            let pixels = source.to_rgba()?;
            let image = ImageBuffer::<Rgba<u8>, _>::from_raw(source.width, source.height, &*pixels)
                .ok_or(RSIResult::InternalError)?;
            let resized = resize(&image, self.width, self.height, self.filter);
            self.add_pixels(resized.as_raw(), self.width as usize * 4, false, timestamp)?;
        }
        self.last_timestamp = Some(timestamp);
        self.done = false;
        Ok(())
    }

    /// 出力と同じ大きさの画素を加える。`data` は、最後の行まで読み取れること
    fn add_pixels(&mut self, data: &[u8], stride: usize, bgra: bool, timestamp: i32) -> Result<()> {
        let stride = i32::try_from(stride).map_err(|_| RSIResult::AllocationFailure)?;
        unsafe {
            let mut picture = webp::picture(self.width, self.height)?;
            // 前のフレームとの違いを調べるため、RGB のまま渡す
            picture.use_argb = 1;
            let import = if bgra { WebPPictureImportBGRA } else { WebPPictureImportRGBA };
            let succeeded = import(&mut picture, data.as_ptr(), stride) != 0
                && WebPAnimEncoderAdd(self.encoder, &mut picture, timestamp, &self.config) != 0;
            let result = if succeeded { Ok(()) } else { Err(webp::error(&picture)) };
            WebPPictureFree(&mut picture);
            result
        }
    }

    fn finish(&mut self, end_timestamp: i32) -> Result<Vec<u8>> {
        self.check_timestamp(end_timestamp)?;
        if self.last_timestamp.is_none() {
            return Err(RSIResult::InvalidInput);
        }
        self.done = true;
        unsafe {
            let mut data: WebPData = std::mem::zeroed();
            // 画素の代わりに null を渡すと、最後のフレームを終える時刻になる
            let succeeded =
                WebPAnimEncoderAdd(self.encoder, std::ptr::null_mut(), end_timestamp, std::ptr::null()) != 0
                    && WebPAnimEncoderAssemble(self.encoder, &mut data) != 0;
            let result = if succeeded && !data.bytes.is_null() {
                Ok(std::slice::from_raw_parts(data.bytes, data.size).to_vec())
            } else {
                Err(RSIResult::EncodeFailure)
            };
            WebPFree(data.bytes as *mut _);
            result
        }
    }
}

/// パニックが起きてもエラーとして返し、呼び出し元のプロセスを終了させない
fn guard(run: impl FnOnce() -> Result<()>) -> RSIResult {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => RSIResult::Ok,
        Ok(Err(error)) => error,
        Err(_) => RSIResult::InternalError,
    }
}

/// アニメーション WebP の書き出しを始める
///
/// # 引数
/// - `options`: 大きさと圧縮の設定
/// - `animation`: 書き出しの途中の状態を受け取るポインタ。失敗した場合は null になる。
///   使い終わったら、途中でやめる場合も `rsimage_animation_close` で閉じる
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_animation_create(
    options: *const RSIAnimationOptions,
    animation: *mut *mut RSIAnimation,
) -> RSIResult {
    if animation.is_null() {
        return RSIResult::InvalidInput;
    }
    unsafe { animation.write(std::ptr::null_mut()) };
    // 小さい構造体の範囲外を読まないように、先に大きさだけを調べる
    if options.is_null()
        || (unsafe { (&raw const (*options).struct_size).read() } as usize) < size_of::<RSIAnimationOptions>()
    {
        return RSIResult::InvalidInput;
    }

    guard(|| {
        let created = Box::new(RSIAnimation::new(unsafe { &*options })?);
        unsafe { animation.write(Box::into_raw(created)) };
        Ok(())
    })
}

/// フレームを 1 枚加える。出力と大きさが違う場合は、縦横比を保たずに、出力の大きさに合わせる
///
/// `InvalidInput` の場合は、そのまま続けられる。ほかの理由で失敗した場合は、閉じることだけができる
///
/// # 引数
/// - `pixels`: 画素。呼び出し中だけ参照する
/// - `timestamp_ms`: 表示を始める時刻（ミリ秒、0 以上）。前のフレームより後であること
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_animation_add(
    animation: *mut RSIAnimation,
    pixels: *const RSIPixels,
    timestamp_ms: i32,
) -> RSIResult {
    if animation.is_null() || pixels.is_null() {
        return RSIResult::InvalidInput;
    }
    guard(|| unsafe { (*animation).add(&Source::new(&*pixels)?, timestamp_ms) })
}

/// 書き出しを終えて、ファイルの内容をメモリに出力する。この後も、`rsimage_animation_close` で閉じる
///
/// # 引数
/// - `end_timestamp_ms`: 最後のフレームの表示を終える時刻（ミリ秒）
/// - `allocator`: メモリの確保関数（null の場合は `rsimage_alloc` で確保する）
/// - `output`: 結果を格納するポインタ。失敗した場合は、`data` が null になる
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_animation_finish(
    animation: *mut RSIAnimation,
    end_timestamp_ms: i32,
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIEncodedData,
) -> RSIResult {
    unsafe {
        export(allocator, output, || {
            animation.as_mut().ok_or(RSIResult::InvalidInput)?.finish(end_timestamp_ms)
        })
    }
}

/// 閉じる。ほかの関数を呼び出している間は呼び出さないこと。null の場合は何もしない
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_animation_close(animation: *mut RSIAnimation) {
    if !animation.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(animation) })));
    }
}

#[cfg(test)]
#[path = "animation_tests.rs"]
mod tests;
