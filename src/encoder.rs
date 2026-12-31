//! 画素を画像ファイルの形式に圧縮する処理

use crate::decoder::{MAX_OUTPUT_BYTES, copy_to_memory};
use crate::rsimage_common::*;
use crate::webp;
use image::codecs::bmp::BmpEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder, ImageError, ImageResult, RgbaImage};
use std::borrow::Cow;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use tiff::encoder::colortype::{ColorType, RGB8, RGBA8};
use tiff::encoder::compression::DeflateLevel;
use tiff::encoder::{Compression, Predictor, TiffEncoder, TiffValue};
use tiff::tags::{Tag, Type};

/// 圧縮の結果。`RSIDecodeResult` と共通するエラーは、同じ値にする
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RSIEncodeResult {
    Ok = 0,
    /// 引数の誤り
    InvalidInput = -1,
    /// 画素を圧縮できない
    EncodeFailure = -3,
    /// 大きさの上限を超えた、またはメモリを確保できない
    AllocationFailure = -4,
    /// 対応していない形式や設定
    UnsupportedFormat = -5,
    /// 想定外のエラー
    InternalError = -6,
}

pub(crate) type Result<T> = std::result::Result<T, RSIEncodeResult>;

/// 圧縮する画素（1 画素 4 バイト、アルファは色に掛けていない値）。呼び出し中だけ参照する
///
/// 整数の項目は、範囲外の値を受け取っても安全なように、列挙型にせず値を調べてから使う
#[repr(C)]
pub struct RSIPixels {
    pub data: *const u8,

    /// `data` のバイト数
    pub size: usize,
    pub width: u32,
    pub height: u32,

    /// 1 行のバイト数。0 の場合は `width` × 4
    pub stride: usize,

    /// `RSIPixelFormat` の値
    pub format: i32,
}

/// 圧縮の設定。`struct_size` と `format` 以外は、0 の場合に既定値を使う
///
/// 項目を増やす場合は末尾に追加し、`struct_size` が小さい呼び出し元でも動くようにする
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RSIEncodeOptions {
    /// この構造体のバイト数
    pub struct_size: u32,

    /// 1=JPEG、2=PNG、3=WebP、4=AVIF、5=TIFF、6=BMP
    pub format: i32,

    /// 品質（1～100）。JPEG、非可逆の WebP、AVIF で使う。既定値は、JPEG と WebP が 85、AVIF が 75
    pub quality: i32,

    /// 圧縮にかける手間（1=速い ～ 9=小さい）。既定値は 6。可逆の WebP、BMP、TIFF の Deflate 以外では使わない
    pub effort: i32,

    /// 1 の場合は可逆圧縮。WebP で使う。JPEG と AVIF では指定できない
    pub lossless: i32,

    /// JPEG の色差の間引き。0=自動、1=4:4:4、2=4:2:2、3=4:2:0
    pub subsampling: i32,

    /// TIFF の圧縮方法。0=自動（LZW）、1=なし、2=LZW、3=Deflate
    pub compression: i32,

    /// JPEG で、透過している画素の背景にする色（0xAARRGGBB。AA は使わない）。0 の場合は白
    pub background: u32,
}

/// 圧縮したデータ
#[repr(C)]
pub struct RSIEncodedData {
    pub data: *mut u8,
    pub size: usize,
}

/// 画素を圧縮して、画像ファイルの内容をメモリに出力する
///
/// # 引数
/// - `pixels`: 圧縮する画素
/// - `options`: 圧縮の設定
/// - `allocator`: メモリの確保関数（null の場合は `rsimage_alloc` で確保する）
/// - `output`: 結果を格納するポインタ。失敗した場合は、`data` が null になる
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_encode_memory(
    pixels: *const RSIPixels,
    options: *const RSIEncodeOptions,
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIEncodedData,
) -> RSIEncodeResult {
    unsafe {
        export(allocator, output, || {
            let format = Format::read(options)?;
            let pixels = pixels.as_ref().ok_or(RSIEncodeResult::InvalidInput)?;
            encode(&Source::new(pixels)?, format, None)
        })
    }
}

