use super::*;
use crate::RSIPixelFormat;
use crate::decoder::{Resize, decode};
use image::imageops::FilterType;

const RED: &[u8] = include_bytes!("testdata/tile_red.avif");
const GREEN: &[u8] = include_bytes!("testdata/tile_green.avif");
const BLUE: &[u8] = include_bytes!("testdata/tile_blue.avif");
const WHITE: &[u8] = include_bytes!("testdata/tile_white.avif");
/// 赤で、不透明度が 100
const ALPHA: &[u8] = include_bytes!("testdata/tile_alpha.avif");

/// 単独の AVIF（64x64）に含まれる画像を取り出す。透明度がある場合は 2 つ目に入る
fn tiles(data: &[u8]) -> Vec<NewItem> {
    let file = AvifFile::parse(data).unwrap();
    let primary = file.item(file.primary).unwrap();
    [Some(primary), file.alpha_of(file.primary)]
        .into_iter()
        .flatten()
        .map(|x| NewItem {
            kind: x.kind,
            data: x.data.to_vec(),
            properties: x.properties.iter().map(|x| x.whole.to_vec()).collect(),
        })
        .collect()
}

fn grid_item(rows: u8, columns: u8, width: u16, height: u16, properties: &[Vec<u8>]) -> NewItem {
    let size = make_box(b"ispe", &[&[0; 4], &(width as u32).to_be_bytes(), &(height as u32).to_be_bytes()]);
    NewItem {
        kind: *b"grid",
        data: [&[0, 0, rows - 1, columns - 1], &width.to_be_bytes()[..], &height.to_be_bytes()].concat(),
        properties: [&[size], properties].concat(),
    }
}

/// 不透明な画像を並べた AVIF を作る
fn grid(sources: &[&[u8]], rows: u8, columns: u8, width: u16, height: u16, properties: &[Vec<u8>]) -> Vec<u8> {
    let mut items = vec![grid_item(rows, columns, width, height, properties)];
    items.extend(sources.iter().flat_map(|x| tiles(x)));
    let ids = (2..2 + sources.len() as u16).collect();
    write_avif(&items, &[(*b"dimg", 1, ids)])
}

/// 分母を 1 とした clap を作る
fn clap(width: u32, height: u32, x: i32, y: i32) -> Vec<u8> {
    let one = 1u32.to_be_bytes();
    make_box(b"clap", &[
        &width.to_be_bytes(), &one, &height.to_be_bytes(), &one, &x.to_be_bytes(), &one, &y.to_be_bytes(), &one,
    ])
}

fn open(data: &[u8]) -> Result<RgbaImage> {
    decode(data, None, RSIPixelFormat::RGBA)
}

fn color(image: &RgbaImage, x: u32, y: u32) -> char {
    match image.get_pixel(x, y).0.map(|v| v > 128) {
        [true, false, false, _] => 'R',
        [false, true, false, _] => 'G',
        [false, false, true, _] => 'B',
        [true, true, true, _] => 'W',
        _ => '?',
    }
}

/// 指定した位置の色を順に返す
fn colors(image: &RgbaImage, points: &[(u32, u32)]) -> String {
    points.iter().map(|&(x, y)| color(image, x, y)).collect()
}

/// 右端と下端の画像は、はみ出した部分を捨てる。境界の両側で色が変わることも調べる
#[test]
fn grid_order_and_edges() {
    let data = grid(&[RED, GREEN, BLUE, WHITE, RED, GREEN], 2, 3, 150, 100, &[]);
    let image = open(&data).unwrap();
    assert_eq!(image.dimensions(), (150, 100));
    let points = [(0, 0), (63, 63), (64, 0), (127, 63), (128, 0), (149, 63)];
    assert_eq!(colors(&image, &points), "RRGGBB");
    let points = [(0, 64), (63, 99), (64, 64), (127, 99), (128, 64), (149, 99)];
    assert_eq!(colors(&image, &points), "WWRRGG");
    assert!(image.pixels().all(|x| x.0[3] == 255));

    let small = Resize { width: 75, height: 75, filter: FilterType::Triangle };
    let image = decode(&data, Some(small), RSIPixelFormat::BGRA).unwrap();
    assert_eq!(image.dimensions(), (75, 50));
    // BGRA のため、赤と青が入れ替わる
    assert_eq!(colors(&image, &[(10, 10), (48, 10), (70, 10), (10, 45), (48, 45), (70, 45)]), "BGRWBG");
}

