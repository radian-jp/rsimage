//! 画像に埋め込まれた ICC プロファイルによる、色の変換

use crate::rsimage_common::RSIPixelFormat;
use image::RgbaImage;
use moxcms::{CmsError, ColorProfile, Layout, Transform8BitExecutor, TransformOptions};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

/// 画素の色を、ICC プロファイルが表す色から sRGB に変換する。
///
/// sRGB のプロファイルの場合は変換を省く。プロファイルが壊れている場合は、変換せずにそのまま使う
pub(crate) fn to_srgb(image: &mut RgbaImage, icc: &[u8], format: RSIPixelFormat) {
    // 画像そのものは展開できているので、壊れたプロファイルでパニックが起きても、失敗にはしない
    let transform = catch_unwind(AssertUnwindSafe(|| create_transform(icc)));
    if let Ok(Ok(Some(transform))) = transform {
        let _ = catch_unwind(AssertUnwindSafe(|| convert(image, &*transform, format)));
    }
}

/// 変換を作る。変換しても色がほとんど変わらない場合は None
fn create_transform(icc: &[u8]) -> Result<Option<Arc<Transform8BitExecutor>>, CmsError> {
    let transform = ColorProfile::new_from_slice(icc)?.create_transform_8bit(
        Layout::Rgba,
        &ColorProfile::new_srgb(),
        Layout::Rgba,
        TransformOptions::default(),
    )?;

    // sRGB のプロファイルは、作ったソフトによって内容が少しずつ違うため、代表的な色を変換した結果で判断する
    let mut colors = vec![];
    for i in 0..6 * 6 * 6u32 {
        colors.extend([i / 36, i / 6 % 6, i % 6].map(|x| x as u8 * 51));
        colors.push(255);
    }
    for i in 0..=255 {
        colors.extend([i, i, i, 255]);
    }
    let mut converted = vec![0; colors.len()];
    transform.transform(&colors, &mut converted)?;
    let is_srgb = colors.iter().zip(&converted).all(|(a, b)| a.abs_diff(*b) <= 1);
    Ok((!is_srgb).then_some(transform))
}

fn convert(image: &mut RgbaImage, transform: &Transform8BitExecutor, format: RSIPixelFormat) -> Result<(), CmsError> {
    let size = image.width() as usize * 4;
    let mut source = vec![0; size];
    for row in image.chunks_exact_mut(size) {
        source.copy_from_slice(row);
        if format == RSIPixelFormat::BGRA {
            swap_red_and_blue(&mut source);
        }
        transform.transform(&source, row)?;
        if format == RSIPixelFormat::BGRA {
            swap_red_and_blue(row);
        }
    }
    Ok(())
}

/// RGBA と BGRA を入れ替える
pub(crate) fn swap_red_and_blue(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

#[cfg(test)]
#[path = "color_tests.rs"]
mod tests;
