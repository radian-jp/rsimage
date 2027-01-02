//! 展開、縮小、出力の共通処理

#[cfg(feature = "avif-decode")]
use crate::avif::AvifFile;
use crate::color::{swap_red_and_blue, to_srgb};
use crate::rsimage_common::*;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits, RgbaImage};
use std::ffi::c_void;
use std::io::{BufRead, Cursor, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(feature = "turbojpeg")]
use turbojpeg::{Decompressor, ScalingFactor};

/// 展開した画像の最大サイズ（バイト）の初期値。1 画素 4 バイトの場合、16384x16384 まで展開できる
const DEFAULT_MAX_IMAGE_BYTES: u64 = 1024 * 1024 * 1024;

static MAX_IMAGE_BYTES: AtomicU64 = AtomicU64::new(DEFAULT_MAX_IMAGE_BYTES);

/// 出力する画像（1 画素 4 バイト）の最大サイズ。グレースケールなどは、展開した後の変換で大きくなる
pub(crate) const MAX_OUTPUT_BYTES: u64 = i32::MAX as u64;

/// `image` クレートが、展開した画像とは別に使う作業用メモリの上限
const MAX_WORK_BYTES: u64 = 256 * 1024 * 1024;

/// 展開した画像の最大サイズ（バイト）を設定する。以降のすべての展開に使う。PDF の描画には影響しない
///
/// 出力する画像（1 画素 4 バイト）は、この設定によらず 2GB 未満に限る
///
/// # 引数
/// - `max_bytes`: 最大サイズ。0 の場合は初期値（1GB）に戻す
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_set_max_image_bytes(max_bytes: u64) {
    let max_bytes = if max_bytes == 0 { DEFAULT_MAX_IMAGE_BYTES } else { max_bytes };
    MAX_IMAGE_BYTES.store(max_bytes, Ordering::Relaxed);
}

fn max_image_bytes() -> u64 {
    MAX_IMAGE_BYTES.load(Ordering::Relaxed)
}

/// 縮小の指定。縦横比を維持して `width` × `height` に収める
#[derive(Clone, Copy)]
pub(crate) struct Resize {
    pub width: u32,
    pub height: u32,
    pub filter: FilterType,
}

impl Resize {
    /// 縮小後のサイズを求める。範囲内に収まっている場合は元のサイズを返す
    fn target_size(&self, width: u32, height: u32) -> (u32, u32) {
        if width <= self.width && height <= self.height {
            return (width, height);
        }

        let scale = (self.width as f32 / width as f32).min(self.height as f32 / height as f32);
        let scaled = |x: u32| ((x as f32 * scale).round() as u32).max(1);
        (scaled(width), scaled(height))
    }

    /// 向きを直すと縦横が入れ替わる場合に、直す前の画像に対する指定に変換する
    fn before_orientation(self, orientation: Orientation) -> Self {
        if swaps_size(orientation) { Self { width: self.height, height: self.width, ..self } } else { self }
    }
}

/// 展開した画像の出力先
pub(crate) enum Output {
    /// 確保関数で確保したメモリ（None の場合は `rsimage_alloc`）
    Memory(Option<RSIAllocateFn>),

    /// コールバックで受け取る外部バッファ
    Callback(Option<RSIAllocateExternalBufferFn>, *mut c_void),
}

/// 画像を展開して出力する。パニックが起きてもエラーとして返し、呼び出し元のプロセスを終了させない。
///
/// # Safety
/// `data` は `size` バイト読み取り可能で、`output` は書き込み可能であること
pub(crate) unsafe fn export(
    data: *const u8,
    size: u32,
    destination: Output,
    output: *mut RSIDecodedImage,
    decode: impl FnOnce(&[u8]) -> Result<RgbaImage>,
) -> RSIResult {
    if data.is_null() || size == 0 || output.is_null() {
        return RSIResult::InvalidInput;
    }

    let result = catch_unwind(AssertUnwindSafe(|| {
        let data = unsafe { std::slice::from_raw_parts(data, size as usize) };
        let image = decode(data)?;
        unsafe { write_output(&image, destination, output) }
    }));
    match result {
        Ok(Ok(())) => RSIResult::Ok,
        Ok(Err(error)) => error,
        Err(_) => RSIResult::InternalError,
    }
}

