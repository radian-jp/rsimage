use super::*;
use crate::generic_decoder::*;
use image::codecs::jpeg::JpegEncoder;
use image::{GenericImageView, Rgb, RgbImage};

/// 左上=赤、右上=緑、左下=青、右下=白
fn quadrants(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| match (x < width / 2, y < height / 2) {
        (true, true) => Rgb([255, 0, 0]),
        (false, true) => Rgb([0, 255, 0]),
        (true, false) => Rgb([0, 0, 255]),
        (false, false) => Rgb([255, 255, 255]),
    })
}

fn jpeg(image: &RgbImage) -> Vec<u8> {
    let mut data = vec![];
    JpegEncoder::new_with_quality(&mut data, 95).encode_image(image).unwrap();
    data
}

fn encode(image: &RgbImage, format: ImageFormat) -> Vec<u8> {
    let mut data = Cursor::new(vec![]);
    image.write_to(&mut data, format).unwrap();
    data.into_inner()
}

/// JPEG に Exif の向きを付ける
fn with_orientation(jpeg: &[u8], orientation: u8) -> Vec<u8> {
    let mut exif = b"\xFF\xE1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    exif.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
    [&jpeg[..2], &exif, &jpeg[2..]].concat()
}

#[cfg(feature = "avif-decode")]
/// 64x32 の quadrants の AVIF に、回転（反時計回りに 90 度単位）と反転（0=上下、1=左右）を付ける
fn avif(rotation: Option<u8>, mirror: Option<u8>) -> Vec<u8> {
    // 向きの情報として irot と imir の両方が入っている
    let mut data = include_bytes!("testdata/orientation.avif").to_vec();
    let position = |name: &[u8]| data.windows(4).position(|x| x == name).unwrap();
    let (irot, imir, ipma) = (position(b"irot"), position(b"imir"), position(b"ipma"));

    // 使わない情報は、ipma の末尾にある画像との関連付けを無効（0）にする
    let size = u32::from_be_bytes(data[ipma - 4..ipma].try_into().unwrap()) as usize;
    let end = ipma - 4 + size;
    match rotation {
        Some(value) => data[irot + 4] = value,
        None => data[end - 2] = 0,
    }
    match mirror {
        Some(value) => data[imir + 4] = value,
        None => data[end - 1] = 0,
    }
    data
}

fn resize(size: u32) -> Option<Resize> {
    Some(Resize { width: size, height: size, filter: FilterType::Triangle })
}

/// 四隅の色を、左上、右上、左下、右下の順に文字で返す
fn corners(image: &RgbaImage) -> String {
    let (w, h) = image.dimensions();
    [(w / 4, h / 4), (w * 3 / 4, h / 4), (w / 4, h * 3 / 4), (w * 3 / 4, h * 3 / 4)]
        .iter()
        .map(|&(x, y)| match image.get_pixel(x, y).0.map(|v| v > 128) {
            [true, false, false, true] => 'R',
            [false, true, false, true] => 'G',
            [false, false, true, true] => 'B',
            [true, true, true, true] => 'W',
            _ => '?',
        })
        .collect()
}

fn call(data: &[u8]) -> (RSIDecodeResult, RSIDecodedImage) {
    let mut output: RSIDecodedImage = unsafe { std::mem::zeroed() };
    let result = rsimage_generic_decode_resize_memory(
        data.as_ptr(),
        data.len() as u32,
        120,
        120,
        RSIResizeFilter::Triangle,
        RSIPixelFormat::BGRA,
        None,
        &mut output,
    );
    (result, output)
}

#[test]
fn all_orientations() {
    let source = jpeg(&quadrants(400, 200));
    for (value, expected) in [
        (1, "RGBW"),
        (2, "GRWB"),
        (3, "WBGR"),
        (4, "BWRG"),
        (5, "RBGW"),
        (6, "BRWG"),
        (7, "WGBR"),
        (8, "GWRB"),
    ] {
        let data = with_orientation(&source, value);
        let swapped = value >= 5;

        let full = decode(&data, None, RSIPixelFormat::RGBA).unwrap();
        assert_eq!(full.dimensions(), if swapped { (200, 400) } else { (400, 200) });
        assert_eq!(corners(&full), expected, "orientation {value}");

        let small = decode(&data, resize(100), RSIPixelFormat::RGBA).unwrap();
        assert_eq!(small.dimensions(), if swapped { (50, 100) } else { (100, 50) });
        assert_eq!(corners(&small), expected, "orientation {value}");
    }
}