/// `make` で作ったデータを出力する。パニックが起きてもエラーとして返し、呼び出し元のプロセスを終了させない
///
/// # Safety
/// `output` は、null か書き込み可能であること
pub(crate) unsafe fn export<E: From<RSIEncodeResult>>(
    allocator: Option<RSIAllocateFn>,
    output: *mut RSIEncodedData,
    make: impl FnOnce() -> std::result::Result<Vec<u8>, E>,
) -> E {
    if output.is_null() {
        return RSIEncodeResult::InvalidInput.into();
    }
    unsafe { output.write(RSIEncodedData { data: std::ptr::null_mut(), size: 0 }) };

    let result = catch_unwind(AssertUnwindSafe(|| {
        let data = make()?;
        let buffer = unsafe { copy_to_memory(&data, allocator) }.ok_or(RSIEncodeResult::AllocationFailure)?;
        unsafe { output.write(RSIEncodedData { data: buffer, size: data.len() }) };
        Ok(())
    }));
    match result {
        Ok(Ok(())) => RSIEncodeResult::Ok.into(),
        Ok(Err(error)) => error,
        Err(_) => RSIEncodeResult::InternalError.into(),
    }
}

/// JPEG の色差の間引き
#[derive(Clone, Copy)]
pub(crate) enum Subsampling {
    Auto,
    None,
    Horizontal,
    Both,
}

/// 値を調べ終えた、形式と圧縮の設定
pub(crate) enum Format {
    Jpeg { quality: i32, subsampling: Subsampling, optimize: bool, background: [u8; 3] },
    Png(CompressionType),
    WebP { quality: f32, method: i32 },
    WebPLossless,
    #[cfg(feature = "avif-encode")]
    Avif { quality: f32, speed: u8 },
    Tiff(Compression),
    Bmp,
}

impl Format {
    /// 設定を読んで、値を調べる
    ///
    /// # Safety
    /// `options` は、null か、`struct_size` に書かれたバイト数を読み取り可能であること
    pub(crate) unsafe fn read(options: *const RSIEncodeOptions) -> Result<Self> {
        // 小さい構造体の範囲外を読まないように、先に大きさだけを調べる
        if options.is_null()
            || (unsafe { (&raw const (*options).struct_size).read() } as usize) < size_of::<RSIEncodeOptions>()
        {
            return Err(RSIEncodeResult::InvalidInput);
        }
        Self::new(unsafe { &*options })
    }

    fn new(options: &RSIEncodeOptions) -> Result<Self> {
        let RSIEncodeOptions { quality, effort, lossless, subsampling, compression, background, .. } = *options;
        if !(0..=100).contains(&quality)
            || !(0..=9).contains(&effort)
            || !(0..=1).contains(&lossless)
            || !(0..=3).contains(&subsampling)
            || !(0..=3).contains(&compression)
        {
            return Err(RSIEncodeResult::InvalidInput);
        }
        // AVIF は、同じ値でもほかの形式より画質が高い
        let default_quality = if options.format == 4 { 75 } else { 85 };
        let quality = if quality == 0 { default_quality } else { quality };
        let effort = if effort == 0 { 6 } else { effort };

        match options.format {
            1 | 4 if lossless == 1 => Err(RSIEncodeResult::UnsupportedFormat),
            1 => Ok(Self::Jpeg {
                quality,
                subsampling: match subsampling {
                    0 => Subsampling::Auto,
                    1 => Subsampling::None,
                    // image クレートは、間引きに対応していない
                    _ if cfg!(not(feature = "turbojpeg")) => return Err(RSIEncodeResult::UnsupportedFormat),
                    2 => Subsampling::Horizontal,
                    _ => Subsampling::Both,
                },
                optimize: effort >= 4,
                background: match background {
                    0 => [255; 3],
                    color => [(color >> 16) as u8, (color >> 8) as u8, color as u8],
                },
            }),
            2 => Ok(Self::Png(match effort {
                1 => CompressionType::Fast,
                level => CompressionType::Level(level as u8),
            })),
            3 if lossless == 1 => Ok(Self::WebPLossless),
            // 既定値の 6 が、libwebp の既定値（4）になるようにする
            3 => Ok(Self::WebP { quality: quality as f32, method: [0, 1, 2, 3, 3, 4, 5, 6, 6][effort as usize - 1] }),
            // speed は、値が大きいほど速い。3 以下は時間がかかるだけで、ほとんど小さくならない
            #[cfg(feature = "avif-encode")]
            4 => Ok(Self::Avif { quality: quality as f32, speed: [10, 9, 8, 8, 7, 6, 5, 4, 3][effort as usize - 1] }),
            5 => Ok(Self::Tiff(match compression {
                1 => Compression::Uncompressed,
                3 => Compression::Deflate(match effort {
                    1..=3 => DeflateLevel::Fast,
                    4..=6 => DeflateLevel::Balanced,
                    _ => DeflateLevel::Best,
                }),
                _ => Compression::Lzw,
            })),
            6 => Ok(Self::Bmp),
            _ => Err(RSIEncodeResult::UnsupportedFormat),
        }
    }

