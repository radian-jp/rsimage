//! 画像を JPEG、PNG、WebP、AVIF に圧縮して保存する。
//! 使い方: encode <ファイル> <保存先のフォルダ>

mod rsimage;

use rsimage::{Image, encode};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

/// `RSIFileFormat` の値と拡張子
const FORMATS: [(i32, &str); 4] = [(1, "jpg"), (2, "png"), (3, "webp"), (4, "avif")];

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
        return Err("使い方: encode <ファイル> <保存先のフォルダ>".into());
    };
    let (source, folder) = (Path::new(source), Path::new(folder));

    let image = Image::decode(&fs::read(source)?)?;
    fs::create_dir_all(folder)?;
    for (format, extension) in FORMATS {
        let file = encode(&image, format, 80)?;
        let name = format!("{}_encoded.{extension}", source.file_stem().unwrap_or_default().to_string_lossy());
        fs::write(folder.join(&name), file.bytes())?;
        println!("{name}: {} バイト", file.bytes().len());
    }
    Ok(())
}