pub(crate) unsafe fn write_output(image: &RgbaImage, destination: Output, output: *mut RSIDecodedImage) -> Result<()> {
    let (width, height) = image.dimensions();
    let pixels = image.as_raw();
    let size = pixels.len();

    unsafe {
        match destination {
            Output::Memory(allocator) => {
                // image_object_handle はコールバックを使う場合だけ設定する
                (*output).image_data = copy_to_memory(pixels, allocator).ok_or(RSIResult::AllocationFailure)?;
            }
            Output::Callback(callback, user_data) => {
                let Some(allocate) = callback else {
                    return Err(RSIResult::InvalidInput);
                };
                let mut buffer = RSIExternalBuffer {
                    data: std::ptr::null_mut(),
                    capacity: 0,
                    image_object_handle: std::ptr::null_mut(),
                };
                let result = allocate(width, height, size, user_data, &mut buffer);
                if result != RSIResult::Ok || buffer.data.is_null() || buffer.capacity < size {
                    return Err(RSIResult::AllocationFailure);
                }

                // Rust が確保したメモリではないので、image_data は null にする
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), buffer.data, size);
                (*output).image_data = std::ptr::null_mut();
                (*output).image_object_handle = buffer.image_object_handle;
            }
        }
        (*output).width = width;
        (*output).height = height;
        (*output).size = size;
    }
    Ok(())
}

/// 確保関数（None の場合は `rsimage_alloc`）で確保したメモリに、データをコピーする。確保できない場合は None を返す
///
/// # Safety
/// `allocator` は、指定した大きさを書き込めるメモリか null を返すこと
pub(crate) unsafe fn copy_to_memory(data: &[u8], allocator: Option<RSIAllocateFn>) -> Option<*mut u8> {
    let buffer = match allocator {
        Some(allocate) => allocate(data.len()),
        None => rsimage_alloc(data.len()),
    };
    if buffer.is_null() {
        return None;
    }
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), buffer, data.len()) };
    Some(buffer)
}

/// 形式を判別する。image クレートが判別しない BigTIFF にも対応する
pub(crate) fn guess_format(data: &[u8]) -> Result<ImageFormat> {
    if data.starts_with(b"II\x2B\0") || data.starts_with(b"MM\0\x2B") {
        return Ok(ImageFormat::Tiff);
    }
    match image::guess_format(data).map_err(to_result)? {
        ImageFormat::Avif if cfg!(not(feature = "avif-decode")) => Err(RSIResult::UnsupportedFormat),
        image_format => Ok(image_format),
    }
}

/// 形式を自動判別して展開し、色を sRGB に直す。戻り値の画素の並びは `format` で指定した順になる
pub(crate) fn decode(data: &[u8], resize: Option<Resize>, format: RSIPixelFormat) -> Result<RgbaImage> {
    let mut image = decode_raw(data, resize, format)?;
    // 画素を減らしてから変換するため、縮小した後に直す
    if let Some(icc) = icc_profile(data) {
        to_srgb(&mut image, &icc, format);
    }
    Ok(image)
}

/// ICC プロファイルによる変換をせずに展開する。ほかは `decode` と同じ
pub(crate) fn decode_raw(data: &[u8], resize: Option<Resize>, format: RSIPixelFormat) -> Result<RgbaImage> {
    let image_format = guess_format(data)?;

    // CMYK など turbojpeg で展開できない JPEG は、image クレートで展開する
    if cfg!(feature = "turbojpeg")
        && image_format == ImageFormat::Jpeg
        && let Ok(image) = decode_jpeg_raw(data, resize, format)
    {
        return Ok(image);
    }

    #[cfg(feature = "avif-decode")]
    if image_format == ImageFormat::Avif {
        let file = AvifFile::parse(data).ok_or(RSIResult::HeaderParseFailure)?;
        // 小さい画像を並べた AVIF と、切り抜きのある AVIF は、image クレートで展開できない
        if file.needs_decode() {
            let image = DynamicImage::ImageRgba8(file.decode()?);
            return Ok(finish(image, resize, file.orientation(), format));
        }
        file.check()?;
    }

    decode_reader(Cursor::new(data), image_format, data, resize, format)
}