/// 回転と反転は、並べた後の画像に対して行う
#[test]
fn grid_orientation() {
    let points = [(32, 32), (96, 32), (32, 96), (96, 96)];
    for (rotation, mirror, expected) in
        [(None, None, "RGBW"), (Some(1), None, "GWRB"), (Some(3), None, "BRWG"), (None, Some(1), "GRWB")]
    {
        let mut properties = vec![];
        properties.extend(rotation.map(|x: u8| make_box(b"irot", &[&[x]])));
        properties.extend(mirror.map(|x: u8| make_box(b"imir", &[&[x]])));
        let image = open(&grid(&[RED, GREEN, BLUE, WHITE], 2, 2, 128, 128, &properties)).unwrap();
        assert_eq!(colors(&image, &points), expected, "irot {rotation:?}, imir {mirror:?}");
    }
}

/// 透明度は、全体で 1 つの grid の場合と、並べる画像ごとに付いている場合がある
#[test]
fn grid_alpha() {
    let auxiliary = make_box(b"auxC", &[&[0; 4], AUX_ALPHA[0], &[0]]);
    let mut whole = vec![grid_item(1, 2, 128, 64, &[]), grid_item(1, 2, 128, 64, &[auxiliary])];
    let mut each = vec![grid_item(1, 2, 128, 64, &[])];
    for _ in 0..2 {
        whole.extend(tiles(ALPHA));
        each.extend(tiles(ALPHA));
    }
    let whole = write_avif(&whole, &[
        (*b"dimg", 1, vec![3, 5]),
        (*b"dimg", 2, vec![4, 6]),
        (*b"auxl", 2, vec![1]),
    ]);
    let each = write_avif(&each, &[
        (*b"dimg", 1, vec![2, 4]),
        (*b"auxl", 3, vec![2]),
        (*b"auxl", 5, vec![4]),
    ]);
    for data in [whole, each] {
        let image = open(&data).unwrap();
        assert_eq!(image.dimensions(), (128, 64));
        assert_eq!(colors(&image, &[(10, 10), (100, 50)]), "RR");
        assert!(image.pixels().all(|x| x.0[3].abs_diff(100) <= 2), "{:?}", image.get_pixel(0, 0));
    }
}

/// 並べた画像を切り抜いて、位置を確かめる。中央からのずれは、右と下が正
#[test]
fn clean_aperture_position() {
    let sources = [RED, GREEN, BLUE, WHITE];
    let corners = |image: &RgbaImage| {
        let (w, h) = (image.width() - 1, image.height() - 1);
        colors(image, &[(0, 0), (w, 0), (0, h), (w, h)])
    };
    for (crop, size, expected) in [
        (clap(128, 128, 0, 0), (128, 128), "RGBW"),
        (clap(40, 20, 0, 0), (40, 20), "RGBW"),
        (clap(64, 64, -32, -32), (64, 64), "RRRR"),
        (clap(64, 64, 32, -32), (64, 64), "GGGG"),
        (clap(64, 64, -32, 32), (64, 64), "BBBB"),
        // 画像に収まらない場合と、大きさが 0 の場合は、無視する
        (clap(64, 64, 33, 0), (128, 128), "RGBW"),
        (clap(200, 64, 0, 0), (128, 128), "RGBW"),
        (clap(0, 64, 0, 0), (128, 128), "RGBW"),
    ] {
        let image = open(&grid(&sources, 2, 2, 128, 128, &[crop])).unwrap();
        assert_eq!(image.dimensions(), size);
        assert_eq!(corners(&image), expected, "{size:?}");
    }

    // 切り抜いてから回転する
    let properties = [clap(128, 64, 0, -32), make_box(b"irot", &[&[1]])];
    let image = open(&grid(&sources, 2, 2, 128, 128, &properties)).unwrap();
    assert_eq!(image.dimensions(), (64, 128));
    assert_eq!(corners(&image), "GGRR");
}

/// 並べていない画像の切り抜き。透明度も切り抜く
#[test]
fn clean_aperture_of_single_image() {
    let mut items = tiles(ALPHA);
    items[0].properties.push(clap(30, 10, 2, 0));
    let image = open(&write_avif(&items, &[(*b"auxl", 2, vec![1])])).unwrap();
    assert_eq!(image.dimensions(), (30, 10));
    assert!(image.pixels().all(|x| x.0[0] > 200 && x.0[3].abs_diff(100) <= 2));
}

