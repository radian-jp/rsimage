//! AVIF の構造を読む処理と、`image` クレートが対応していない AVIF の展開
//!
//! `image` クレートは、小さい画像を並べて 1 枚にする形式（grid）と、切り抜き（clap）に対応していない。
//! これらは、中の画像を 1 枚ずつ単独の AVIF に組み直して `image` クレートで展開し、並べたり切り抜いたりする

use crate::decoder::{Result, check_canvas_size, decode_plain};
use crate::rsimage_common::RSIDecodeResult;
use image::metadata::Orientation;
use image::{DynamicImage, ImageFormat, RgbaImage};
use std::borrow::Cow;

type FourCC = [u8; 4];

const AUX_ALPHA: [&[u8]; 2] =
    [b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha", b"urn:mpeg:hevc:2015:auxid:1"];

/// 範囲外を読まないようにして、ビッグエンディアンの値を順に読む
#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, size: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(size)?;
        self.0 = tail;
        Some(head)
    }

    /// `size` バイト（0～8）の符号なし整数を読む
    fn uint(&mut self, size: usize) -> Option<u64> {
        Some(self.bytes(size)?.iter().fold(0, |value, &x| value << 8 | x as u64))
    }

    fn u32(&mut self) -> Option<u32> {
        self.uint(4).map(|x| x as u32)
    }

    fn four_cc(&mut self) -> Option<FourCC> {
        self.bytes(4)?.try_into().ok()
    }

    /// ボックスのバージョンとフラグを読む
    fn version(&mut self) -> Option<(u8, u32)> {
        let value = self.u32()?;
        Some(((value >> 24) as u8, value & 0xFF_FFFF))
    }

    /// ボックスを 1 つ読む
    fn next_box(&mut self) -> Option<BoxData<'a>> {
        let start = self.0;
        let size = self.u32()? as u64;
        let kind = self.four_cc()?;
        let size = match size {
            0 => start.len() as u64,
            1 => self.uint(8)?,
            _ => size,
        };
        let header = start.len() - self.0.len();
        let whole = start.get(..usize::try_from(size).ok()?)?;
        let body = whole.get(header..)?;
        self.0 = &start[whole.len()..];
        Some(BoxData { kind, whole, body })
    }

    fn boxes(mut self) -> impl Iterator<Item = BoxData<'a>> {
        std::iter::from_fn(move || self.next_box())
    }
}

/// ファイルを構成する 1 つのまとまり（ボックス）
#[derive(Clone, Copy)]
struct BoxData<'a> {
    kind: FourCC,
    /// 先頭の大きさと種類を含む全体
    whole: &'a [u8],
    body: &'a [u8],
}

/// ファイルに含まれる 1 つの画像
struct Item<'a> {
    id: u32,
    kind: FourCC,
    data: Cow<'a, [u8]>,
    properties: Vec<BoxData<'a>>,
}

impl<'a> Item<'a> {
    fn property(&self, kind: &FourCC) -> Option<&'a [u8]> {
        self.properties.iter().find(|x| x.kind == *kind).map(|x| x.body)
    }

    fn is_alpha(&self) -> bool {
        // 先頭の 4 バイトは、バージョンとフラグ
        self.property(b"auxC")
            .and_then(|x| x.get(4..)?.split(|&x| x == 0).next())
            .is_some_and(|x| AUX_ALPHA.contains(&x))
    }
}

/// 画像の間の関係
struct Reference {
    kind: FourCC,
    from: u32,
    to: Vec<u32>,
}

/// 小さい画像を並べる形式の、並べ方
struct Grid {
    rows: u32,
    columns: u32,
    width: u32,
    height: u32,
}

impl Grid {
    fn parse(data: &[u8]) -> Option<Self> {
        let mut reader = Reader(data);
        let _version = reader.uint(1)?;
        let size = if reader.uint(1)? & 1 == 0 { 2 } else { 4 };
        let (rows, columns) = (reader.uint(1)? as u32 + 1, reader.uint(1)? as u32 + 1);
        let (width, height) = (reader.uint(size)? as u32, reader.uint(size)? as u32);
        (width > 0 && height > 0).then_some(Self { rows, columns, width, height })
    }
}