#[cfg(feature = "avif-decode")]
#[test]
fn avif_orientations() {
    for (rotation, mirror, expected) in [
        (None, None, "RGBW"),
        (Some(0), None, "RGBW"),
        (Some(1), None, "GWRB"),
        (Some(2), None, "WBGR"),
        (Some(3), None, "BRWG"),
        (None, Some(0), "BWRG"),
        (None, Some(1), "GRWB"),
        (Some(0), Some(0), "BWRG"),
        (Some(1), Some(0), "RBGW"),
        (Some(2), Some(0), "GRWB"),
        (Some(3), Some(0), "WGBR"),
        (Some(0), Some(1), "GRWB"),
        (Some(1), Some(1), "WGBR"),
        (Some(2), Some(1), "BWRG"),
        (Some(3), Some(1), "RBGW"),
    ] {
        let data = avif(rotation, mirror);
        let swapped = matches!(rotation, Some(1 | 3));

        let full = decode(&data, None, RSIPixelFormat::RGBA).unwrap();
        assert_eq!(full.dimensions(), if swapped { (32, 64) } else { (64, 32) });
        assert_eq!(corners(&full), expected, "irot {rotation:?}, imir {mirror:?}");

        let small = decode(&data, resize(32), RSIPixelFormat::RGBA).unwrap();
        assert_eq!(small.dimensions(), if swapped { (16, 32) } else { (32, 16) });
        assert_eq!(corners(&small), expected, "irot {rotation:?}, imir {mirror:?}");
    }
}

#[cfg(not(feature = "avif-decode"))]
#[test]
fn avif_is_unsupported() {
    let data = include_bytes!("testdata/tile_red.avif");
    assert!(decode(data, None, RSIPixelFormat::RGBA) == Err(RSIDecodeResult::UnsupportedFormat));
    assert_eq!(icc_profile(data), None);
}

#[cfg(feature = "avif-decode")]
#[test]
fn broken_avif() {
    let data = avif(Some(1), Some(1));
    for size in 1..data.len() {
        let _ = AvifFile::parse(&data[..size]).map(|x| x.orientation());
        assert!(call(&data[..size]).0 != RSIDecodeResult::Ok || size > data.len() / 2);
    }
}

#[test]
fn oriented_image_fits_non_square_box() {
    let data = with_orientation(&jpeg(&quadrants(400, 200)), 6);
    let fit = Resize { width: 40, height: 200, filter: FilterType::Triangle };
    let image = decode(&data, Some(fit), RSIPixelFormat::RGBA).unwrap();
    assert_eq!(image.dimensions(), (40, 80));
}

#[test]
fn pixel_order() {
    for format in [ImageFormat::Jpeg, ImageFormat::Png] {
        let data = encode(&quadrants(400, 200), format);
        for size in [None, resize(100)] {
            assert_eq!(corners(&decode(&data, size, RSIPixelFormat::RGBA).unwrap()), "RGBW");
            assert_eq!(corners(&decode(&data, size, RSIPixelFormat::BGRA).unwrap()), "BGRW");
        }
    }
}

/// 縮小しながら展開しても、原寸で展開してから縮小した場合とサイズが同じで、見た目もほぼ変わらない
#[test]
fn scaled_jpeg_matches_full_decode() {
    let source = |w: u32, h: u32| {
        RgbImage::from_fn(w, h, |x, y| {
            let wave = |v: f32| (127.0 + 120.0 * v.sin()) as u8;
            Rgb([wave(x as f32 / 31.0), wave(y as f32 / 23.0), wave((x + y) as f32 / 47.0)])
        })
    };
    for (w, h) in [(1, 1), (7, 900), (100, 80), (121, 119), (641, 479), (1999, 1333), (900, 7)] {
        let data = jpeg(&source(w, h));
        let actual = decode(&data, resize(120), RSIPixelFormat::RGBA).unwrap();
        let full = image::load_from_memory(&data).unwrap();
        let (tw, th) = resize(120).unwrap().target_size(w, h);
        let expected = full.resize_exact(tw, th, FilterType::Triangle).to_rgba8();
        assert_eq!(actual.dimensions(), expected.dimensions());
        let total: u64 = actual.iter().zip(expected.iter()).map(|(a, b)| a.abs_diff(*b) as u64).sum();
        let average = total as f64 / actual.len() as f64;
        assert!(average < 3.0, "{w}x{h}: {average}");
    }
}

