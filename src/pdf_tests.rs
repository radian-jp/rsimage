use super::*;
use std::os::windows::ffi::OsStrExt;

/// オブジェクトの一覧から PDF を作る。1 番目がカタログになる
fn build(objects: &[String]) -> Vec<u8> {
    let mut data = b"%PDF-1.7\n".to_vec();
    let mut offsets = vec![];
    for (i, object) in objects.iter().enumerate() {
        offsets.push(data.len());
        data.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
    }
    let xref = data.len();
    data.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        data.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    let size = objects.len() + 1;
    data.extend(format!("trailer\n<</Size {size}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF").bytes());
    data
}

/// 1 ページの PDF を作る。`page` はページの追加の情報、`extra` は 5 番以降のオブジェクト
fn single_page(media_box: &str, page: &str, content: &str, extra: &[&str]) -> Vec<u8> {
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Count 1/Kids[3 0 R]>>".to_string(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[{media_box}]/Contents 4 0 R{page}>>"),
        format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()),
    ];
    objects.extend(extra.iter().map(|x| x.to_string()));
    build(&objects)
}

/// 左上だけが赤い 200x100 のページ
fn red_corner(page: &str) -> Vec<u8> {
    single_page("0 0 200 100", page, "1 0 0 rg 0 50 100 50 re f", &[])
}

fn open(data: Vec<u8>) -> RSIPdfDocument {
    RSIPdfDocument::open(data).ok().unwrap()
}

const RED: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255; 4];

#[test]
fn renders_to_fit() {
    let document = open(red_corner(""));
    assert_eq!(document.page_size(0), Ok((200.0, 100.0)));

    for (max, expected) in [((100, 100), (100, 50)), ((1000, 100), (200, 100)), ((801, 801), (801, 401))] {
        let image = document.render(0, max.0, max.1, RSIPixelFormat::RGBA).unwrap();
        assert_eq!(image.dimensions(), expected);
        assert_eq!(image.get_pixel(expected.0 / 4, expected.1 / 4).0, RED);
        assert_eq!(image.get_pixel(expected.0 * 3 / 4, expected.1 / 4).0, WHITE);
        assert_eq!(image.get_pixel(expected.0 / 4, expected.1 * 3 / 4).0, WHITE);
    }
}

#[test]
fn outputs_bgra() {
    let image = open(red_corner("")).render(0, 200, 200, RSIPixelFormat::BGRA).unwrap();
    assert_eq!(image.get_pixel(10, 10).0, [0, 0, 255, 255]);
}

#[test]
fn applies_rotation() {
    // 時計回りに 90 度回転するので、左上の赤は右上に移る
    let document = open(red_corner("/Rotate 90"));
    let image = document.render(0, 200, 200, RSIPixelFormat::RGBA).unwrap();
    assert_eq!(image.dimensions(), (100, 200));
    assert_eq!(image.get_pixel(75, 50).0, RED);
    assert_eq!(image.get_pixel(25, 50).0, WHITE);
}

#[test]
fn handles_extreme_page_sizes() {
    // 極端に細いページも、1 ピクセル以上の画像にする
    let thin = open(single_page("0 0 0.01 5000", "", "", &[]));
    assert_eq!(thin.render(0, 500, 500, RSIPixelFormat::RGBA).unwrap().dimensions(), (1, 500));

    let huge = open(single_page("0 0 9000000 9000000", "", "0 0 9000000 9 re f", &[]));
    assert_eq!(huge.render(0, 500, 500, RSIPixelFormat::RGBA).unwrap().dimensions(), (500, 500));
    assert_eq!(huge.render(0, u32::MAX, u32::MAX, RSIPixelFormat::RGBA), Err(RSIDecodeResult::AllocationFailure));
}