/// AVIF ファイルの構造
pub(crate) struct AvifFile<'a> {
    primary: u32,
    items: Vec<Item<'a>>,
    references: Vec<Reference>,
}

impl<'a> AvifFile<'a> {
    /// 構造を読む。壊れている場合は None
    pub(crate) fn parse(data: &'a [u8]) -> Option<Self> {
        let meta = Reader(data).boxes().find(|x| x.kind == *b"meta")?;
        let mut reader = Reader(meta.body);
        reader.version()?;
        let boxes: Vec<_> = reader.boxes().collect();
        let find = |kind: &FourCC| boxes.iter().find(|x| x.kind == *kind).map(|x| x.body);

        let mut reader = Reader(find(b"pitm")?);
        let (version, _) = reader.version()?;
        let primary = reader.uint(if version == 0 { 2 } else { 4 })? as u32;

        let mut items = read_items(find(b"iinf")?)?;
        read_locations(find(b"iloc")?, data, find(b"idat").unwrap_or_default(), &mut items)?;
        read_properties(find(b"iprp")?, &mut items)?;
        let references = find(b"iref").map_or(Some(vec![]), read_references)?;
        Some(Self { primary, items, references })
    }

    fn item(&self, id: u32) -> Option<&Item<'a>> {
        self.items.iter().find(|x| x.id == id)
    }

    /// `image` クレートでは展開できず、`decode` で展開する必要があるかどうか
    pub(crate) fn needs_decode(&self) -> bool {
        self.item(self.primary)
            .is_some_and(|x| x.kind == *b"grid" || x.property(b"clap").is_some())
    }

    /// 表示する画像を `image` クレートに渡してよいかどうかを調べる
    pub(crate) fn check(&self) -> Result<()> {
        let item = self.item(self.primary).ok_or(RSIDecodeResult::HeaderParseFailure)?;
        check_picture(&item.data)?;
        self.alpha_of(item.id).map_or(Ok(()), |x| check_picture(&x.data))
    }

    /// 回転（irot）と反転（imir）を取得する
    ///
    /// AVIF では Exif の向きを表示に使わない仕様のため、Exif は参照しない
    pub(crate) fn orientation(&self) -> Orientation {
        let Some(item) = self.item(self.primary) else {
            return Orientation::NoTransforms;
        };
        let value = |kind| item.property(kind).and_then(|x| x.first().copied());
        let rotation = value(b"irot").map_or(0, |x| x & 3);
        // 0=上下、1=左右
        let mirror = value(b"imir").map(|x| x & 1);

        // irot は反時計回りに 90 度単位、Orientation は時計回り。回転してから反転する
        match (rotation, mirror) {
            (0, None) => Orientation::NoTransforms,
            (1, None) => Orientation::Rotate270,
            (2, None) => Orientation::Rotate180,
            (_, None) => Orientation::Rotate90,
            (0, Some(1)) => Orientation::FlipHorizontal,
            (1, Some(1)) => Orientation::Rotate270FlipH,
            (2, Some(1)) => Orientation::FlipVertical,
            (_, Some(1)) => Orientation::Rotate90FlipH,
            // 上下の反転は、180 度の回転と左右の反転を合わせたものと同じ
            (0, Some(_)) => Orientation::FlipVertical,
            (1, Some(_)) => Orientation::Rotate90FlipH,
            (2, Some(_)) => Orientation::FlipHorizontal,
            (_, Some(_)) => Orientation::Rotate270FlipH,
        }
    }

    /// ICC プロファイルを取得する。並べる形式では、並べる画像の側に付いている場合がある
    pub(crate) fn icc_profile(&self) -> Option<&'a [u8]> {
        let tile = self.tiles_of(self.primary).and_then(|x| self.item(*x.first()?));
        [self.item(self.primary), tile].into_iter().flatten().flat_map(|x| &x.properties).find_map(|x| {
            // colr には、ICC プロファイルのほかに、色の種類を番号で表したもの（nclx）もある
            let (kind, profile) = x.body.split_at_checked(4)?;
            (x.kind == *b"colr" && matches!(kind, b"prof" | b"rICC")).then_some(profile)
        })
    }

    /// 並べる処理と切り抜きをして展開する。向きは直さない
    pub(crate) fn decode(&self) -> Result<RgbaImage> {
        let item = self.item(self.primary).ok_or(RSIDecodeResult::HeaderParseFailure)?;
        let image = if item.kind == *b"grid" {
            self.decode_grid(item)?
        } else {
            decode_item(item, self.alpha_of(item.id))?
        };

        // 正しくない切り抜きは無視して、全体を表示する
        match item.property(b"clap").and_then(|x| clean_aperture(x, image.dimensions())) {
            Some((x, y, width, height)) if (width, height) != image.dimensions() => {
                Ok(image::imageops::crop_imm(&image, x, y, width, height).to_image())
            }
            _ => Ok(image),
        }
    }

    fn decode_grid(&self, item: &Item) -> Result<RgbaImage> {
        const BROKEN: RSIDecodeResult = RSIDecodeResult::HeaderParseFailure;
        let grid = Grid::parse(&item.data).ok_or(BROKEN)?;
        let count = (grid.rows * grid.columns) as usize;
        let tiles = self.tiles_of(item.id).filter(|x| x.len() == count).ok_or(BROKEN)?;

        // 透明度は、全体で 1 つの grid になっている場合と、並べる画像ごとに付いている場合がある
        let alpha_tiles = self
            .alpha_of(item.id)
            .filter(|x| x.kind == *b"grid")
            .and_then(|x| self.tiles_of(x.id))
            .filter(|x| x.len() == count);

        let mut canvas: Option<RgbaImage> = None;
        let mut tile_size = (0, 0);
        for (index, &id) in tiles.iter().enumerate() {
            let tile = self.item(id).ok_or(BROKEN)?;
            let alpha = match alpha_tiles {
                Some(x) => Some(self.item(x[index]).ok_or(BROKEN)?),
                None => self.alpha_of(id),
            };
            let image = decode_item(tile, alpha)?;

            let canvas = match &mut canvas {
                Some(x) => x,
                None => {
                    // 並べる画像は、すべて同じ大きさ。隙間ができる場合や、はみ出すだけの画像がある場合は、壊れたファイルとみなす
                    tile_size = image.dimensions();
                    let fits = |tile: u32, count: u32, size: u32| {
                        let (tile, count, size) = (tile as u64, count as u64, size as u64);
                        tile * count >= size && tile * (count - 1) < size
                    };
                    if !fits(tile_size.0, grid.columns, grid.width) || !fits(tile_size.1, grid.rows, grid.height) {
                        return Err(BROKEN);
                    }
                    check_canvas_size(grid.width, grid.height)?;
                    canvas.insert(RgbaImage::new(grid.width, grid.height))
                }
            };
            if image.dimensions() != tile_size {
                return Err(BROKEN);
            }

            let (row, column) = (index as u32 / grid.columns, index as u32 % grid.columns);
            copy_tile(canvas, &image, column * tile_size.0, row * tile_size.1);
        }
        canvas.ok_or(BROKEN)
    }

    /// grid に並べる画像の番号
    fn tiles_of(&self, id: u32) -> Option<&[u32]> {
        self.references
            .iter()
            .find(|x| x.kind == *b"dimg" && x.from == id)
            .map(|x| x.to.as_slice())
    }

    /// 透明度を表す画像
    fn alpha_of(&self, id: u32) -> Option<&Item<'a>> {
        self.references
            .iter()
            .filter(|x| x.kind == *b"auxl" && x.to.contains(&id))
            .filter_map(|x| self.item(x.from))
            .find(|x| x.is_alpha())
    }
}