/// TIFF の、`reader` の最初のページを展開し、色を sRGB に直す。`data` はファイル全体
pub(crate) fn decode_tiff_page(
    reader: impl BufRead + Seek + Clone,
    data: &[u8],
    resize: Option<Resize>,
    format: RSIPixelFormat,
) -> Result<RgbaImage> {
    let mut image = decode_reader(reader.clone(), ImageFormat::Tiff, data, resize, format)?;
    if let Some(icc) = tiff_icc_profile(reader).filter(|x| is_rgb_profile(x)) {
        to_srgb(&mut image, &icc, format);
    }
    Ok(image)
}

/// image クレートで展開する。`data` は、向きの情報を調べるためのファイル全体
fn decode_reader(
    reader: impl BufRead + Seek,
    image_format: ImageFormat,
    data: &[u8],
    resize: Option<Resize>,
    format: RSIPixelFormat,
) -> Result<RgbaImage> {
    let mut decoder = open_decoder(reader, image_format, resize)?;
    let orientation = orientation(&mut decoder, image_format, data);
    let image = DynamicImage::from_decoder(decoder).map_err(to_result)?;
    Ok(finish(image, resize, orientation, format))
}

/// image クレートで、縮小や向きの処理をせずに展開する
#[cfg(feature = "avif-decode")]
pub(crate) fn decode_plain(data: &[u8], image_format: ImageFormat) -> Result<DynamicImage> {
    let decoder = open_decoder(Cursor::new(data), image_format, None)?;
    DynamicImage::from_decoder(decoder).map_err(to_result)
}

/// 上限を設定して image クレートのデコーダーを作り、展開後の大きさを調べる
fn open_decoder<'a>(
    reader: impl BufRead + Seek + 'a,
    image_format: ImageFormat,
    resize: Option<Resize>,
) -> Result<impl ImageDecoder + 'a> {
    let decoder = limited_decoder(reader, image_format)?;
    check_size(decoder.dimensions(), decoder.total_bytes(), resize, max_image_bytes())?;
    Ok(decoder)
}

/// 上限を設定して image クレートのデコーダーを作る
fn limited_decoder<'a>(reader: impl BufRead + Seek + 'a, image_format: ImageFormat) -> Result<impl ImageDecoder + 'a> {
    // image クレートの既定の上限は 512MB のため、指定し直す
    let max_bytes = max_image_bytes();
    let mut limits = Limits::default();
    limits.max_alloc = Some(max_bytes.saturating_add(MAX_WORK_BYTES));
    let mut reader = ImageReader::with_format(reader, image_format);
    reader.limits(limits);
    reader.into_decoder().map_err(to_result)
}

/// RGB の画素に使える ICC プロファイルを取得する。ない場合や読めない場合は None
pub(crate) fn icc_profile(data: &[u8]) -> Option<Vec<u8>> {
    let profile = match guess_format(data).ok()? {
        // image クレートは、デコーダーを作る時点で画素まで展開するため使わない
        #[cfg(feature = "avif-decode")]
        ImageFormat::Avif => AvifFile::parse(data)?.icc_profile()?.to_vec(),
        ImageFormat::Tiff => tiff_icc_profile(Cursor::new(data))?,
        image_format => limited_decoder(Cursor::new(data), image_format).ok()?.icc_profile().ok()??,
    };
    is_rgb_profile(&profile).then_some(profile)
}

/// image クレートは、画素のバイト数をタグの大きさの上限にするため、小さい画像では読めない
fn tiff_icc_profile(reader: impl Read + Seek) -> Option<Vec<u8>> {
    let mut decoder = tiff::decoder::Decoder::new(reader).ok()?;
    decoder.get_tag_u8_vec(tiff::tags::Tag::IccProfile).ok()
}

