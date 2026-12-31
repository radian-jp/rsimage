//! 非可逆の WebP の圧縮。`image` クレートは可逆だけに対応しているため、libwebp を使う

use crate::encoder::{RSIEncodeResult, Result};
use libwebp_sys::*;

/// 余白のない画素（`alpha` が true の場合は RGBA、false の場合は RGB）を圧縮する
///
/// 縦横は 16383 以下であること。`method` は圧縮にかける手間（0=速い ～ 6=小さい）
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
    if width > 16383 || height > 16383 || pixels.len() != stride * height as usize {
        return Err(RSIEncodeResult::InternalError);
    }

    let output = unsafe {
        let mut config: WebPConfig = std::mem::zeroed();
        let mut picture: WebPPicture = std::mem::zeroed();
        // どちらも、宣言とライブラリの版が合わない場合だけ失敗する
        let version = WEBP_ENCODER_ABI_VERSION as i32;
        if WebPConfigInitInternal(&mut config, WebPPreset::WEBP_PRESET_DEFAULT, quality, version) == 0
            || WebPPictureInitInternal(&mut picture, version) == 0
        {
            return Err(RSIEncodeResult::InternalError);
        }
        config.method = method;

        let mut writer: WebPMemoryWriter = std::mem::zeroed();
        WebPMemoryWriterInit(&mut writer);
        picture.width = width as i32;
        picture.height = height as i32;
        picture.writer = Some(WebPMemoryWrite);
        picture.custom_ptr = (&raw mut writer).cast();

        let import = if alpha { WebPPictureImportRGBA } else { WebPPictureImportRGB };
        let succeeded =
            import(&mut picture, pixels.as_ptr(), stride as i32) != 0 && WebPEncode(&config, &mut picture) != 0;
        let result = if succeeded {
            Ok(std::slice::from_raw_parts(writer.mem, writer.size).to_vec())
        } else if matches!(
            picture.error_code,
            WebPEncodingError::VP8_ENC_ERROR_OUT_OF_MEMORY | WebPEncodingError::VP8_ENC_ERROR_BITSTREAM_OUT_OF_MEMORY
        ) {
            Err(RSIEncodeResult::AllocationFailure)
        } else {
            Err(RSIEncodeResult::EncodeFailure)
        };
        WebPPictureFree(&mut picture);
        WebPMemoryWriterClear(&mut writer);
        result?
    };
    match icc {
        Some(icc) => add_icc(&output, width, height, icc).ok_or(RSIEncodeResult::EncodeFailure),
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