/// `image` を `canvas` の指定の位置に書き込む。はみ出す部分は捨てる
fn copy_tile(canvas: &mut RgbaImage, image: &RgbaImage, x: u32, y: u32) {
    let (canvas_width, x) = (canvas.width() as usize, x as usize);
    let width = (image.width() as usize).min(canvas_width - x);
    let rows = canvas.chunks_exact_mut(canvas_width * 4).skip(y as usize);
    for (to, from) in rows.zip(image.chunks_exact(image.width() as usize * 4)) {
        to[x * 4..(x + width) * 4].copy_from_slice(&from[..width * 4]);
    }
}

/// 1 枚の画像を、単独の AVIF に組み直して展開する
fn decode_item(item: &Item, alpha: Option<&Item>) -> Result<RgbaImage> {
    if item.kind != *b"av01" {
        return Err(RSIDecodeResult::UnsupportedFormat);
    }

    let alpha = alpha.filter(|x| x.kind == *b"av01");
    check_picture(&item.data)?;
    alpha.map_or(Ok(()), |x| check_picture(&x.data))?;

    // 切り抜きと向きは後で処理するため、展開に必要な情報だけを写す
    let new_item = |item: &Item| NewItem {
        kind: *b"av01",
        data: item.data.to_vec(),
        properties: item
            .properties
            .iter()
            .filter(|x| matches!(&x.kind, b"ispe" | b"pixi" | b"av1C" | b"auxC"))
            .map(|x| x.whole.to_vec())
            .collect(),
    };
    let mut items = vec![new_item(item)];
    let mut references = vec![];
    if let Some(alpha) = alpha {
        items.push(new_item(alpha));
        references.push((*b"auxl", 2, vec![1]));
    }
    decode_plain(&write_avif(&items, &references), ImageFormat::Avif).map(DynamicImage::into_rgba8)
}

