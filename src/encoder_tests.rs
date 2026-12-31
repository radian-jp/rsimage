use super::*;
use crate::decoder::{decode, guess_format};
use image::{ImageFormat, Rgba, RgbaImage};
use std::ptr::{null, null_mut};

const JPEG: i32 = 1;
const PNG: i32 = 2;
const WEBP: i32 = 3;
const TIFF: i32 = 5;
const BMP: i32 = 6;

fn options(format: i32) -> RSIEncodeOptions {
    RSIEncodeOptions {
        struct_size: size_of::<RSIEncodeOptions>() as u32,
        format,
        quality: 0,
        effort: 0,
        lossless: (format == WEBP) as i32,
        subsampling: 0,
        compression: 0,
        background: 0,
    }
}

fn pixels(data: &[u8], width: u32, height: u32) -> RSIPixels {
    RSIPixels { data: data.as_ptr(), size: data.len(), width, height, stride: 0, format: 0 }
}

fn run(pixels: &RSIPixels, options: &RSIEncodeOptions) -> Result<Vec<u8>> {
    let mut output = RSIEncodedData { data: 1 as *mut u8, size: 1 };
    let result = rsimage_encode_memory(pixels, options, None, &mut output);
    if result != RSIEncodeResult::Ok {
        assert!(output.data.is_null() && output.size == 0);
        return Err(result);
    }
    let data = unsafe { std::slice::from_raw_parts(output.data, output.size) }.to_vec();
    rsimage_free(output.data);
    Ok(data)
}

fn run_image(image: &RgbaImage, options: &RSIEncodeOptions) -> Vec<u8> {
    run(&pixels(image.as_raw(), image.width(), image.height()), options).unwrap()
}

fn open(data: &[u8]) -> RgbaImage {
    decode(data, None, RSIPixelFormat::RGBA).unwrap()
}

/// 色がなめらかに変わる画像。`alpha` が true の場合は、横方向に透過も変わる
fn gradient(width: u32, height: u32, alpha: bool) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        Rgba([(x * 3) as u8, (y * 5) as u8, (x + y) as u8, if alpha { (x * 4) as u8 } else { 255 }])
    })
}

/// 画素を BGRA に並べ替え、各行の後ろに余白を付ける（最後の行には付けない）
fn padded_bgra(image: &RgbaImage, padding: usize) -> (Vec<u8>, usize) {
    let mut data = vec![];
    for row in image.rows() {
        for Rgba([r, g, b, a]) in row {
            data.extend([*b, *g, *r, *a]);
        }
        data.extend(std::iter::repeat_n(7, padding));
    }
    data.truncate(data.len() - padding);
    (data, image.width() as usize * 4 + padding)
}

