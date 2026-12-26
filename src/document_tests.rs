use super::*;
use crate::pdf::tests::red_corner;
use image::{Rgb, RgbImage};

/// テスト用の TIFF のページ
#[derive(Clone, Copy)]
struct Page {
    color: [u8; 3],
    size: (u16, u16),
    orientation: u16,
    subfile_type: u16,
}

fn page(color: [u8; 3], width: u16, height: u16) -> Page {
    Page { color, size: (width, height), orientation: 1, subfile_type: 0 }
}

/// 1 色で塗ったページを並べた TIFF を作る。`last_next` は最後のページの「次のページの位置」
fn tiff(pages: &[Page], little: bool, big: bool, last_next: u64) -> Vec<u8> {
    let number = |value: u64, size: usize| -> Vec<u8> {
        if little { value.to_le_bytes()[..size].to_vec() } else { value.to_be_bytes()[8 - size..].to_vec() }
    };
    let (header, count_size, entry_size, word) = if big { (16, 8, 20, 8) } else { (8, 2, 12, 4) };
    let mut data = if little { b"II".to_vec() } else { b"MM".to_vec() };
    data.extend(number(if big { 43 } else { 42 }, 2));
    if big {
        data.extend(number(8, 2));
        data.extend(number(0, 2));
    }
    data.extend(number(header, word));

    for (i, page) in pages.iter().enumerate() {
        let (width, height) = page.size;
        let entries = 11;
        let bits = data.len() + count_size + entries * entry_size + word;
        let pixels = bits + 6;
        let bytes = width as usize * height as usize * 3;
        let next = pixels + bytes;
        // BigTIFF では、6 バイトの BitsPerSample が値の欄に収まる
        let entry = |tag: u64, kind: u64, count: u64, value: u64| {
            let mut entry = [number(tag, 2), number(kind, 2), number(count, word)].concat();
            entry.extend(match (kind, count) {
                (3, 3) if big => [number(8, 2), number(8, 2), number(8, 2)].concat(),
                (3, 1) => number(value, 2),
                _ => number(value, 4.max(if count == 3 { word } else { 4 })),
            });
            entry.resize(entry_size, 0);
            entry
        };
        data.extend(number(entries as u64, count_size));
        for x in [
            entry(254, 4, 1, page.subfile_type as u64),
            entry(256, 3, 1, width as u64),
            entry(257, 3, 1, height as u64),
            entry(258, 3, 3, bits as u64),
            entry(259, 3, 1, 1),
            entry(262, 3, 1, 2),
            entry(273, 4, 1, pixels as u64),
            entry(274, 3, 1, page.orientation as u64),
            entry(277, 3, 1, 3),
            entry(278, 3, 1, height as u64),
            entry(279, 4, 1, bytes as u64),
        ] {
            data.extend(x);
        }
        data.extend(number(if i + 1 < pages.len() { next as u64 } else { last_next }, word));
        data.extend([number(8, 2), number(8, 2), number(8, 2)].concat());
        data.extend(page.color.repeat(bytes / 3));
    }
    data
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

struct Opened(*mut RSIDocument, RSIDocumentInfo);

impl Drop for Opened {
    fn drop(&mut self) {
        rsimage_document_close(self.0);
    }
}

/// data は Opened より長く使えること
fn open(data: &[u8]) -> std::result::Result<Opened, RSIDecodeResult> {
    let mut document = std::ptr::null_mut();
    let mut info = RSIDocumentInfo { format: RSIDocumentFormat::Image, page_count: 0 };
    match rsimage_document_open(data.as_ptr(), data.len(), &mut document, &mut info) {
        RSIDecodeResult::Ok => Ok(Opened(document, info)),
        error => Err(error),
    }
}

fn info(document: &Opened, index: u32) -> std::result::Result<(RSIPageKind, f32, f32), RSIDecodeResult> {
    let mut info = RSIPageInfo { kind: RSIPageKind::Raster, width: 0.0, height: 0.0 };
    match rsimage_document_page_info(document.0, index, &mut info) {
        RSIDecodeResult::Ok => Ok((info.kind, info.width, info.height)),
        error => Err(error),
    }
}

/// 展開した大きさと、中央の色を返す
fn decode(document: &Opened, index: u32, max: (u32, u32)) -> std::result::Result<(u32, u32, [u8; 3]), RSIDecodeResult> {
    let mut output: RSIDecodedImage = unsafe { std::mem::zeroed() };
    let (filter, format) = (RSIResizeFilter::Triangle, RSIPixelFormat::RGBA);
    match rsimage_document_decode_page(document.0, index, max.0, max.1, filter, format, None, &mut output) {
        RSIDecodeResult::Ok => {
            let pixels = unsafe { std::slice::from_raw_parts(output.image_data, output.size) };
            let center = ((output.height / 2 * output.width + output.width / 2) * 4) as usize;
            let color = pixels[center..center + 3].try_into().unwrap();
            rsimage_free(output.image_data);
            Ok((output.width, output.height, color))
        }
        error => Err(error),
    }
}

#[test]
fn tiff_pages() {
    let pages = [page(RED, 40, 20), page(GREEN, 30, 60), page(BLUE, 10, 10)];
    for (little, big) in [(true, false), (false, false), (true, true), (false, true)] {
        let data = tiff(&pages, little, big, 0);
        let document = open(&data).unwrap();
        assert_eq!(document.1, RSIDocumentInfo { format: RSIDocumentFormat::Tiff, page_count: 3 });

        // 文書として開かない場合は、最初のページになる
        let first = decoder::decode(&data, None, RSIPixelFormat::RGBA).unwrap();
        assert_eq!((first.dimensions(), first.get_pixel(20, 10).0), ((40, 20), [255, 0, 0, 255]));

        for (i, x) in pages.iter().enumerate() {
            let (width, height) = (x.size.0 as u32, x.size.1 as u32);
            assert_eq!(info(&document, i as u32), Ok((RSIPageKind::Raster, width as f32, height as f32)));
            assert_eq!(decode(&document, i as u32, (0, 0)), Ok((width, height, x.color)), "{little} {big} {i}");
        }
        assert_eq!(decode(&document, 1, (15, 15)), Ok((8, 15, GREEN)));
        // 拡大はしない
        assert_eq!(decode(&document, 2, (100, 100)), Ok((10, 10, BLUE)));
        assert_eq!(decode(&document, 3, (0, 0)), Err(RSIDecodeResult::InvalidInput));
        assert_eq!(info(&document, 3), Err(RSIDecodeResult::InvalidInput));
        assert_eq!(decode(&document, 0, (10, 0)), Err(RSIDecodeResult::InvalidInput));
    }
}

#[test]
fn tiff_orientation_per_page() {
    let rotated = Page { orientation: 6, ..page(GREEN, 40, 20) };
    let data = tiff(&[page(RED, 40, 20), rotated], true, false, 0);
    let document = open(&data).unwrap();
    assert_eq!(info(&document, 0), Ok((RSIPageKind::Raster, 40.0, 20.0)));
    assert_eq!(info(&document, 1), Ok((RSIPageKind::Raster, 20.0, 40.0)));
    assert_eq!(decode(&document, 1, (0, 0)), Ok((20, 40, GREEN)));
}

#[test]
fn tiff_skips_reduced_images() {
    let reduced = Page { subfile_type: 1, ..page(GREEN, 4, 2) };
    let mask = Page { subfile_type: 4, ..page(GREEN, 40, 20) };
    // 2: 複数ページのうちの 1 ページ
    let part = Page { subfile_type: 2, ..page(BLUE, 40, 20) };
    let data = tiff(&[page(RED, 40, 20), reduced, mask, part], true, false, 0);
    let document = open(&data).unwrap();
    assert_eq!(document.1.page_count, 2);
    assert_eq!(decode(&document, 1, (0, 0)), Ok((40, 20, BLUE)));

    // 縮小版しかない場合は、最初の画像を使う
    let data = tiff(&[reduced], true, false, 0);
    let document = open(&data).unwrap();
    assert_eq!(document.1.page_count, 1);
    assert_eq!(decode(&document, 0, (0, 0)), Ok((4, 2, GREEN)));
}

#[test]
fn broken_tiff() {
    let pages = [page(RED, 40, 20), page(GREEN, 30, 60)];
    // ページの連結が循環している場合と、範囲外を指している場合
    for next in [8, 0xFFFF_FFF0] {
        let data = tiff(&pages, true, false, next);
        assert_eq!(open(&data).unwrap().1.page_count, 2);
    }

    let data = tiff(&pages, true, true, 0);
    for length in 1..data.len() {
        if let Ok(document) = open(&data[..length]) {
            for i in 0..document.1.page_count {
                let _ = (info(&document, i), decode(&document, i, (0, 0)));
            }
        }
    }
}

#[test]
fn pdf_pages() {
    let data = red_corner("");
    let document = open(&data).unwrap();
    assert_eq!(document.1, RSIDocumentInfo { format: RSIDocumentFormat::Pdf, page_count: 1 });
    assert_eq!(info(&document, 0), Ok((RSIPageKind::Vector, 200.0, 100.0)));
    // 元の大きさより拡大できる
    assert_eq!(decode(&document, 0, (800, 800)).map(|x| (x.0, x.1)), Ok((800, 400)));
    assert_eq!(decode(&document, 0, (0, 0)), Err(RSIDecodeResult::InvalidInput));
    assert_eq!(decode(&document, 1, (10, 10)), Err(RSIDecodeResult::InvalidInput));

    // 先頭に余分なデータがある場合
    let data = [b"abc\r\n".as_slice(), &data].concat();
    assert_eq!(open(&data).unwrap().1.page_count, 1);
}

#[test]
fn single_images() {
    let source = RgbImage::from_pixel(40, 20, Rgb(BLUE));
    for format in [ImageFormat::Png, ImageFormat::Bmp, ImageFormat::Jpeg, ImageFormat::Gif, ImageFormat::WebP] {
        let mut data = Cursor::new(vec![]);
        source.write_to(&mut data, format).unwrap();
        let data = data.into_inner();
        let document = open(&data).unwrap();
        assert_eq!(document.1, RSIDocumentInfo { format: RSIDocumentFormat::Image, page_count: 1 });
        assert_eq!(info(&document, 0), Ok((RSIPageKind::Raster, 40.0, 20.0)));
        assert_eq!(decode(&document, 0, (0, 0)).map(|x| (x.0, x.1)), Ok((40, 20)));
        assert_eq!(decode(&document, 0, (20, 20)).map(|x| (x.0, x.1)), Ok((20, 10)));
    }
}

#[test]
fn rejects_unknown_data() {
    assert_eq!(open(&[0; 100]).err(), Some(RSIDecodeResult::UnsupportedFormat));
    assert_eq!(open(b"%PDF-1.7").err(), Some(RSIDecodeResult::HeaderParseFailure));
    assert_eq!(open(&[]).err(), Some(RSIDecodeResult::InvalidInput));
}

#[test]
fn decodes_in_parallel() {
    let pages: Vec<_> = (0..32).map(|i| page([i * 8, 0, 0], 20 + i as u16, 20)).collect();
    let data = tiff(&pages, true, false, 0);
    let document = open(&data).unwrap();
    let document = unsafe { &*document.0 };
    std::thread::scope(|scope| {
        for (i, x) in pages.iter().enumerate() {
            scope.spawn(move || {
                let image = document.decode_page(i, None, RSIPixelFormat::RGBA).unwrap();
                assert_eq!(image.width(), x.size.0 as u32);
                assert_eq!(image.get_pixel(5, 5).0[0], x.color[0]);
            });
        }
    });
}