/// AV1 のデータに、表示する絵が含まれているかどうかを調べる
///
/// `image` クレートは、絵が含まれていない場合に、出力されるのを待ち続けて終わらない
fn check_picture(data: &[u8]) -> Result<()> {
    has_picture(data).filter(|&x| x).map(|_| ()).ok_or(RSIDecodeResult::FrameDecodeFailure)
}

fn has_picture(data: &[u8]) -> Option<bool> {
    const SEQUENCE_HEADER: u64 = 1;
    const FRAME_HEADER: u64 = 3;
    const TILE_GROUP: u64 = 4;
    const FRAME: u64 = 6;

    let mut reader = Reader(data);
    // 静止画用の短いヘッダーでは、必ず表示する絵になる
    let mut always_shown = false;
    let mut shown = false;
    let mut has_frame = false;
    while !reader.0.is_empty() {
        let header = reader.uint(1)?;
        if header & 4 != 0 {
            reader.uint(1)?;
        }
        let size = if header & 2 != 0 { read_leb128(&mut reader)? } else { reader.0.len() };
        let body = reader.bytes(size)?;
        let first = body.first().copied().unwrap_or_default();
        let kind = header >> 3 & 0xF;
        match kind {
            SEQUENCE_HEADER => always_shown = first & 8 != 0,
            FRAME_HEADER | FRAME => {
                let show_existing = !always_shown && first & 0x80 != 0;
                if show_existing && has_frame {
                    return Some(true);
                }
                shown = always_shown || (!show_existing && first & 0x10 != 0);
            }
            _ => {}
        }
        if matches!(kind, TILE_GROUP | FRAME) {
            has_frame = true;
            if shown {
                return Some(true);
            }
        }
    }
    Some(false)
}

/// 7 ビットずつに分けて書かれた整数を読む
fn read_leb128(reader: &mut Reader) -> Option<usize> {
    let mut value = 0u64;
    for index in 0..8 {
        let byte = reader.uint(1)?;
        value |= (byte & 0x7F) << (index * 7);
        if byte & 0x80 == 0 {
            return usize::try_from(value).ok();
        }
    }
    None
}