fn max_difference(a: &RgbaImage, b: &RgbaImage) -> u8 {
    assert_eq!(a.dimensions(), b.dimensions());
    a.as_raw().iter().zip(b.as_raw()).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

#[test]
fn lossless_formats_keep_pixels() {
    for (format, expected) in [
        (PNG, ImageFormat::Png),
        (WEBP, ImageFormat::WebP),
        (TIFF, ImageFormat::Tiff),
        (BMP, ImageFormat::Bmp),
    ] {
        for alpha in [false, true] {
            let image = gradient(61, 37, alpha);
            for effort in [0, 1, 5, 9] {
                let data = run_image(&image, &RSIEncodeOptions { effort, ..options(format) });
                assert_eq!(guess_format(&data).unwrap(), expected);
                assert_eq!(open(&data), image, "{expected:?} alpha={alpha} effort={effort}");
            }

            let (bgra, stride) = padded_bgra(&image, 12);
            let source = RSIPixels { stride, format: 1, ..pixels(&bgra, 61, 37) };
            assert_eq!(open(&run(&source, &options(format)).unwrap()), image, "{expected:?} BGRA");
        }
    }
}

#[test]
fn opaque_image_has_no_alpha_channel() {
    let color = |data: &[u8]| image::load_from_memory(data).unwrap().color();
    for format in [PNG, WEBP, TIFF, BMP] {
        assert_eq!(color(&run_image(&gradient(20, 20, false), &options(format))), image::ColorType::Rgb8);
        assert_eq!(color(&run_image(&gradient(20, 20, true), &options(format))), image::ColorType::Rgba8);
    }
}

#[test]
fn tiff_compression() {
    let image = gradient(300, 200, true);
    let mut sizes = vec![];
    for (compression, expected) in [(0, 5), (1, 1), (2, 5), (3, 8)] {
        let data = run_image(&image, &RSIEncodeOptions { compression, ..options(TIFF) });
        assert_eq!(open(&data), image);

        let mut decoder = tiff::decoder::Decoder::new(Cursor::new(&data)).unwrap();
        assert_eq!(decoder.get_tag_u32(Tag::Compression).unwrap(), expected);
        assert_eq!(decoder.get_tag_u32(Tag::ExtraSamples).unwrap(), 2);
        sizes.push(data.len());
    }
    assert!(sizes[2] < sizes[1] && sizes[3] < sizes[1], "{sizes:?}");
}

#[test]
fn jpeg_round_trip() {
    let image = gradient(64, 40, false);
    let high = RSIEncodeOptions { quality: 95, ..options(JPEG) };
    let data = run_image(&image, &high);
    assert_eq!(guess_format(&data).unwrap(), ImageFormat::Jpeg);
    assert!(max_difference(&open(&data), &image) < 16);

    // 並びと余白が違っても、同じ画像になる
    let (bgra, stride) = padded_bgra(&image, 20);
    let source = RSIPixels { stride, format: 1, ..pixels(&bgra, 64, 40) };
    assert_eq!(run(&source, &high).unwrap(), data);

    let low = run_image(&image, &RSIEncodeOptions { quality: 20, ..options(JPEG) });
    assert!(low.len() < data.len());
}

#[test]
fn jpeg_settings() {
    let image = gradient(64, 40, false);
    let subsampling = |quality, subsampling| {
        let data = run_image(&image, &RSIEncodeOptions { quality, subsampling, ..options(JPEG) });
        turbojpeg::read_header(&data).unwrap().subsamp
    };
    assert_eq!(subsampling(0, 0), Subsamp::Sub2x2);
    assert_eq!(subsampling(90, 0), Subsamp::None);
    assert_eq!(subsampling(50, 1), Subsamp::None);
    assert_eq!(subsampling(50, 2), Subsamp::Sub2x1);
    assert_eq!(subsampling(95, 3), Subsamp::Sub2x2);

    // 手間をかけると、画素は同じまま小さくなる
    let fast = run_image(&image, &RSIEncodeOptions { effort: 1, ..options(JPEG) });
    let small = run_image(&image, &options(JPEG));
    assert!(small.len() < fast.len());
    assert_eq!(open(&small), open(&fast));
}

#[test]
fn jpeg_background() {
    let near = |alpha, background, expected: [u8; 3]| {
        let image = RgbaImage::from_pixel(16, 16, Rgba([255, 0, 0, alpha]));
        let data = run_image(&image, &RSIEncodeOptions { background, quality: 100, ..options(JPEG) });
        let [r, g, b, _] = open(&data).get_pixel(8, 8).0;
        for (actual, expected) in [r, g, b].into_iter().zip(expected) {
            assert!(actual.abs_diff(expected) <= 3, "{:?} {expected:?}", [r, g, b]);
        }
    };
    near(0, 0, [255, 255, 255]);
    near(0, 0xFF00_0000, [0, 0, 0]);
    near(0, 0xFF10_80F0, [0x10, 0x80, 0xF0]);
    near(128, 0, [255, 127, 127]);
    near(255, 0xFF00_00FF, [255, 0, 0]);
}

#[test]
fn invalid_pixels() {
    let data = [255u8; 4 * 4 * 4];
    let valid = || pixels(&data, 4, 4);
    let png = options(PNG);
    assert!(run(&valid(), &png).is_ok());
    for source in [
        RSIPixels { data: null(), ..valid() },
        RSIPixels { width: 0, ..valid() },
        RSIPixels { height: 0, ..valid() },
        RSIPixels { size: 63, ..valid() },
        RSIPixels { height: 5, ..valid() },
        RSIPixels { stride: 15, ..valid() },
        RSIPixels { stride: 17, ..valid() },
        RSIPixels { stride: usize::MAX, ..valid() },
        RSIPixels { format: 2, ..valid() },
        RSIPixels { format: -1, ..valid() },
    ] {
        assert_eq!(run(&source, &png), Err(RSIEncodeResult::InvalidInput));
    }

    // 読み取る前に、大きさの上限を調べる
    let huge = RSIPixels { width: u32::MAX, height: u32::MAX, size: usize::MAX, ..valid() };
    assert_eq!(run(&huge, &png), Err(RSIEncodeResult::AllocationFailure));

    let mut output = RSIEncodedData { data: null_mut(), size: 0 };
    let invalid = RSIEncodeResult::InvalidInput;
    assert_eq!(rsimage_encode_memory(null(), &png, None, &mut output), invalid);
    assert_eq!(rsimage_encode_memory(&valid(), null(), None, &mut output), invalid);
    assert_eq!(rsimage_encode_memory(&valid(), &png, None, null_mut()), invalid);
}

#[test]
fn invalid_options() {
    let data = [255u8; 4 * 4 * 4];
    let result = |options: RSIEncodeOptions| run(&pixels(&data, 4, 4), &options).unwrap_err();
    let png = options(PNG);
    for options in [
        RSIEncodeOptions { struct_size: 0, ..png },
        RSIEncodeOptions { struct_size: png.struct_size - 4, ..png },
        RSIEncodeOptions { quality: 101, ..png },
        RSIEncodeOptions { quality: -1, ..png },
        RSIEncodeOptions { effort: 10, ..png },
        RSIEncodeOptions { lossless: 2, ..png },
        RSIEncodeOptions { subsampling: 4, ..png },
        RSIEncodeOptions { compression: 4, ..png },
    ] {
        assert_eq!(result(options), RSIEncodeResult::InvalidInput);
    }
    for options in [
        options(0),
        options(4),
        options(7),
        RSIEncodeOptions { lossless: 0, ..options(WEBP) },
        RSIEncodeOptions { lossless: 1, ..options(JPEG) },
    ] {
        assert_eq!(result(options), RSIEncodeResult::UnsupportedFormat);
    }

    // 項目が増えた、新しい構造体も受け取れる
    let newer = RSIEncodeOptions { struct_size: png.struct_size + 8, ..png };
    assert!(run(&pixels(&data, 4, 4), &newer).is_ok());
}

#[test]
fn side_limits() {
    for (format, limit) in [(WEBP, 16383), (JPEG, 65500)] {
        let data = vec![255u8; (limit as usize + 1) * 4];
        assert_eq!(open(&run(&pixels(&data, limit, 1), &options(format)).unwrap()).dimensions(), (limit, 1));
        let result = run(&pixels(&data, limit + 1, 1), &options(format));
        assert_eq!(result, Err(RSIEncodeResult::AllocationFailure));
    }
}

#[test]
fn custom_allocator() {
    extern "system" fn fail(_: usize) -> *mut u8 {
        null_mut()
    }
    extern "system" fn leak(size: usize) -> *mut u8 {
        Box::leak(vec![0u8; size].into_boxed_slice()).as_mut_ptr()
    }

    let image = gradient(10, 10, true);
    let source = pixels(image.as_raw(), 10, 10);
    let mut output = RSIEncodedData { data: null_mut(), size: 0 };
    let result = rsimage_encode_memory(&source, &options(PNG), Some(fail), &mut output);
    assert_eq!(result, RSIEncodeResult::AllocationFailure);

    let result = rsimage_encode_memory(&source, &options(PNG), Some(leak), &mut output);
    assert_eq!(result, RSIEncodeResult::Ok);
    let data = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(output.data, output.size)) };
    assert_eq!(open(&data), image);
}