#[test]
fn grayscale_and_small_images() {
    let gray = image::GrayImage::from_pixel(300, 200, image::Luma([90]));
    let mut data = vec![];
    JpegEncoder::new(&mut data).encode_image(&gray).unwrap();
    let image = decode(&data, resize(120), RSIPixelFormat::BGRA).unwrap();
    assert_eq!(image.dimensions(), (120, 80));
    assert!(image.pixels().all(|p| p.0[..3].iter().all(|v| v.abs_diff(90) < 3) && p.0[3] == 255));

    let small = decode(&jpeg(&quadrants(40, 20)), resize(120), RSIPixelFormat::RGBA).unwrap();
    assert_eq!(small.dimensions(), (40, 20));
}

#[test]
fn errors() {
    assert!(call(b"not an image, just some text").0 == RSIDecodeResult::UnsupportedFormat);
    let png = encode(&quadrants(64, 64), ImageFormat::Png);
    assert!(call(&png[..png.len() / 2]).0 == RSIDecodeResult::FrameDecodeFailure);
    assert!(call(&[]).0 == RSIDecodeResult::InvalidInput);
    // 途中で切れた JPEG は、読めた部分を表示するか、エラーにする
    let data = jpeg(&quadrants(400, 200));
    let (result, output) = call(&data[..data.len() / 2]);
    assert!(result == RSIDecodeResult::Ok || result == RSIDecodeResult::FrameDecodeFailure);
    rsimage_free(output.image_data);
}

/// ヘッダーだけが巨大なサイズの JPEG でも、メモリを使い切らない
#[test]
fn huge_jpeg_header() {
    let mut data = jpeg(&quadrants(64, 64));
    let sof = data.windows(2).position(|x| x == [0xFF, 0xC0]).unwrap();
    data[sof + 5..sof + 9].copy_from_slice(&[0xFF, 0xDC, 0xFF, 0xDC]);
    assert!(decode_jpeg(&data, None, RSIPixelFormat::RGBA) == Err(RSIDecodeResult::AllocationFailure));
    assert!(decode(&data, None, RSIPixelFormat::RGBA) == Err(RSIDecodeResult::AllocationFailure));
}

/// 16384x16384 の RGBA まで展開できる。変換で大きくなるグレースケールは、出力の大きさも制限する
#[test]
fn size_limits() {
    let check = |w: u32, h: u32, channels: u64, resize| {
        check_size((w, h), w as u64 * h as u64 * channels, resize, DEFAULT_MAX_IMAGE_BYTES)
    };
    assert!(check(18487, 9158, 4, None).is_ok());
    assert!(check(16384, 16384, 4, None).is_ok());
    assert!(check(16385, 16384, 4, None) == Err(RSIDecodeResult::AllocationFailure));
    assert!(check(16385, 16384, 4, resize(120)) == Err(RSIDecodeResult::AllocationFailure));
    assert!(check(30000, 30000, 1, None) == Err(RSIDecodeResult::AllocationFailure));
    assert!(check(30000, 30000, 1, resize(120)).is_ok());
    assert!(check(u32::MAX, u32::MAX, 0, None) == Err(RSIDecodeResult::AllocationFailure));

    // 上限を上げても、出力は 2GB 未満に限る
    let bytes = |size: u64| size * size * 4;
    assert!(check_size((20000, 20000), bytes(20000), None, u64::MAX).is_ok());
    assert!(check_size((23171, 23171), bytes(23171), None, u64::MAX) == Err(RSIDecodeResult::AllocationFailure));
}

/// ほかのテストと同時に実行されるため、上限を下げずに確認する
#[test]
fn set_max_image_bytes() {
    assert_eq!(max_image_bytes(), DEFAULT_MAX_IMAGE_BYTES);
    rsimage_set_max_image_bytes(u64::MAX);
    assert_eq!(max_image_bytes(), u64::MAX);
    let data = encode(&quadrants(64, 64), ImageFormat::Png);
    assert!(decode(&data, None, RSIPixelFormat::RGBA).is_ok());
    rsimage_set_max_image_bytes(0);
    assert_eq!(max_image_bytes(), DEFAULT_MAX_IMAGE_BYTES);
}

