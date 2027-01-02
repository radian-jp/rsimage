use super::*;
use crate::decoder::{Resize, decode, decode_jpeg, decode_raw, icc_profile};
use crate::document::*;
use crate::encoder::{Format, RSIEncodeOptions, Source, encode};
use crate::rsimage_common::*;
use image::Rgba;
use image::imageops::FilterType;

const JPEG: i32 = 1;
const PNG: i32 = 2;
const WEBP: i32 = 3;
const TIFF: i32 = 5;

fn file(image: &RgbaImage, format: i32, icc: &[u8]) -> Vec<u8> {
    let options = RSIEncodeOptions {
        struct_size: size_of::<RSIEncodeOptions>() as u32,
        format,
        quality: 95,
        effort: 1,
        lossless: (format == WEBP) as i32,
        subsampling: 0,
        compression: 0,
        background: 0,
    };
    encode(&Source::from(image), unsafe { Format::read(&options) }.unwrap(), Some(icc)).unwrap()
}

fn display_p3() -> Vec<u8> {
    ColorProfile::new_display_p3().encode().unwrap()
}

fn assert_near(actual: Rgba<u8>, expected: [u8; 4]) {
    let near = actual.0.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 3);
    assert!(near, "{actual:?} {expected:?}");
}

#[test]
fn decoded_colors_are_srgb() {
    let image = RgbaImage::from_pixel(40, 20, Rgba([200, 50, 50, 255]));
    let small = Resize { width: 10, height: 10, filter: FilterType::Triangle };
    for format in [JPEG, PNG, WEBP, TIFF] {
        let data = file(&image, format, &display_p3());
        for (resize, size) in [(None, (40, 20)), (Some(small), (10, 5))] {
            // Display P3 と sRGB の定義から計算した値
            let rgba = decode(&data, resize, RSIPixelFormat::RGBA).unwrap();
            assert_eq!(rgba.dimensions(), size);
            assert_near(*rgba.get_pixel(5, 2), [218, 24, 40, 255]);
            let bgra = decode(&data, resize, RSIPixelFormat::BGRA).unwrap();
            assert_near(*bgra.get_pixel(5, 2), [40, 24, 218, 255]);
        }
    }

    let jpeg = decode_jpeg(&file(&image, JPEG, &display_p3()), None, RSIPixelFormat::BGRA).unwrap();
    assert_near(*jpeg.get_pixel(5, 2), [40, 24, 218, 255]);
}

#[test]
fn alpha_is_kept() {
    let image = RgbaImage::from_pixel(40, 20, Rgba([200, 50, 50, 100]));
    let data = file(&image, PNG, &display_p3());
    assert_near(*decode(&data, None, RSIPixelFormat::RGBA).unwrap().get_pixel(5, 2), [218, 24, 40, 100]);
}

/// sRGB のプロファイルが付いた画像は、画素を 1 段階も変えない
#[test]
fn srgb_is_not_converted() {
    let image = RgbaImage::from_fn(256, 16, |x, y| Rgba([x as u8, (255 - x) as u8, (y * 16) as u8, 255]));
    let srgb = ColorProfile::new_srgb().encode().unwrap();
    assert!(create_transform(&srgb).unwrap().is_none());
    assert!(create_transform(&display_p3()).unwrap().is_some());
    assert!(create_transform(&ColorProfile::new_adobe_rgb().encode().unwrap()).unwrap().is_some());

    let data = file(&image, PNG, &srgb);
    assert!(icc_profile(&data).is_some());
    assert!(decode(&data, None, RSIPixelFormat::RGBA).unwrap() == image);
}

/// 壊れているプロファイルが付いていても、画像は展開できる
#[test]
fn broken_profiles_are_ignored() {
    let image = RgbaImage::from_pixel(16, 16, Rgba([10, 200, 30, 255]));
    let icc = display_p3();
    for length in (129..icc.len()).step_by(7) {
        assert!(decode(&file(&image, PNG, &icc[..length]), None, RSIPixelFormat::RGBA).is_ok());
    }
    for i in 128..icc.len() {
        for value in [0, 255] {
            let mut broken = icc.clone();
            broken[i] = value;
            to_srgb(&mut image.clone(), &broken, RSIPixelFormat::RGBA);
        }
    }

    let broken = file(&image, PNG, &icc[..140]);
    assert!(decode(&broken, None, RSIPixelFormat::RGBA).unwrap() == image);
    assert!(decode_raw(&broken, None, RSIPixelFormat::RGBA).unwrap() == image);
}

#[test]
fn tiff_pages_are_srgb() {
    let image = RgbaImage::from_pixel(40, 20, Rgba([200, 50, 50, 255]));
    let data = file(&image, TIFF, &display_p3());
    let mut document = std::ptr::null_mut();
    let mut info = RSIDocumentInfo { format: RSIDocumentFormat::Image, page_count: 0 };
    assert_eq!(rsimage_document_open(data.as_ptr(), data.len(), &mut document, &mut info), RSIResult::Ok);
    assert_eq!(info, RSIDocumentInfo { format: RSIDocumentFormat::Tiff, page_count: 1 });

    let mut output = std::mem::MaybeUninit::<RSIDecodedImage>::uninit();
    let (filter, format) = (RSIResizeFilter::Triangle, RSIPixelFormat::RGBA);
    let result = rsimage_document_decode_page(document, 0, 0, 0, filter, format, None, output.as_mut_ptr());
    assert_eq!(result, RSIResult::Ok);
    let output = unsafe { output.assume_init() };
    let pixel = unsafe { std::slice::from_raw_parts(output.image_data, 4) }.try_into().unwrap();
    assert_near(Rgba(pixel), [218, 24, 40, 255]);
    crate::rsimage_free(output.image_data);
    rsimage_document_close(document);
}