/// 展開すると RGB になるので、CMYK やグレースケール用のものは使えない
fn is_rgb_profile(profile: &[u8]) -> bool {
    profile.len() > 128 && &profile[16..20] == b"RGB " && &profile[36..40] == b"acsp"
}

/// 縮小と向きの処理をして、画素を `format` で指定した並びにする
fn finish(
    image: DynamicImage,
    resize: Option<Resize>,
    orientation: Orientation,
    format: RSIPixelFormat,
) -> RgbaImage {
    let size = (image.width(), image.height());
    let mut image = transform(image, size, resize, orientation);
    if format == RSIPixelFormat::BGRA {
        swap_red_and_blue(&mut image);
    }
    image
}

/// 1 画素 4 バイトの画像が、上限に収まるかどうかを調べる
#[cfg(feature = "avif-decode")]
pub(crate) fn check_canvas_size(width: u32, height: u32) -> Result<()> {
    let bytes = (width as u64 * height as u64).saturating_mul(4);
    check_size((width, height), bytes, None, max_image_bytes())
}

/// 展開した画像と出力する画像が、上限に収まるかどうかを調べる
fn check_size((width, height): (u32, u32), decoded_bytes: u64, resize: Option<Resize>, max_bytes: u64) -> Result<()> {
    let (width, height) = resize.map_or((width, height), |x| x.target_size(width, height));
    let output_bytes = (width as u64 * height as u64).saturating_mul(4);
    if decoded_bytes > max_bytes || output_bytes > MAX_OUTPUT_BYTES {
        return Err(RSIResult::AllocationFailure);
    }
    Ok(())
}

/// JPEG を展開し、色を sRGB に直す
pub(crate) fn decode_jpeg(data: &[u8], resize: Option<Resize>, format: RSIPixelFormat) -> Result<RgbaImage> {
    let mut image = decode_jpeg_raw(data, resize, format)?;
    if let Some(icc) = icc_profile(data) {
        to_srgb(&mut image, &icc, format);
    }
    Ok(image)
}

/// JPEG を展開する。turbojpeg を使わない場合の処理
#[cfg(not(feature = "turbojpeg"))]
fn decode_jpeg_raw(data: &[u8], resize: Option<Resize>, format: RSIPixelFormat) -> Result<RgbaImage> {
    decode_reader(Cursor::new(data), ImageFormat::Jpeg, data, resize, format)
}

/// JPEG を turbojpeg で展開する。縮小する場合は、必要な大きさまで縮小しながら展開する
#[cfg(feature = "turbojpeg")]
fn decode_jpeg_raw(data: &[u8], resize: Option<Resize>, format: RSIPixelFormat) -> Result<RgbaImage> {
    let mut decompressor = Decompressor::new().map_err(|_| RSIResult::InternalError)?;
    let header = decompressor
        .read_header(data)
        .map_err(|_| RSIResult::HeaderParseFailure)?;
    let size = (header.width as u32, header.height as u32);
    let orientation = jpeg_orientation(data);

    let mut factor = ScalingFactor::ONE;
    if let Some(resize) = resize
        && !header.is_lossless
    {
        let (width, height) = resize.before_orientation(orientation).target_size(size.0, size.1);
        factor = scaling_factor(header.width, header.height, width as usize, height as usize);
        decompressor
            .set_scaling_factor(factor)
            .map_err(|_| RSIResult::InternalError)?;
    }

    // 縮小の計算量を減らすため、縮小する場合はアルファなしで展開する。
    // 以降の処理は色の順番に影響されないので、最初から出力する順番で展開しておく
    let pixel_format = match (resize.is_some(), format) {
        (true, RSIPixelFormat::RGBA) => turbojpeg::PixelFormat::RGB,
        (true, RSIPixelFormat::BGRA) => turbojpeg::PixelFormat::BGR,
        (false, RSIPixelFormat::RGBA) => turbojpeg::PixelFormat::RGBA,
        (false, RSIPixelFormat::BGRA) => turbojpeg::PixelFormat::BGRA,
    };
    let (width, height) = (factor.scale(header.width), factor.scale(header.height));
    let pitch = width * pixel_format.size();
    let bytes = pitch as u64 * height as u64;
    check_size((width as u32, height as u32), bytes, resize, max_image_bytes())?;

    let mut pixels = vec![0u8; bytes as usize];
    let output = turbojpeg::Image {
        pixels: pixels.as_mut_slice(),
        width,
        pitch,
        height,
        format: pixel_format,
    };
    decompressor
        .decompress(data, output)
        .map_err(|_| RSIResult::FrameDecodeFailure)?;

    let (width, height) = (width as u32, height as u32);
    let image = if resize.is_some() {
        image::RgbImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgb8)
    } else {
        RgbaImage::from_raw(width, height, pixels).map(DynamicImage::ImageRgba8)
    }
    .ok_or(RSIResult::InternalError)?;
    Ok(transform(image, size, resize, orientation))
}