    /// ICC プロファイルを付けられるかどうか。付けられない形式では、`encode` は指定されたプロファイルを無視する
    pub(crate) fn supports_icc(&self) -> bool {
        match self {
            Self::Bmp => false,
            #[cfg(feature = "avif-encode")]
            Self::Avif { .. } => false,
            _ => true,
        }
    }

    /// 縦と横の上限
    fn max_side(&self) -> u32 {
        match self {
            Self::Jpeg { .. } => 65500, // libjpeg-turbo の上限
            Self::WebP { .. } | Self::WebPLossless => 16383, // libwebp の上限。超えると、開けないソフトがある
            #[cfg(feature = "avif-encode")]
            Self::Avif { .. } => 65535,   // AV1 の上限
            _ => u32::MAX,
        }
    }
}

/// 値を調べ終えた、圧縮する画素
pub(crate) struct Source<'a> {
    /// 最後の行は、`stride` に満たない場合がある
    data: &'a [u8],
    width: u32,
    height: u32,
    stride: usize,
    bgra: bool,
}

impl<'a> From<&'a RgbaImage> for Source<'a> {
    fn from(image: &'a RgbaImage) -> Self {
        let (width, height) = image.dimensions();
        Self { data: image.as_raw(), width, height, stride: width as usize * 4, bgra: false }
    }
}

impl<'a> Source<'a> {
    /// # Safety
    /// `pixels.data` は `pixels.size` バイト読み取り可能であること
    unsafe fn new(pixels: &RSIPixels) -> Result<Self> {
        let RSIPixels { data, size, width, height, stride, format } = *pixels;
        if data.is_null() || width == 0 || height == 0 || !(0..=1).contains(&format) {
            return Err(RSIEncodeResult::InvalidInput);
        }
        if (width as u64 * height as u64).saturating_mul(4) > MAX_OUTPUT_BYTES {
            return Err(RSIEncodeResult::AllocationFailure);
        }

        let row = width as usize * 4;
        let stride = if stride == 0 { row } else { stride };
        let required = stride.checked_mul(height as usize - 1).and_then(|x| x.checked_add(row));
        match required {
            Some(required) if stride >= row && required <= size && required <= isize::MAX as usize => {
                let data = unsafe { std::slice::from_raw_parts(data, required) };
                Ok(Self { data, width, height, stride, bgra: format == RSIPixelFormat::BGRA as i32 })
            }
            _ => Err(RSIEncodeResult::InvalidInput),
        }
    }

    /// 行の間の余白を除いて、画素を順に返す
    fn pixels(&self) -> impl Iterator<Item = &'a [u8; 4]> {
        let row = self.width as usize * 4;
        self.data.chunks(self.stride).flat_map(move |x| x[..row].as_chunks::<4>().0)
    }

    fn is_opaque(&self) -> bool {
        self.pixels().all(|x| x[3] == 255)
    }

    /// RGB か RGBA（`N` = 3 か 4）の画素を作る。`convert` には、RGBA の順に直した画素を渡す
    fn convert<const N: usize>(&self, convert: impl Fn([u8; 4]) -> [u8; N]) -> Result<Vec<u8>> {
        let size = self.width as usize * self.height as usize * N;
        let mut output = vec![];
        output.try_reserve_exact(size).map_err(|_| RSIEncodeResult::AllocationFailure)?;
        for &[a, b, c, alpha] in self.pixels() {
            output.extend(convert(if self.bgra { [c, b, a, alpha] } else { [a, b, c, alpha] }));
        }
        Ok(output)
    }

    /// 透過がない場合は RGB、ある場合は RGBA の、余白のない画素を作る
    fn to_plain(&self) -> Result<(Cow<'a, [u8]>, ExtendedColorType)> {
        if self.is_opaque() {
            let pixels = self.convert(|[r, g, b, _]| [r, g, b])?;
            Ok((pixels.into(), ExtendedColorType::Rgb8))
        } else {
            Ok((self.to_rgba()?, ExtendedColorType::Rgba8))
        }
    }

    /// RGBA の、余白のない画素を作る
    fn to_rgba(&self) -> Result<Cow<'a, [u8]>> {
        if !self.bgra && self.stride == self.width as usize * 4 {
            Ok(self.data.into())
        } else {
            Ok(self.convert(|x| x)?.into())
        }
    }
}