/// 切り抜く範囲（左、上、幅、高さ）を求める。画像に収まらない場合は None
fn clean_aperture(data: &[u8], (width, height): (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let mut reader = Reader(data);
    let mut fraction = |signed: bool| {
        let (n, d) = (reader.u32()?, reader.u32()?);
        let n = if signed { n as i32 as f64 } else { n as f64 };
        (d != 0).then(|| n / d as f64)
    };
    let (crop_width, crop_height) = (fraction(false)?, fraction(false)?);
    let (offset_x, offset_y) = (fraction(true)?, fraction(true)?);

    // 位置は、画像の中心から切り抜く範囲の中心までのずれで表されている
    let range = |size: u32, crop: f64, offset: f64| {
        let start = (offset + (size as f64 - crop) / 2.0).round();
        let crop = crop.round();
        (start >= 0.0 && crop >= 1.0 && start + crop <= size as f64).then_some((start as u32, crop as u32))
    };
    let (x, crop_width) = range(width, crop_width, offset_x)?;
    let (y, crop_height) = range(height, crop_height, offset_y)?;
    Some((x, y, crop_width, crop_height))
}

/// 画像の一覧（iinf）を読む
fn read_items<'a>(data: &[u8]) -> Option<Vec<Item<'a>>> {
    let mut reader = Reader(data);
    let (version, _) = reader.version()?;
    reader.uint(if version == 0 { 2 } else { 4 })?;

    let mut items = vec![];
    for entry in reader.boxes().filter(|x| x.kind == *b"infe") {
        let mut reader = Reader(entry.body);
        let (version, _) = reader.version()?;
        // 種類が書かれているのは、バージョン 2 以降
        if version < 2 {
            continue;
        }
        let id = reader.uint(if version == 2 { 2 } else { 4 })? as u32;
        let _protection = reader.uint(2)?;
        items.push(Item { id, kind: reader.four_cc()?, data: Cow::Borrowed(&[]), properties: vec![] });
    }
    Some(items)
}

/// 画像のデータの場所（iloc）を読み、`items` に設定する
fn read_locations<'a>(data: &[u8], file: &'a [u8], idat: &'a [u8], items: &mut [Item<'a>]) -> Option<()> {
    let mut reader = Reader(data);
    let (version, _) = reader.version()?;
    let sizes = reader.uint(2)? as usize;
    let nibble = |shift: usize| sizes >> shift & 0xF;
    let (offset_size, length_size, base_size) = (nibble(12), nibble(8), nibble(4));
    let index_size = if version == 0 { 0 } else { nibble(0) };
    if [offset_size, length_size, base_size, index_size].iter().any(|&x| x > 8) {
        return None;
    }

    let id_size = if version < 2 { 2 } else { 4 };
    for _ in 0..reader.uint(id_size)? {
        let id = reader.uint(id_size)? as u32;
        let method = if version == 0 { 0 } else { reader.uint(2)? & 0xF };
        let _reference = reader.uint(2)?;
        let base = reader.uint(base_size)?;
        let source = match method {
            0 => Some(file),
            1 => Some(idat),
            _ => None,
        };

        let mut extents = vec![];
        for _ in 0..reader.uint(2)? {
            reader.uint(index_size)?;
            let start = usize::try_from(base.checked_add(reader.uint(offset_size)?)?).ok()?;
            let length = usize::try_from(reader.uint(length_size)?).ok()?;
            let Some(rest) = source.and_then(|x| x.get(start..)) else {
                continue;
            };
            // 長さが 0 の場合は、末尾まで
            extents.push(if length == 0 { rest } else { rest.get(..length)? });
        }
        if let Some(item) = items.iter_mut().find(|x| x.id == id) {
            item.data = match extents.as_slice() {
                [one] => Cow::Borrowed(*one),
                // 同じ場所を繰り返し指定してメモリを使い切るファイルを防ぐ
                many if many.iter().map(|x| x.len()).sum::<usize>() <= file.len() => Cow::Owned(many.concat()),
                _ => return None,
            };
        }
    }
    Some(())
}

/// 画像の情報（iprp）を読み、`items` に設定する
fn read_properties<'a>(data: &'a [u8], items: &mut [Item<'a>]) -> Option<()> {
    let boxes: Vec<_> = Reader(data).boxes().collect();
    let container = boxes.iter().find(|x| x.kind == *b"ipco")?;
    let properties: Vec<_> = Reader(container.body).boxes().collect();

    for association in boxes.iter().filter(|x| x.kind == *b"ipma") {
        let mut reader = Reader(association.body);
        let (version, flags) = reader.version()?;
        for _ in 0..reader.u32()? {
            let id = reader.uint(if version == 0 { 2 } else { 4 })? as u32;
            let mut item = items.iter_mut().find(|x| x.id == id);
            for _ in 0..reader.uint(1)? {
                // 最上位のビットは、対応が必須かどうか。番号は 1 から始まり、0 は無効
                let index = if flags & 1 == 0 { reader.uint(1)? & 0x7F } else { reader.uint(2)? & 0x7FFF };
                let property = (index as usize).checked_sub(1).and_then(|x| properties.get(x));
                if let (Some(item), Some(property)) = (&mut item, property) {
                    item.properties.push(*property);
                }
            }
        }
    }
    Some(())
}