#[test]
fn draws_japanese_without_embedded_font() {
    for name in ["HeiseiKakuGo-W5", "HeiseiMin-W3", "Ryumin-Light"] {
        // 「漢字」を黒で描く
        let data = single_page(
            "0 0 200 100",
            "/Resources<</Font<</F 5 0 R>>>>",
            "BT /F 80 Tf 20 20 Td <6F225B57> Tj ET",
            &[
                &format!("<</Type/Font/Subtype/Type0/BaseFont/{name}/Encoding/UniJIS-UTF16-H/DescendantFonts[6 0 R]>>"),
                &format!("<</Type/Font/Subtype/CIDFontType0/BaseFont/{name}/CIDSystemInfo<</Registry(Adobe)/Ordering(Japan1)/Supplement 2>>/FontDescriptor 7 0 R/DW 1000>>"),
                &format!("<</Type/FontDescriptor/FontName/{name}/Flags 4/FontBBox[0 -250 1000 900]/ItalicAngle 0/Ascent 750/Descent -220/CapHeight 700/StemV 90>>"),
            ],
        );
        let image = open(data).render(0, 200, 200, RSIPixelFormat::RGBA).unwrap();
        let dark = |from: u32| (from..from + 80).flat_map(|x| (0..100).map(move |y| (x, y))).filter(|&(x, y)| image.get_pixel(x, y).0[0] < 128).count();
        assert!(dark(20) > 300 && dark(100) > 300, "{name}: {} {}", dark(20), dark(100));
    }
}

#[test]
fn rejects_invalid_data() {
    for data in [vec![], vec![0; 1000], b"%PDF-1.7\n".to_vec()] {
        assert_eq!(RSIPdfDocument::open(data).err(), Some(RSIDecodeResult::HeaderParseFailure));
    }
    let document = open(red_corner(""));
    assert_eq!(document.render(1, 100, 100, RSIPixelFormat::RGBA), Err(RSIDecodeResult::InvalidInput));
}

#[test]
fn survives_broken_data() {
    let source = red_corner("/Rotate 90");
    for length in 0..source.len() {
        if let Ok(document) = RSIPdfDocument::open(source[..length].to_vec()) {
            for page in 0..document.pdf.pages().len() {
                let _ = document.render(page, 50, 50, RSIPixelFormat::RGBA);
            }
        }
    }
}

#[test]
fn exported_functions_work_together() {
    let path = std::env::temp_dir().join(format!("rsimage_テスト_{}.pdf", std::process::id()));
    std::fs::write(&path, red_corner("")).unwrap();
    let wide = |x: &Path| x.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();

    let (mut document, mut count) = (std::ptr::null_mut(), 0);
    let result = rsimage_pdf_open(wide(&path).as_ptr(), &mut document, &mut count);

    // 開いた後は、ファイルを削除できる
    std::fs::remove_file(&path).unwrap();
    assert_eq!((result, count), (RSIDecodeResult::Ok, 1));

    let (mut width, mut height) = (0.0, 0.0);
    assert_eq!(rsimage_pdf_page_size(document, 0, &mut width, &mut height), RSIDecodeResult::Ok);
    assert_eq!((width, height), (200.0, 100.0));

    let mut output = RSIDecodedImage {
        width: 0,
        height: 0,
        size: 0,
        image_data: std::ptr::null_mut(),
        image_object_handle: std::ptr::null_mut(),
    };
    let result = rsimage_pdf_render_page(document, 0, 100, 100, RSIPixelFormat::RGBA, None, &mut output);
    assert_eq!(result, RSIDecodeResult::Ok);
    assert_eq!((output.width, output.height, output.size), (100, 50, 100 * 50 * 4));
    assert_eq!(unsafe { std::slice::from_raw_parts(output.image_data, 4) }, RED);
    rsimage_free(output.image_data);
    rsimage_pdf_close(document);

    let result = rsimage_pdf_open(wide(&path).as_ptr(), &mut document, &mut count);
    assert_eq!(result, RSIDecodeResult::FileReadFailure);
}
