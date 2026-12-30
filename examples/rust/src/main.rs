//! 画像や PDF の各ページを、512×512 に収まる大きさの BMP で保存する。
//! 使い方: thumbnail <ファイル> <保存先のフォルダ>

mod rsimage;

use rsimage::{Document, Image};
use std::error::Error;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

const MAX_SIZE: u32 = 512;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [source, folder] = args.as_slice() else {
        return Err("使い方: thumbnail <ファイル> <保存先のフォルダ>".into());
    };
    let (source, folder) = (Path::new(source), Path::new(folder));

    let data = fs::read(source)?;
    let document = Document::open(&data)?;
    fs::create_dir_all(folder)?;
    for i in 0..document.page_count() {
        let page = document.page_info(i)?;
        let image = document.decode_page(i, MAX_SIZE, MAX_SIZE)?;
        let name = format!("{}_{}.bmp", source.file_stem().unwrap_or_default().to_string_lossy(), i + 1);
        save_bmp(&folder.join(&name), &image)?;

        let unit = if page.kind == 1 { "ポイント" } else { "ピクセル" };
        println!("{name}: {}×{} {unit} → {}×{}", page.width, page.height, image.width(), image.height());
    }
    Ok(())
}

/// BGRA の並びは、32 ビットの BMP と同じ。高さを負にすると、上の行から並ぶ
fn save_bmp(path: &Path, image: &Image) -> std::io::Result<()> {
    const HEADER_SIZE: u32 = 54;
    let pixels = image.pixels();
    let mut file = BufWriter::new(File::create(path)?);
    file.write_all(b"BM")?;
    for value in [HEADER_SIZE + pixels.len() as u32, 0, HEADER_SIZE, 40, image.width()] {
        file.write_all(&value.to_le_bytes())?;
    }
    file.write_all(&(-(image.height() as i32)).to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&32u16.to_le_bytes())?;
    file.write_all(&[0; 24])?;
    file.write_all(pixels)?;
    file.flush()
}