/// 画像の間の関係（iref）を読む
fn read_references(data: &[u8]) -> Option<Vec<Reference>> {
    let mut reader = Reader(data);
    let (version, _) = reader.version()?;
    let id_size = if version == 0 { 2 } else { 4 };
    reader
        .boxes()
        .map(|x| {
            let mut reader = Reader(x.body);
            let from = reader.uint(id_size)? as u32;
            let count = reader.uint(2)?;
            let to = (0..count).map(|_| reader.uint(id_size).map(|x| x as u32)).collect::<Option<_>>()?;
            Some(Reference { kind: x.kind, from, to })
        })
        .collect()
}

/// `write_avif` で書き込む画像
struct NewItem {
    kind: FourCC,
    data: Vec<u8>,
    /// ボックスの形になっている情報
    properties: Vec<Vec<u8>>,
}

fn make_box(kind: &FourCC, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    [&(body.len() as u32 + 8).to_be_bytes(), kind.as_slice(), &body].concat()
}

/// AVIF ファイルを作る。画像の番号は 1 から順に付け、最初のものを表示する画像とする
///
/// `references` は、関係の種類、元の番号、先の番号の組
fn write_avif(items: &[NewItem], references: &[(FourCC, u16, Vec<u16>)]) -> Vec<u8> {
    const VERSION_0: &[u8] = &[0; 4];
    let count = items.len() as u16;

    let mut entries = vec![];
    let mut properties = vec![];
    let mut associations = vec![];
    let mut property_index = 0u8;
    for (item, id) in items.iter().zip(1u16..) {
        entries.extend(make_box(b"infe", &[&[2, 0, 0, 0], &id.to_be_bytes(), &[0, 0], &item.kind, &[0]]));
        associations.extend(id.to_be_bytes());
        associations.push(item.properties.len() as u8);
        for property in &item.properties {
            property_index += 1;
            let required = matches!(&property[4..8], b"av1C" | b"clap" | b"irot" | b"imir");
            associations.push(property_index | if required { 0x80 } else { 0 });
            properties.extend(property);
        }
    }
    let references: Vec<u8> = references
        .iter()
        .flat_map(|(kind, from, to)| {
            let ids: Vec<u8> = to.iter().flat_map(|x| x.to_be_bytes()).collect();
            make_box(kind, &[&from.to_be_bytes(), &(to.len() as u16).to_be_bytes(), &ids])
        })
        .collect();

    let header = make_box(b"ftyp", &[b"avif", &[0; 4], b"mif1miaf"]);
    let meta = |data_start: usize| {
        let mut offset = data_start as u32;
        let mut locations = vec![];
        for (item, id) in items.iter().zip(1u16..) {
            let size = item.data.len() as u32;
            // 番号、データの参照先（このファイル）、分割の数（1）、位置、長さ
            locations.extend([id.to_be_bytes(), [0, 0], [0, 1]].concat());
            locations.extend([offset.to_be_bytes(), size.to_be_bytes()].concat());
            offset += size;
        }
        make_box(b"meta", &[
            VERSION_0,
            &make_box(b"hdlr", &[VERSION_0, &[0; 4], b"pict", &[0; 13]]),
            &make_box(b"pitm", &[VERSION_0, &[0, 1]]),
            &make_box(b"iloc", &[VERSION_0, &[0x44, 0], &count.to_be_bytes(), &locations]),
            &make_box(b"iinf", &[VERSION_0, &count.to_be_bytes(), &entries]),
            &make_box(b"iref", &[VERSION_0, &references]),
            &make_box(b"iprp", &[
                &make_box(b"ipco", &[&properties]),
                &make_box(b"ipma", &[VERSION_0, &(count as u32).to_be_bytes(), &associations]),
            ]),
        ])
    };
    // データの位置を書くため、先に大きさを求める
    let data_start = header.len() + meta(0).len() + 8;
    let data: Vec<_> = items.iter().map(|x| x.data.as_slice()).collect();
    [header, meta(data_start), make_box(b"mdat", &data)].concat()
}

#[cfg(test)]
#[path = "avif_tests.rs"]
mod tests;
