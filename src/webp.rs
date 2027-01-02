//! 非可逆の WebP の圧縮。`image` クレートは可逆だけに対応しているため、libwebp を使う

use crate::rsimage_common::{RSIResult, Result};
use libwebp_sys::*;

/// 縦と横の、libwebp の上限。超えると、開けないソフトがある
pub(crate) const MAX_SIDE: u32 = 16383;

/// 非可逆圧縮の設定を作る。`method` は圧縮にかける手間（0=速い ～ 6=小さい）
pub(crate) fn config(quality: f32, method: i32) -> Result<WebPConfig> {
    unsafe {
        let mut config: WebPConfig = std::mem::zeroed();
        // 宣言とライブラリの版が合わない場合だけ失敗する
        let version = WEBP_ENCODER_ABI_VERSION as i32;
        if WebPConfigInitInternal(&mut config, WebPPreset::WEBP_PRESET_DEFAULT, quality, version) == 0 {
            return Err(RSIResult::InternalError);
        }
        config.method = method;
        Ok(config)
    }
}

/// 画素を入れる前の状態を作る。使い終わったら `WebPPictureFree` で片付ける
pub(crate) fn picture(width: u32, height: u32) -> Result<WebPPicture> {
    unsafe {
        let mut picture: WebPPicture = std::mem::zeroed();
        // 宣言とライブラリの版が合わない場合だけ失敗する
        if WebPPictureInitInternal(&mut picture, WEBP_ENCODER_ABI_VERSION as i32) == 0 {
            return Err(RSIResult::InternalError);
        }
        picture.width = width as i32;
        picture.height = height as i32;
        Ok(picture)
    }
}

/// 圧縮に失敗した理由
pub(crate) fn error(picture: &WebPPicture) -> RSIResult {
    match picture.error_code {
        WebPEncodingError::VP8_ENC_ERROR_OUT_OF_MEMORY | WebPEncodingError::VP8_ENC_ERROR_BITSTREAM_OUT_OF_MEMORY => {
            RSIResult::AllocationFailure
        }
        _ => RSIResult::EncodeFailure,
    }
}

/// 余白のない画素（`alpha` が true の場合は RGBA、false の場合は RGB）を圧縮する
///
/// 縦横は `MAX_SIDE` 以下であること。`method` は圧縮にかける手間（0=速い ～ 6=小さい）
pub(crate) fn encode(
    pixels: &[u8],
    width: u32,
    height: u32,
    alpha: bool,
    quality: f32,
    method: i32,
    icc: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let stride = width as usize * if alpha { 4 } else { 3 };
    if width > MAX_SIDE || height > MAX_SIDE || pixels.len() != stride * height as usize {
        return Err(RSIResult::InternalError);
    }

    let output = unsafe {
        let config = config(quality, method)?;
        let mut picture = picture(width, height)?;

        let mut writer: WebPMemoryWriter = std::mem::zeroed();
        WebPMemoryWriterInit(&mut writer);
        picture.writer = Some(WebPMemoryWrite);
        picture.custom_ptr = (&raw mut writer).cast();

        let import = if alpha { WebPPictureImportRGBA } else { WebPPictureImportRGB };
        let succeeded =
            import(&mut picture, pixels.as_ptr(), stride as i32) != 0 && WebPEncode(&config, &mut picture) != 0;
        let result = if succeeded {
            Ok(std::slice::from_raw_parts(writer.mem, writer.size).to_vec())
        } else {
            Err(error(&picture))
        };
        WebPPictureFree(&mut picture);
        WebPMemoryWriterClear(&mut writer);
        result?
    };
    match icc {
        Some(icc) => add_icc(&output, width, height, icc).ok_or(RSIResult::EncodeFailure),
        None => Ok(output),
    }
}

/// ICC プロファイルを付ける。libwebp が作ったデータは、透過がある場合だけ拡張形式（VP8X）になっている
fn add_icc(webp: &[u8], width: u32, height: u32, icc: &[u8]) -> Option<Vec<u8>> {
    const HEADER: usize = 12;
    const VP8X: usize = 18;
    const ICC_FLAG: u8 = 0x20;

    let mut output = Vec::with_capacity(webp.len() + VP8X + 8 + icc.len() + 1);
    output.extend(webp.get(..HEADER)?);
    let rest = if webp.get(HEADER..HEADER + 4)? == b"VP8X" {
        output.extend(webp.get(HEADER..HEADER + VP8X)?);
        &webp[HEADER + VP8X..]
    } else {
        output.extend(b"VP8X\x0A\0\0\0\0\0\0\0");
        output.extend(&(width - 1).to_le_bytes()[..3]);
        output.extend(&(height - 1).to_le_bytes()[..3]);
        &webp[HEADER..]
    };
    output[HEADER + 8] |= ICC_FLAG;

    output.extend(b"ICCP");
    output.extend(u32::try_from(icc.len()).ok()?.to_le_bytes());
    output.extend(icc);
    // 長さが奇数の場合は、1 バイト足す
    output.extend(std::iter::repeat_n(0, icc.len() % 2));
    output.extend(rest);

    let size = u32::try_from(output.len() - 8).ok()?;
    output[4..8].copy_from_slice(&size.to_le_bytes());
    Some(output)
}
