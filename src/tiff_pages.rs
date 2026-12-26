//! TIFF のページを調べる
//!
//! image クレートは最初のページしか展開できない。ページの情報（IFD）はファイル内に連結されているため、
//! 位置を調べておき、先頭にある「最初のページの位置」を差し替えて渡すことで、2 ページ目以降を展開する

use crate::decoder::Result;
use crate::rsimage_common::RSIDecodeResult;
use image::metadata::Orientation;
use std::collections::HashSet;
use std::io::{BufRead, Read, Seek, SeekFrom};

/// ページ数の上限
const MAX_PAGES: usize = 65536;

const TAG_NEW_SUBFILE_TYPE: u16 = 254;
const TAG_SUBFILE_TYPE: u16 = 255;
const TAG_WIDTH: u16 = 256;
const TAG_HEIGHT: u16 = 257;
const TAG_ORIENTATION: u16 = 274;

const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_LONG8: u16 = 16;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TiffPage {
    /// 向きを直す前の大きさ
    pub size: (u32, u32),
    pub orientation: Orientation,

    /// このページが最初のページになるようにしたヘッダー
    header: Header,
}

/// ファイルのヘッダー。通常の TIFF は 8 バイト、BigTIFF は 16 バイト
#[derive(Debug, Clone, Copy, PartialEq)]
struct Header {
    bytes: [u8; 16],
    length: usize,
}

impl TiffPage {
    /// このページだけを展開するための Reader を作る。`data` はコピーしない
    pub fn reader<'a>(&self, data: &'a [u8]) -> TiffPageReader<'a> {
        TiffPageReader { data, header: self.header, position: 0 }
    }
}

/// 数値の読み取り。範囲外の場合は None
struct Parser<'a> {
    data: &'a [u8],
    is_little_endian: bool,
    is_big_tiff: bool,
}

impl Parser<'_> {
    fn number(&self, position: u64, size: usize) -> Option<u64> {
        let start = usize::try_from(position).ok()?;
        let bytes = self.data.get(start..start.checked_add(size)?)?;
        let append = |value: u64, &byte: &u8| value << 8 | byte as u64;
        Some(if self.is_little_endian { bytes.iter().rev().fold(0, append) } else { bytes.iter().fold(0, append) })
    }

    /// 1 つのページの情報を読む。戻り値は、縮小版などを除いたページと、次のページの情報の位置
    fn read_page(&self, position: u64) -> Option<(Option<TiffPage>, u64)> {
        let (count_size, entry_size, offset_size) = if self.is_big_tiff { (8, 20, 8) } else { (2, 12, 4) };
        let count = self.number(position, count_size)?;
        let entries = position.checked_add(count_size as u64)?;
        let end = entries.checked_add(count.checked_mul(entry_size)?)?;
        let next = self.number(end, offset_size)?;

        let (mut width, mut height, mut orientation, mut is_sub_image) = (0, 0, 1, false);
        for entry in (entries..end).step_by(entry_size as usize) {
            let tag = self.number(entry, 2)? as u16;
            let value_position = entry + if self.is_big_tiff { 12 } else { 8 };
            let value = match self.number(entry + 2, 2)? as u16 {
                TYPE_SHORT => self.number(value_position, 2)?,
                TYPE_LONG => self.number(value_position, 4)?,
                TYPE_LONG8 if self.is_big_tiff => self.number(value_position, 8)?,
                _ => continue,
            };
            match tag {
                TAG_WIDTH => width = value,
                TAG_HEIGHT => height = value,
                TAG_ORIENTATION => orientation = value,
                // 1: 縮小版、4: 透明部分のマスク
                TAG_NEW_SUBFILE_TYPE => is_sub_image |= value & 5 != 0,
                // 2: 縮小版（古い形式の指定）
                TAG_SUBFILE_TYPE => is_sub_image |= value == 2,
                _ => {}
            }
        }

        let page = (!is_sub_image).then(|| TiffPage {
            size: (width.min(u32::MAX as u64) as u32, height.min(u32::MAX as u64) as u32),
            orientation: Orientation::from_exif(orientation.min(255) as u8).unwrap_or(Orientation::NoTransforms),
            header: self.header(position),
        });
        Some((page, next))
    }

    fn header(&self, first_page: u64) -> Header {
        let (offset, size) = if self.is_big_tiff { (8, 8) } else { (4, 4) };
        let length = offset + size;
        let mut bytes = [0; 16];
        bytes[..offset].copy_from_slice(&self.data[..offset]);
        for i in 0..size {
            let shift = if self.is_little_endian { i } else { size - 1 - i } * 8;
            bytes[offset + i] = (first_page >> shift) as u8;
        }
        Header { bytes, length }
    }
}

/// ページの一覧を作る。途中から壊れている場合は、読めたページだけを返す
pub(crate) fn find_pages(data: &[u8]) -> Result<Vec<TiffPage>> {
    let is_little_endian = data.starts_with(b"II");
    let mut parser = Parser { data, is_little_endian, is_big_tiff: false };
    parser.is_big_tiff = parser.number(2, 2) == Some(43);
    let first = if parser.is_big_tiff { parser.number(8, 8) } else { parser.number(4, 4) };
    let first = first.ok_or(RSIDecodeResult::HeaderParseFailure)?;

    let mut pages = vec![];
    let mut visited = HashSet::new();
    let mut position = first;
    while position != 0 && pages.len() < MAX_PAGES && visited.len() < MAX_PAGES * 2 && visited.insert(position) {
        let Some((page, next)) = parser.read_page(position) else { break };
        pages.extend(page);
        position = next;
    }

    // 縮小版しかない場合や、最初のページから読めない場合は、判断を image クレートに任せる
    if pages.is_empty() {
        let (size, orientation) = ((0, 0), Orientation::NoTransforms);
        pages.push(TiffPage { size, orientation, header: parser.header(first) });
    }
    Ok(pages)
}

/// ヘッダーだけを差し替えて、ファイルの内容を読み取る
pub(crate) struct TiffPageReader<'a> {
    data: &'a [u8],
    header: Header,
    position: u64,
}

impl BufRead for TiffPageReader<'_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        let position = self.position.min(self.data.len() as u64) as usize;
        Ok(if position < self.header.length {
            &self.header.bytes[position..self.header.length]
        } else {
            &self.data[position..]
        })
    }

    fn consume(&mut self, amount: usize) {
        self.position += amount as u64;
    }
}

impl Read for TiffPageReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let length = self.fill_buf()?.read(buffer)?;
        self.consume(length);
        Ok(length)
    }
}

impl Seek for TiffPageReader<'_> {
    fn seek(&mut self, target: SeekFrom) -> std::io::Result<u64> {
        let position = match target {
            SeekFrom::Start(x) => Some(x),
            SeekFrom::End(x) => (self.data.len() as u64).checked_add_signed(x),
            SeekFrom::Current(x) => self.position.checked_add_signed(x),
        };
        self.position = position.ok_or(std::io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}
