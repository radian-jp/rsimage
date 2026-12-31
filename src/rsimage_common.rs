use std::ffi::c_void;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RSIResult {
    Ok = 0,
    InvalidInput = -1,
    HeaderParseFailure = -2,
    FrameDecodeFailure = -3,
    AllocationFailure = -4,
    /// 元のファイルが、対応していない形式
    UnsupportedFormat = -5,
    /// デコーダー内部の想定外のエラー
    InternalError = -6,
    /// パスワードが必要な PDF
    PasswordRequired = -7,
    /// 画素を圧縮できない
    EncodeFailure = -8,
    /// 圧縮後の形式や設定に対応していない
    UnsupportedOutput = -9,
}

pub(crate) type Result<T> = std::result::Result<T, RSIResult>;

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RSIPixelFormat {
    RGBA = 0,
    BGRA = 1,
}

#[repr(C)]
pub struct RSIDecodedImage {
    pub width: u32,
    pub height: u32,
    pub size: usize,
    
    // Rust側で割り当てたポインタ(rsimage_free での解放が必要)
    pub image_data: *mut u8,

    /// 他言語から渡された画像オブジェクトへのハンドル
    pub image_object_handle: *mut std::ffi::c_void,
}

/// 外部バッファ情報（他言語から渡される）
#[repr(C)]
pub struct RSIExternalBuffer {
    /// ピクセルバッファ先頭
    pub data: *mut u8,

    /// バッファサイズ
    pub capacity: usize,

    /// 画像オブジェクト自体へのハンドル
    /// 例: GCHandle.ToIntPtr(handle) で得た IntPtr
    pub image_object_handle: *mut c_void,
}

/// メモリの確保関数（失敗した場合は null を返す）
pub type RSIAllocateFn = extern "system" fn(size: usize) -> *mut u8;

/// 他言語から渡されるバッファ確保コールバック
/// width, height, required_bytes: 必要なサイズ
/// user_data: 他言語から渡される任意のデータ
/// out_buffer: 返すバッファ情報
/// 戻り値: 成功時は Ok, 割り当て失敗時は AllocationFailure
pub type RSIAllocateExternalBufferFn = unsafe extern "system" fn(
    width: u32,
    height: u32,
    required_bytes: usize,
    user_data: *mut c_void,
    out_buffer: *mut RSIExternalBuffer,
) -> RSIResult;

/// リサイズフィルタ選択
#[repr(i32)]
#[derive(Debug, PartialEq)]
pub enum RSIResizeFilter {
    Nearest = 0,      // 最近傍補間
    Triangle = 1,     // 双一次補間 (バイリニア)
    CatmullRom = 2,   // 双三次補間 (Catmull-Rom)
    Gaussian = 3,     // ガウス補間
    Lanczos3 = 4,     // ランツォス補間 (ウィンドウ 3)
}

/// rsimage メモリアロケーション関数
///
/// # 引数
/// - `size`: 確保するメモリサイズ
///
/// # 戻り値
/// - 確保されたメモリのポインタ
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_alloc(size: usize) -> *mut u8 {
    if size == 0 {
        return std::ptr::null_mut();
    }
    unsafe { libc::malloc(size) as *mut u8 }
}

/// rsimage メモリ解放関数
///
/// # 引数
/// - rsimageにより割り当てられたポインタ (`RsDecodedImage` の `image_data` など)
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_free(image_data: *mut u8) {
    if image_data.is_null() {
        return;
    }
    unsafe { libc::free(image_data as *mut c_void) };
}
