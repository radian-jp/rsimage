use super::*;
use crate::encoder::Source;
use crate::rsimage_free;
use image::{ImageFormat, Rgba, RgbaImage};
use moxcms::ColorProfile;
use std::ptr::{null, null_mut};

const JPEG: i32 = 1;
const PNG: i32 = 2;
const WEBP: i32 = 3;
const AVIF: i32 = 4;
const TIFF: i32 = 5;
const BMP: i32 = 6;

fn options(format: i32) -> RSIEncodeOptions {
    RSIEncodeOptions {
        struct_size: size_of::<RSIEncodeOptions>() as u32,
        format,
        quality: 95,
        effort: 1,
        lossless: (format == WEBP) as i32,
        subsampling: 0,
        compression: 0,
        background: 0,
    }
}

/// テスト用の元のファイルを作る
fn file(image: &RgbaImage, format: i32, icc: Option<&[u8]>) -> Vec<u8> {
    encode(&Source::from(image), unsafe { Format::read(&options(format)) }.unwrap(), icc).unwrap()
}

fn run(data: &[u8], size: (u32, u32), options: &RSIEncodeOptions) -> Result<Vec<u8>> {
    let mut output = RSIEncodedData { data: 1 as *mut u8, size: 1 };
    let result = rsimage_convert_memory(data.as_ptr(), data.len(), size.0, size.1, 1, options, None, &mut output);
    if result != RSIResult::Ok {
        assert!(output.data.is_null() && output.size == 0);
        return Err(result);
    }
    let data = unsafe { std::slice::from_raw_parts(output.data, output.size) }.to_vec();
    rsimage_free(output.data);
    Ok(data)
}

fn open(data: &[u8]) -> RgbaImage {
    decode_raw(data, None, RSIPixelFormat::RGBA).unwrap()
}

fn assert_near(actual: Rgba<u8>, expected: [u8; 4]) {
    let near = actual.0.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 3);
    assert!(near, "{actual:?} {expected:?}");
}

fn display_p3() -> Vec<u8> {
    ColorProfile::new_display_p3().encode().unwrap()
}

#[test]
fn icc_is_kept_between_all_formats() {
    let icc = display_p3();
    let image = RgbaImage::from_pixel(40, 20, Rgba([200, 50, 50, 255]));
    for from in [JPEG, PNG, WEBP, TIFF] {
        let source = file(&image, from, Some(&icc));
        assert_eq!(icc_profile(&source).as_ref(), Some(&icc), "source {from}");
        for to in [JPEG, PNG, WEBP, TIFF] {
            let data = run(&source, (0, 0), &options(to)).unwrap();
            assert_eq!(icc_profile(&data).as_ref(), Some(&icc), "{from} -> {to}");
            // 色の意味はプロファイルが表すので、画素の値は変えない
            assert_near(*open(&data).get_pixel(20, 10), [200, 50, 50, 255]);
        }
    }
}

#[test]
fn icc_is_kept_in_lossy_webp() {
    let lossy = RSIEncodeOptions { lossless: 0, ..options(WEBP) };
    // 長さが奇数のプロファイルも、正しく書き込む
    for length in [0, 1] {
        let mut icc = display_p3();
        icc.extend(vec![0; length]);
        for alpha in [255, 100] {
            let image = RgbaImage::from_pixel(41, 20, Rgba([200, 50, 50, alpha]));
            let data = run(&file(&image, PNG, Some(&icc)), (0, 0), &lossy).unwrap();
            assert_eq!(icc_profile(&data).as_ref(), Some(&icc));
            let decoded = open(&data);
            assert_eq!(decoded.dimensions(), (41, 20));
            assert_near(*decoded.get_pixel(20, 10), [200, 50, 50, alpha]);
        }
    }
}

#[cfg(all(feature = "avif-encode", feature = "avif-decode"))]
#[test]
fn avif_is_converted_to_srgb() {
    let image = RgbaImage::from_pixel(40, 20, Rgba([200, 50, 50, 255]));
    let data = run(&file(&image, PNG, Some(&display_p3())), (0, 0), &options(AVIF)).unwrap();
    assert_eq!(icc_profile(&data), None);
    assert_near(*open(&data).get_pixel(20, 10), [218, 24, 40, 255]);
}

#[test]
fn bmp_is_converted_to_srgb() {
    let icc = display_p3();
    let image = RgbaImage::from_pixel(40, 20, Rgba([200, 50, 50, 100]));
    let data = run(&file(&image, PNG, Some(&icc)), (0, 0), &options(BMP)).unwrap();
    // Display P3 と sRGB の定義から計算した値
    assert_near(*open(&data).get_pixel(20, 10), [218, 24, 40, 100]);

    let data = run(&file(&image, PNG, None), (0, 0), &options(BMP)).unwrap();
    assert_eq!(open(&data), image);
}

/// JPEG の 1 つの区画に入らない大きさのプロファイル
#[test]
fn large_icc() {
    let mut icc = display_p3();
    icc.extend((0..200_000u32).map(|x| (x % 251) as u8));
    let size = (icc.len() as u32).to_be_bytes();
    icc[..4].copy_from_slice(&size);

    let image = RgbaImage::from_pixel(16, 16, Rgba([10, 20, 30, 255]));
    let source = file(&image, PNG, Some(&icc));
    for to in [JPEG, PNG, WEBP, TIFF] {
        let data = run(&source, (0, 0), &options(to)).unwrap();
        assert!(icc_profile(&data).as_ref() == Some(&icc), "{to}");
        assert_near(*open(&data).get_pixel(8, 8), [10, 20, 30, 255]);
    }

    // JPEG に入れられるのは 255 区画まで
    icc.resize(17_000_000, 0);
    let options = unsafe { Format::read(&options(JPEG)) }.unwrap();
    assert_eq!(encode(&Source::from(&image), options, Some(&icc)), Err(RSIResult::EncodeFailure));
}