/// 4x4 画素ごとに 8 バイトで圧縮する形式（DXT1）の DDS。左上=赤、右上=緑、左下=青、右下=白
#[test]
fn dds() {
    let mut data = b"DDS ".to_vec();
    let mut header = [0u32; 31];
    // 大きさ、フラグ、高さ、幅、データの大きさ
    header[..5].copy_from_slice(&[124, 0x81007, 8, 8, 32]);
    header[18..21].copy_from_slice(&[32, 4, u32::from_le_bytes(*b"DXT1")]);
    header[26] = 0x1000;
    data.extend(header.iter().flat_map(|x| x.to_le_bytes()));
    for color in [0xF800u16, 0x07E0, 0x001F, 0xFFFF] {
        data.extend(color.to_le_bytes());
        data.extend([0; 6]);
    }

    let image = decode(&data, None, RSIPixelFormat::RGBA).unwrap();
    assert_eq!(image.dimensions(), (8, 8));
    assert_eq!(corners(&image), "RGBW");
    assert_eq!(corners(&decode(&data, None, RSIPixelFormat::BGRA).unwrap()), "BGRW");
}

#[test]
fn panic_becomes_error() {
    let mut output: RSIDecodedImage = unsafe { std::mem::zeroed() };
    let result = unsafe { export([0u8].as_ptr(), 1, Output::Memory(None), &mut output, |_| panic!("test")) };
    assert!(result == RSIDecodeResult::InternalError);
    assert!(output.image_data.is_null());
}

#[test]
fn callback_output() {
    unsafe extern "system" fn allocate(
        width: u32,
        height: u32,
        required_bytes: usize,
        user_data: *mut c_void,
        out_buffer: *mut RSIExternalBuffer,
    ) -> RSIDecodeResult {
        assert_eq!(required_bytes, (width * height * 4) as usize);
        let buffer = unsafe { &mut *(user_data as *mut Vec<u8>) };
        if buffer.capacity() == 1 {
            return RSIDecodeResult::AllocationFailure;
        }
        buffer.resize(required_bytes, 0);
        unsafe {
            (*out_buffer).data = buffer.as_mut_ptr();
            (*out_buffer).capacity = required_bytes;
            (*out_buffer).image_object_handle = 1234 as *mut c_void;
        }
        RSIDecodeResult::Ok
    }

    let data = jpeg(&quadrants(400, 200));
    let run = |callback, buffer: &mut Vec<u8>| {
        let mut output: RSIDecodedImage = unsafe { std::mem::zeroed() };
        let result = rsimage_generic_decode_resize_callback(
            data.as_ptr(),
            data.len() as u32,
            100,
            100,
            RSIResizeFilter::Triangle,
            RSIPixelFormat::RGBA,
            callback,
            buffer as *mut Vec<u8> as *mut c_void,
            &mut output,
        );
        (result, output)
    };

    let mut buffer = vec![];
    let (result, output) = run(Some(allocate as RSIAllocateExternalBufferFn), &mut buffer);
    assert!(result == RSIDecodeResult::Ok);
    assert_eq!((output.width, output.height, output.size), (100, 50, 20000));
    assert!(output.image_data.is_null() && output.image_object_handle as usize == 1234);
    assert_eq!(corners(&RgbaImage::from_raw(100, 50, buffer).unwrap()), "RGBW");

    let mut failing = Vec::with_capacity(1);
    assert!(run(Some(allocate as RSIAllocateExternalBufferFn), &mut failing).0 == RSIDecodeResult::AllocationFailure);
    assert!(run(None, &mut vec![]).0 == RSIDecodeResult::InvalidInput);
}

#[test]
fn other_formats() {
    for format in [ImageFormat::Bmp, ImageFormat::Gif, ImageFormat::Tiff, ImageFormat::WebP] {
        let data = encode(&quadrants(400, 200), format);
        let image = decode(&data, resize(100), RSIPixelFormat::RGBA).unwrap();
        assert_eq!(image.dimensions(), (100, 50), "{format:?}");
        assert_eq!(corners(&image), "RGBW", "{format:?}");
        assert_eq!(image::load_from_memory(&data).unwrap().dimensions(), (400, 200));
    }
}

/// turbojpeg で RGB に変換できない CMYK の JPEG も、image クレートで展開できる
#[cfg(feature = "turbojpeg")]
#[test]
fn cmyk_jpeg_falls_back() {
    let pixels = vec![200u8; 64 * 64 * 4];
    let source = turbojpeg::Image {
        pixels: pixels.as_slice(),
        width: 64,
        pitch: 64 * 4,
        height: 64,
        format: turbojpeg::PixelFormat::CMYK,
    };
    let data = turbojpeg::compress(source, 95, turbojpeg::Subsamp::None).unwrap();
    assert!(decode_jpeg(&data, None, RSIPixelFormat::RGBA).is_err());
    assert_eq!(decode(&data, resize(32), RSIPixelFormat::RGBA).unwrap().dimensions(), (32, 32));
}
