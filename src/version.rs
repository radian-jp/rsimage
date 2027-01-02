//! DLL の版

/// Cargo.toml に書いた版の数字の 1 つ。1 バイトに収まらない場合は、ビルドを失敗させる
const fn part(text: &str) -> u32 {
    match u8::from_str_radix(text, 10) {
        Ok(value) => value as u32,
        Err(_) => panic!("版の数字は 255 まで"),
    }
}

const VERSION: u32 = part(env!("CARGO_PKG_VERSION_MAJOR")) << 16
    | part(env!("CARGO_PKG_VERSION_MINOR")) << 8
    | part(env!("CARGO_PKG_VERSION_PATCH"));

/// DLL の版を返す。`0x00MMmmpp` の形で、0.2.0 の場合は `0x000200`
#[unsafe(no_mangle)]
pub extern "system" fn rsimage_version() -> u32 {
    VERSION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_package() {
        let version = rsimage_version();
        let text = format!("{}.{}.{}", version >> 16, version >> 8 & 0xFF, version & 0xFF);
        assert_eq!(text, env!("CARGO_PKG_VERSION"));
    }
}