/// RGB の画素に使えないプロファイルや、壊れているプロファイルは引き継がない
#[test]
fn unusable_icc_is_dropped() {
    let gray = ColorProfile::new_gray_with_gamma(2.2).encode().unwrap();
    let mut cmyk = display_p3();
    cmyk[16..20].copy_from_slice(b"CMYK");
    let image = RgbaImage::from_pixel(16, 16, Rgba([10, 20, 30, 255]));
    for icc in [&gray[..], &cmyk, b"broken"] {
        for to in [PNG, BMP] {
            let data = run(&file(&image, PNG, Some(icc)), (0, 0), &options(to)).unwrap();
            assert_eq!(icc_profile(&data), None);
            assert_eq!(open(&data), image);
        }
    }

    // 先頭だけが正しい場合も、BMP への変換は失敗しない
    let broken = &display_p3()[..140];
    let data = run(&file(&image, PNG, Some(broken)), (0, 0), &options(BMP)).unwrap();
    assert_eq!(open(&data), image);
}

#[test]
fn resizes_and_rotates() {
    // 左半分が赤、右半分が青
    let image = RgbaImage::from_fn(400, 200, |x, _| Rgba(if x < 200 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }));
    let icc = display_p3();
    let jpeg = file(&image, JPEG, Some(&icc));
    // 時計回りに 90 度回転する Exif を付ける
    let exif = b"\xFF\xE1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let source = [&jpeg[..2], exif, &jpeg[2..]].concat();

    for (size, expected) in [((0, 0), (200, 400)), ((100, 100), (50, 100)), ((1000, 1000), (200, 400))] {
        // もう一度変換しても、二重に回転しない
        let once = run(&source, size, &options(JPEG)).unwrap();
        let twice = run(&once, (0, 0), &options(PNG)).unwrap();
        for data in [once, twice] {
            let image = open(&data);
            assert_eq!(image.dimensions(), expected);
            assert_near(*image.get_pixel(expected.0 / 2, expected.1 / 4), [254, 0, 0, 255]);
            assert_near(*image.get_pixel(expected.0 / 2, expected.1 * 3 / 4), [0, 0, 254, 255]);
            assert_eq!(icc_profile(&data).as_ref(), Some(&icc));
        }
    }
}

#[test]
fn output_format() {
    let source = file(&RgbaImage::from_pixel(16, 16, Rgba([10, 20, 30, 100])), PNG, None);
    for (to, expected) in [
        (JPEG, ImageFormat::Jpeg),
        (PNG, ImageFormat::Png),
        (WEBP, ImageFormat::WebP),
        #[cfg(feature = "avif-encode")]
        (AVIF, ImageFormat::Avif),
        (TIFF, ImageFormat::Tiff),
        (BMP, ImageFormat::Bmp),
    ] {
        let data = run(&source, (0, 0), &options(to)).unwrap();
        assert_eq!(image::guess_format(&data).unwrap(), expected);
        assert_eq!(icc_profile(&data), None);
    }
}

#[test]
fn errors() {
    use RSIResult::*;
    let png = file(&RgbaImage::new(64, 64), PNG, None);
    let valid = options(PNG);

    assert_eq!(run(b"unknown data", (0, 0), &valid), Err(UnsupportedFormat));
    assert_eq!(run(b"%PDF-1.7", (0, 0), &valid), Err(UnsupportedFormat));
    assert_eq!(run(&png[..60], (0, 0), &valid), Err(FrameDecodeFailure));
    assert_eq!(run(&png, (0, 0), &options(7)), Err(UnsupportedOutput));
    assert_eq!(run(&png, (0, 0), &RSIEncodeOptions { lossless: 1, ..options(AVIF) }), Err(UnsupportedOutput));
    assert_eq!(run(&png, (0, 0), &RSIEncodeOptions { quality: 101, ..valid }), Err(InvalidInput));
    assert_eq!(run(&png, (10, 0), &valid), Err(InvalidInput));
    assert_eq!(run(&png, (0, 10), &valid), Err(InvalidInput));

    let mut output = RSIEncodedData { data: null_mut(), size: 0 };
    let mut call = |data: *const u8, size, filter, options: *const _| {
        rsimage_convert_memory(data, size, 0, 0, filter, options, None, &mut output)
    };
    assert_eq!(call(png.as_ptr(), png.len(), 4, &valid), Ok);
    assert_eq!(call(png.as_ptr(), png.len(), 5, &valid), InvalidInput);
    assert_eq!(call(png.as_ptr(), png.len(), -1, &valid), InvalidInput);
    assert_eq!(call(png.as_ptr(), 0, 0, &valid), InvalidInput);
    assert_eq!(call(null(), png.len(), 0, &valid), InvalidInput);
    assert_eq!(call(png.as_ptr(), png.len(), 0, null()), InvalidInput);
    let result = rsimage_convert_memory(png.as_ptr(), png.len(), 0, 0, 0, &valid, None, null_mut());
    assert_eq!(result, InvalidInput);
}