/// ICC プロファイルを付けて圧縮する。BMP と AVIF には付けられないため、無視する
pub(crate) fn encode(source: &Source, format: Format, icc: Option<&[u8]>) -> Result<Vec<u8>> {
    if source.width.max(source.height) > format.max_side() {
        return Err(RSIEncodeResult::AllocationFailure);
    }
    if let Format::Jpeg { quality, subsampling, optimize, background } = format {
        let data = encode_jpeg(source, quality, subsampling, optimize, background)?;
        return match icc {
            Some(icc) => add_jpeg_icc(&data, icc),
            None => Ok(data),
        };
    }
    #[cfg(feature = "avif-encode")]
    if let Format::Avif { quality, speed } = format {
        return encode_avif(source, quality, speed);
    }

    let (pixels, color) = source.to_plain()?;
    let (width, height) = (source.width, source.height);
    let mut output = vec![];
    match format {
        Format::Png(compression) => {
            let encoder = PngEncoder::new_with_quality(&mut output, compression, FilterType::Adaptive);
            write_with_icc(encoder, icc, &pixels, width, height, color)
        }
        Format::WebPLossless => {
            write_with_icc(WebPEncoder::new_lossless(&mut output), icc, &pixels, width, height, color)
        }
        Format::WebP { quality, method } => {
            return webp::encode(&pixels, width, height, color == ExtendedColorType::Rgba8, quality, method, icc);
        }
        Format::Bmp => BmpEncoder::new(&mut output).write_image(&pixels, width, height, color),
        Format::Tiff(compression) => {
            return match color {
                ExtendedColorType::Rgb8 => encode_tiff::<RGB8>(&pixels, width, height, compression, false, icc),
                _ => encode_tiff::<RGBA8>(&pixels, width, height, compression, true, icc),
            }
            .map_err(|_| RSIEncodeResult::EncodeFailure);
        }
        Format::Jpeg { .. } => unreachable!(),
        #[cfg(feature = "avif-encode")]
        Format::Avif { .. } => unreachable!(),
    }
    .map_err(|_| RSIEncodeResult::EncodeFailure)?;
    Ok(output)
}

fn write_with_icc(
    mut encoder: impl ImageEncoder,
    icc: Option<&[u8]>,
    pixels: &[u8],
    width: u32,
    height: u32,
    color: ExtendedColorType,
) -> ImageResult<()> {
    if let Some(icc) = icc {
        encoder.set_icc_profile(icc.to_vec()).map_err(ImageError::Unsupported)?;
    }
    encoder.write_image(pixels, width, height, color)
}

/// 透過している画素を、背景の色と合成した RGB の画素を作る
fn blend(source: &Source, background: [u8; 3]) -> Result<Vec<u8>> {
    source.convert(|[r, g, b, alpha]| {
        let blend = |color: u8, back: u8| {
            ((color as u32 * alpha as u32 + back as u32 * (255 - alpha as u32) + 127) / 255) as u8
        };
        [blend(r, background[0]), blend(g, background[1]), blend(b, background[2])]
    })
}

#[cfg(feature = "turbojpeg")]
fn encode_jpeg(
    source: &Source,
    quality: i32,
    subsampling: Subsampling,
    optimize: bool,
    background: [u8; 3],
) -> Result<Vec<u8>> {
    use turbojpeg::{Compressor, Image, PixelFormat, Subsamp};

    // 透過がない場合は、元の画素をそのまま渡す
    let (width, height) = (source.width as usize, source.height as usize);
    let blended;
    let image = if source.is_opaque() {
        let format = if source.bgra { PixelFormat::BGRA } else { PixelFormat::RGBA };
        Image { pixels: source.data, width, pitch: source.stride, height, format }
    } else {
        blended = blend(source, background)?;
        Image { pixels: blended.as_slice(), width, pitch: width * 3, height, format: PixelFormat::RGB }
    };
    let subsampling = match subsampling {
        // 高い品質を指定した場合は、色のにじみも避ける
        Subsampling::Auto if quality >= 90 => Subsamp::None,
        Subsampling::Auto | Subsampling::Both => Subsamp::Sub2x2,
        Subsampling::Horizontal => Subsamp::Sub2x1,
        Subsampling::None => Subsamp::None,
    };

    let compress = || {
        let mut compressor = Compressor::new()?;
        compressor.set_quality(quality)?;
        compressor.set_subsamp(subsampling)?;
        compressor.set_optimize(optimize)?;
        compressor.compress_to_vec(image)
    };
    compress().map_err(|_: turbojpeg::Error| RSIEncodeResult::EncodeFailure)
}