/// 縮小後のサイズを下回らない範囲で、最も小さく展開できる縮小率を選ぶ
#[cfg(feature = "turbojpeg")]
fn scaling_factor(width: usize, height: usize, target_width: usize, target_height: usize) -> ScalingFactor {
    Decompressor::supported_scaling_factors()
        .into_iter()
        .filter(|x| {
            let (w, h) = (x.scale(width), x.scale(height));
            w <= width && h <= height && w >= target_width && h >= target_height
        })
        .min_by_key(|x| x.scale(width) * x.scale(height))
        .unwrap_or(ScalingFactor::ONE)
}

/// 向きの情報を取得する。取得できない場合は、そのままの向きとする
#[cfg_attr(not(feature = "avif-decode"), allow(unused_variables))]
pub(crate) fn orientation(decoder: &mut impl ImageDecoder, image_format: ImageFormat, data: &[u8]) -> Orientation {
    match image_format {
        #[cfg(feature = "avif-decode")]
        ImageFormat::Avif => AvifFile::parse(data).map_or(Orientation::NoTransforms, |x| x.orientation()),
        _ => decoder.orientation().unwrap_or(Orientation::NoTransforms),
    }
}

/// 向きを直した後の大きさを求める
pub(crate) fn oriented_size((width, height): (u32, u32), orientation: Orientation) -> (u32, u32) {
    if swaps_size(orientation) { (height, width) } else { (width, height) }
}

/// 向きを直すと縦横が入れ替わるかどうか
fn swaps_size(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH
    )
}

/// Exif の向きを取得する。取得できない場合は、そのままの向きとする
#[cfg(feature = "turbojpeg")]
fn jpeg_orientation(data: &[u8]) -> Orientation {
    image::codecs::jpeg::JpegDecoder::new(Cursor::new(data))
        .and_then(|mut x| x.orientation())
        .unwrap_or(Orientation::NoTransforms)
}

/// 画像を縮小し、向きを直す
///
/// `original_size` は元の画像のサイズ。`image` が縮小しながら展開した画像の場合も、元の縦横比から縮小後のサイズを求める
fn transform(
    mut image: DynamicImage,
    original_size: (u32, u32),
    resize: Option<Resize>,
    orientation: Orientation,
) -> RgbaImage {
    // 回転する画素を減らすため、先に縮小する
    if let Some(resize) = resize {
        let (width, height) = resize
            .before_orientation(orientation)
            .target_size(original_size.0, original_size.1);
        if (width, height) != (image.width(), image.height()) {
            image = image.resize_exact(width, height, resize.filter);
        }
    }
    image.apply_orientation(orientation);
    image.into_rgba8()
}

pub(crate) fn to_result(error: ImageError) -> RSIResult {
    match error {
        ImageError::Unsupported(_) => RSIResult::UnsupportedFormat,
        ImageError::Limits(_) => RSIResult::AllocationFailure,
        ImageError::Decoding(_) | ImageError::IoError(_) => RSIResult::FrameDecodeFailure,
        _ => RSIResult::InternalError,
    }
}

#[cfg(test)]
#[path = "decoder_tests.rs"]
mod tests;