#[test]
fn invalid_grids() {
    let four = [RED, GREEN, BLUE, WHITE];
    assert!(open(&grid(&four, 2, 2, 128, 128, &[])).is_ok());
    // 画像の数が合わない
    assert!(open(&grid(&four[..3], 2, 2, 128, 128, &[])).is_err());
    // 隙間ができる
    assert!(open(&grid(&four, 2, 2, 129, 128, &[])).is_err());
    // 右の列が、すべてはみ出す
    assert!(open(&grid(&four, 2, 2, 64, 128, &[])).is_err());
    assert!(open(&grid(&four, 2, 2, 0, 128, &[])).is_err());
    // 並べる画像が、自分自身を指している
    let own = write_avif(&[grid_item(1, 1, 64, 64, &[])], &[(*b"dimg", 1, vec![1])]);
    assert!(open(&own).is_err());
}

/// 時間内に終わることも確かめる。終わらない場合は、壊した場所を表示して失敗する
fn open_in_time(data: Vec<u8>, name: String) -> Result<RgbaImage> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(open(&data)));
    receiver.recv_timeout(std::time::Duration::from_secs(20)).expect(&name)
}

/// 途中で切れたファイルや、一部が壊れたファイルでも、パニックが起きず、処理が終わる
#[test]
fn broken_files() {
    let grid = grid(&[RED, WHITE], 1, 2, 128, 64, &[clap(64, 64, 0, 0)]);
    for (name, source) in [("grid", grid), ("single", ALPHA.to_vec())] {
        for size in (0..source.len()).step_by(3) {
            let _ = open_in_time(source[..size].to_vec(), format!("{name}: {size} バイトまで"));
        }
        for index in 0..source.len() {
            for value in [0, !source[index]] {
                let mut data = source.clone();
                data[index] = value;
                let _ = open_in_time(data, format!("{name}: {index} を {value}"));
            }
        }
    }
}

/// 絵が含まれていないデータは、image クレートに渡さない
#[test]
fn data_without_picture() {
    for source in [RED, ALPHA] {
        for index in 0..tiles(source).len() {
            assert_eq!(has_picture(&tiles(source)[index].data), Some(true));
            // 1 つ目のまとまり（静止画の情報）だけを残す
            let mut items = tiles(source);
            let size = 2 + items[index].data[1] as usize;
            items[index].data.truncate(size);
            assert_eq!(has_picture(&items[index].data), Some(false));
            let references = if items.len() > 1 { vec![(*b"auxl", 2, vec![1])] } else { vec![] };
            assert!(open_in_time(write_avif(&items, &references), format!("{index}")).is_err());
        }
    }
}

/// ICC プロファイルは、表示する画像か、並べる画像のどちらかに付いている
#[test]
fn icc_profile() {
    let nclx = make_box(b"colr", &[b"nclx", &[0, 1, 0, 13, 0, 6, 0x80]]);
    let profile = make_box(b"colr", &[b"prof", b"icc data"]);
    let file = |items: &[NewItem], references: &[(FourCC, u16, Vec<u16>)]| {
        let data = write_avif(items, references);
        AvifFile::parse(&data).unwrap().icc_profile().map(<[u8]>::to_vec)
    };
    let tile = |properties: &[&Vec<u8>]| {
        let mut item = tiles(RED).remove(0);
        item.properties.retain(|x| &x[4..8] != b"colr");
        item.properties.extend(properties.iter().map(|x| x.to_vec()));
        item
    };

    let expected = Some(b"icc data".to_vec());
    assert_eq!(file(&[tile(&[])], &[]), None);
    assert_eq!(file(&[tile(&[&nclx])], &[]), None);
    assert_eq!(file(&[tile(&[&nclx, &profile])], &[]), expected);

    let reference = [(*b"dimg", 1, vec![2])];
    assert_eq!(file(&[grid_item(1, 1, 64, 64, &[profile.clone()]), tile(&[])], &reference), expected);
    assert_eq!(file(&[grid_item(1, 1, 64, 64, &[nclx]), tile(&[&profile])], &reference), expected);
}