/// turbojpeg を使わない場合の処理。image クレートは品質だけを指定でき、色差は間引かない
#[cfg(not(feature = "turbojpeg"))]
fn encode_jpeg(
    source: &Source,
    quality: i32,
    _subsampling: Subsampling,
    _optimize: bool,
    background: [u8; 3],
) -> Result<Vec<u8>> {
    let pixels = blend(source, background)?;
    let mut output = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut output, quality as u8)
        .write_image(&pixels, source.width, source.height, ExtendedColorType::Rgb8)
        .map_err(|_| RSIEncodeResult::EncodeFailure)?;
    Ok(output)
}

/// AVIF に圧縮する。階調の境目が目立たないように、10 ビットで圧縮する
///
/// 透過がない場合も RGBA で渡す（ravif がアルファを省く）。RGB 用の関数も使ったり、呼び出しを複数に分けたりすると、
/// AV1 の処理が重複して組み込まれ、DLL が 1MB 以上大きくなる
#[cfg(feature = "avif-encode")]
#[inline(never)]
fn encode_avif(source: &Source, quality: f32, speed: u8) -> Result<Vec<u8>> {
    use ravif::{BitDepth, Encoder, Img, RGBA8};

    let pixels = source.to_rgba()?;
    // RGBA8 は、u8 が 4 つ並ぶだけの構造体
    let pixels = unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast::<RGBA8>(), pixels.len() / 4) };
    Encoder::new()
        .with_quality(quality)
        .with_alpha_quality(quality)
        .with_speed(speed)
        .with_bit_depth(BitDepth::Ten)
        .encode_rgba(Img::new(pixels, source.width as usize, source.height as usize))
        .map(|x| x.avif_file)
        .map_err(|_| RSIEncodeResult::EncodeFailure)
}

/// JPEG に ICC プロファイルを付ける。1 つの区画に入る大きさに限りがあるため、分けて書き込む
fn add_jpeg_icc(jpeg: &[u8], icc: &[u8]) -> Result<Vec<u8>> {
    const MAX_CHUNK: usize = 65535 - 2 - 14;
    let count = u8::try_from(icc.len().div_ceil(MAX_CHUNK)).map_err(|_| RSIEncodeResult::EncodeFailure)?;

    // JFIF の区画（APP0）は先頭に置く決まりなので、その後ろに入れる
    let position = match jpeg {
        [_, _, 0xFF, 0xE0, high, low, ..] => 4 + u16::from_be_bytes([*high, *low]) as usize,
        _ => 2,
    };
    let (head, tail) = jpeg.split_at_checked(position).ok_or(RSIEncodeResult::InternalError)?;
    let mut output = Vec::with_capacity(jpeg.len() + icc.len() + count as usize * 18);
    output.extend(head);
    for (chunk, number) in icc.chunks(MAX_CHUNK).zip(1u8..=255) {
        output.extend([0xFF, 0xE2]);
        output.extend((chunk.len() as u16 + 16).to_be_bytes());
        output.extend(b"ICC_PROFILE\0");
        output.extend([number, count]);
        output.extend(chunk);
    }
    output.extend(tail);
    Ok(output)
}

/// TIFF に書き込む ICC プロファイル。仕様で決められた型（UNDEFINED）にする
struct TiffIcc<'a>(&'a [u8]);

impl TiffValue for TiffIcc<'_> {
    const BYTE_LEN: u8 = 1;
    const FIELD_TYPE: Type = Type::UNDEFINED;

    fn count(&self) -> usize {
        self.0.len()
    }

    fn data(&self) -> Cow<'_, [u8]> {
        self.0.into()
    }
}

/// image クレートは TIFF の圧縮方法を選べないため、tiff クレートを直接使う
fn encode_tiff<C: ColorType<Inner = u8>>(
    pixels: &[u8],
    width: u32,
    height: u32,
    compression: Compression,
    alpha: bool,
    icc: Option<&[u8]>,
) -> tiff::TiffResult<Vec<u8>> {
    let predictor = match compression {
        Compression::Uncompressed => Predictor::None,
        _ => Predictor::Horizontal,
    };
    let mut output = Cursor::new(vec![]);
    let mut encoder = TiffEncoder::new(&mut output)?.with_compression(compression).with_predictor(predictor);
    let mut image = encoder.new_image::<C>(width, height)?;
    if alpha {
        // 4 つ目の値が、色に掛けていないアルファであることを示す
        image.encoder().write_tag(Tag::ExtraSamples, &[2u16][..])?;
    }
    if let Some(icc) = icc {
        image.encoder().write_tag(Tag::IccProfile, TiffIcc(icc))?;
    }
    image.write_data(pixels)?;
    Ok(output.into_inner())
}

#[cfg(test)]
#[path = "encoder_tests.rs"]
mod tests;
