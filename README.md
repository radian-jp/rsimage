# rsimage

画像と PDF を、RGBA か BGRA の画素に展開するライブラリです。画素を画像ファイルの形式に圧縮したり、画像ファイルを別の形式に変換したりすることもできます。Rust で書かれていて、C 形式の API なので、C#、C++ などから使えます。

画像・動画ビューアーの [IMV](https://github.com/radian-jp/IMV.Avalonia) のために作ったものです。

- **メモリ上のデータだけを扱う**: ファイルを開いたり保存したりする API はありません。読み書きは呼び出す側で行います（例外は、[PDF のフォント](#フォント)だけです）
- **形式は自動で判別**: 拡張子は使いません
- **向きを直して出力**: Exif などの向きの情報がある画像は、正しい向きにします
- **縮小しながら展開**: サムネイルを速く作れます。JPEG は、展開する時点で小さくします
- **出力先を選べる**: 呼び出す側が用意したメモリに、直接書き込めます

## 対応形式

| 形式 | 補足 |
|---|---|
| JPEG | libjpeg-turbo で展開。CMYK など、展開できないものは `image` クレートを使う |
| PNG、BMP、DDS | |
| GIF、WebP | アニメーションは、最初のフレームだけ |
| TIFF | 複数のページは、[文書の API](#pdf-と複数ページの-tiff) で展開。BigTIFF にも対応 |
| AVIF | dav1d で展開 |
| PDF | [文書の API](#pdf-と複数ページの-tiff) だけで扱う。パスワード付きは開けない |

[圧縮](#画像の圧縮)と[変換](#画像の変換)の出力は、JPEG、PNG、WebP、AVIF、TIFF、BMP に対応しています。

確認しているのは x64 版の Windows だけです。

## サンプル

画像や PDF の各ページを、512×512 に収まる大きさの BMP で保存するプログラムを、3 つの言語で用意しています。どれも同じ結果になります。

| 言語 | 場所 | 必要なもの |
|---|---|---|
| Rust | [examples/rust](examples/rust) | Rust（1.85 以降）と Visual C++ |
| C# | [examples/csharp](examples/csharp) | .NET 10 SDK |
| C | [examples/c](examples/c) | Visual Studio の「C++ によるデスクトップ開発」 |

1. `rsimage.dll` と `dav1d.dll` を、`examples/native` フォルダを作って置きます。[IMV の配布物](https://github.com/radian-jp/IMV.Avalonia/releases/latest)に入っているものを使えます。[ビルド](#ビルド)の環境があれば、置かなくても、実行したときに自動で作ります。
2. 使いたい言語のフォルダの `run.bat` を実行します。見本の画像と PDF を展開し、`examples/out` に保存します。

ほかのファイルで試すときは、`run.bat` にファイルをドロップするか、引数で指定します。

```powershell
.\examples\csharp\run.bat C:\写真\sample.jpg
```

C 言語と C++ では、[include/rsimage.h](include/rsimage.h) を使います。リンクに必要な `rsimage.lib` は、[include/rsimage.def](include/rsimage.def) から作れます（作り方は [examples/c/run.bat](examples/c/run.bat) を参照）。

## API

### 共通の決まり

- 戻り値は `RSIDecodeResult`（圧縮する関数は `RSIEncodeResult`、変換する関数は `RSIConvertResult`）です。`0`（`Ok`）以外は失敗で、出力の内容は使えません
- 宣言は [include/rsimage.h](include/rsimage.h) と同じものです
- 呼び出し規約は `extern "system"` です
- 画素は 1 画素 4 バイトで、左上から右下へ、行の間を空けずに並びます。1 行は `width × 4` バイトです。アルファは、色に掛けていない値です
- どの関数も、複数のスレッドから同時に呼び出せます
- 内部で起きたパニックは `InternalError` として返します

### 型

```c
typedef enum {
    RSI_OK = 0,
    RSI_INVALID_INPUT = -1,         /* 引数の誤り */
    RSI_HEADER_PARSE_FAILURE = -2,  /* ファイルの構造を読み取れない */
    RSI_FRAME_DECODE_FAILURE = -3,  /* 画素を展開できない */
    RSI_ALLOCATION_FAILURE = -4,    /* 大きさの上限を超えた、またはメモリを確保できない */
    RSI_UNSUPPORTED_FORMAT = -5,    /* 対応していない形式 */
    RSI_INTERNAL_ERROR = -6,        /* 想定外のエラー */
    RSI_PASSWORD_REQUIRED = -7      /* パスワードが必要な PDF */
} RSIDecodeResult;

typedef enum { RSI_RGBA = 0, RSI_BGRA = 1 } RSIPixelFormat;

/* 縮小の方法。下のものほどきれいで、時間がかかる */
typedef enum {
    RSI_NEAREST = 0, RSI_TRIANGLE = 1, RSI_CATMULL_ROM = 2, RSI_GAUSSIAN = 3, RSI_LANCZOS3 = 4
} RSIResizeFilter;

typedef struct {
    uint32_t width;
    uint32_t height;
    size_t size;                /* 画素のバイト数（width × height × 4） */
    uint8_t *image_data;        /* 画素。コールバックで受け取る関数では NULL */
    void *image_object_handle;  /* コールバックで受け取る関数だけが設定する */
} RSIDecodedImage;

/* 画素を置くメモリの確保関数。失敗した場合は NULL を返す */
typedef uint8_t *(__stdcall *RSIAllocateFn)(size_t size);

typedef struct {
    uint8_t *data;              /* 書き込み先 */
    size_t capacity;            /* 書き込み先の大きさ */
    void *image_object_handle;  /* 出力にそのまま渡す値 */
} RSIExternalBuffer;

/* 展開後の大きさを受け取り、書き込み先を用意する */
typedef RSIDecodeResult (__stdcall *RSIAllocateExternalBufferFn)(
    uint32_t width, uint32_t height, size_t required_bytes, void *user_data, RSIExternalBuffer *out_buffer);
```

### 画像の展開

```c
/* 元の大きさで展開する */
RSIDecodeResult __stdcall rsimage_generic_decode_memory(
    const uint8_t *image_data, uint32_t image_data_size,
    RSIPixelFormat format, RSIAllocateFn allocator, RSIDecodedImage *output);

/* 縦横比を保ち、image_width × image_height に収まるように縮小して展開する */
RSIDecodeResult __stdcall rsimage_generic_decode_resize_memory(
    const uint8_t *image_data, uint32_t image_data_size,
    uint32_t image_width, uint32_t image_height, RSIResizeFilter filter,
    RSIPixelFormat format, RSIAllocateFn allocator, RSIDecodedImage *output);

/* 上の2つと同じ処理で、コールバックで受け取ったメモリに書き込む */
RSIDecodeResult __stdcall rsimage_generic_decode_callback(
    const uint8_t *image_data, uint32_t image_data_size,
    RSIPixelFormat format, RSIAllocateExternalBufferFn allocate_callback, void *user_data, RSIDecodedImage *output);

RSIDecodeResult __stdcall rsimage_generic_decode_resize_callback(
    const uint8_t *image_data, uint32_t image_data_size,
    uint32_t image_width, uint32_t image_height, RSIResizeFilter filter,
    RSIPixelFormat format, RSIAllocateExternalBufferFn allocate_callback, void *user_data, RSIDecodedImage *output);

/* JPEG だけを展開する。通常は rsimage_generic_decode_memory を使う */
RSIDecodeResult __stdcall rsimage_jpg_decode_memory(
    const uint8_t *jpeg_data, uint32_t jpeg_data_size,
    RSIPixelFormat format, RSIAllocateFn allocator, RSIDecodedImage *output);
```

- 縮小する関数は、拡大はしません。元の画像が範囲に収まる場合は、元の大きさで展開します。幅と高さに `0` は指定できません
- コールバックが返したメモリが足りない場合や、`RSI_OK` 以外を返した場合は、`RSI_ALLOCATION_FAILURE` になります。用意したメモリは、呼び出す側で解放します

### PDF と複数ページの TIFF

1 枚の画像も、1 ページの文書として開けます。

```c
typedef struct RSIDocument RSIDocument;

typedef enum { RSI_DOCUMENT_IMAGE = 0, RSI_DOCUMENT_TIFF = 1, RSI_DOCUMENT_PDF = 2 } RSIDocumentFormat;

typedef enum {
    RSI_PAGE_RASTER = 0,  /* 画像。大きさの単位はピクセル */
    RSI_PAGE_VECTOR = 1   /* PDF。好きな大きさで描画できる。大きさの単位はポイント（1/72 インチ） */
} RSIPageKind;

typedef struct { RSIDocumentFormat format; uint32_t page_count; } RSIDocumentInfo;
typedef struct { RSIPageKind kind; float width; float height; } RSIPageInfo;  /* 向きを直した後の大きさ */

RSIDecodeResult __stdcall rsimage_document_open(
    const uint8_t *data, size_t size, RSIDocument **document, RSIDocumentInfo *info);

/* page_index は 0 から */
RSIDecodeResult __stdcall rsimage_document_page_info(
    const RSIDocument *document, uint32_t page_index, RSIPageInfo *info);

/* 縦横比を保ち、max_width × max_height に収まるように展開する */
RSIDecodeResult __stdcall rsimage_document_decode_page(
    const RSIDocument *document, uint32_t page_index, uint32_t max_width, uint32_t max_height,
    RSIResizeFilter filter, RSIPixelFormat format, RSIAllocateFn allocator, RSIDecodedImage *output);

void __stdcall rsimage_document_close(RSIDocument *document);
```

- **`data` はコピーしません。** `rsimage_document_close` を呼び出すまで、解放したり書き換えたりしないでください
- 開いた文書は、複数のスレッドから同時に展開できます。閉じるのは、展開がすべて終わってからにしてください
- 画像のページは、範囲より大きい場合だけ縮小します。`max_width` と `max_height` の両方を `0` にすると、元の大きさで展開します
- PDF のページは、範囲に収まる最大の大きさで、白い背景に描画します。`0` は指定できず、`filter` は使いません。200 dpi で描く場合は、ページの大きさ ÷ 72 × 200 を指定します
- 壊れた PDF では、開けてもページ数が 0 になることがあります
- PDF の描画は途中で止められません

#### フォント

PDF に埋め込まれていない日本語、中国語、韓国語のフォントは、Windows の `Fonts` フォルダのもので代用します。見つからない場合は、内蔵の欧文フォントを使うため、文字が正しく表示されません。

### 画像の圧縮

画素を圧縮して、画像ファイルの内容をメモリに出力します。

```c
/* 圧縮の結果。RSIDecodeResult と共通するエラーは、同じ値 */
typedef enum {
    RSI_ENCODE_OK = 0,
    RSI_ENCODE_INVALID_INPUT = -1,        /* 引数の誤り */
    RSI_ENCODE_FAILURE = -3,              /* 画素を圧縮できない */
    RSI_ENCODE_ALLOCATION_FAILURE = -4,   /* 大きさの上限を超えた、またはメモリを確保できない */
    RSI_ENCODE_UNSUPPORTED_FORMAT = -5,   /* 対応していない形式や設定 */
    RSI_ENCODE_INTERNAL_ERROR = -6        /* 想定外のエラー */
} RSIEncodeResult;

/* 圧縮する形式 */
typedef enum {
    RSI_FILE_JPEG = 1, RSI_FILE_PNG = 2, RSI_FILE_WEBP = 3,
    RSI_FILE_AVIF = 4, RSI_FILE_TIFF = 5, RSI_FILE_BMP = 6
} RSIFileFormat;

/* JPEG の色差の間引き。自動の場合は、品質が 90 以上なら 4:4:4、それ以外は 4:2:0 */
typedef enum {
    RSI_SUBSAMPLING_AUTO = 0, RSI_SUBSAMPLING_444 = 1, RSI_SUBSAMPLING_422 = 2, RSI_SUBSAMPLING_420 = 3
} RSISubsampling;

/* TIFF の圧縮方法。自動の場合は LZW */
typedef enum {
    RSI_TIFF_AUTO = 0, RSI_TIFF_NONE = 1, RSI_TIFF_LZW = 2, RSI_TIFF_DEFLATE = 3
} RSITiffCompression;

/* 圧縮する画素 */
typedef struct {
    const uint8_t *data;
    size_t size;           /* data のバイト数 */
    uint32_t width;
    uint32_t height;
    size_t stride;         /* 1 行のバイト数。0 の場合は width × 4 */
    int32_t format;        /* RSIPixelFormat */
} RSIPixels;

/* 圧縮の設定。struct_size と format 以外は、0 の場合に既定値を使う */
typedef struct {
    uint32_t struct_size;  /* sizeof(RSIEncodeOptions) */
    int32_t format;        /* RSIFileFormat */
    int32_t quality;       /* 品質。1～100。既定値は、AVIF が 75、ほかは 85 */
    int32_t effort;        /* 圧縮にかける手間。1（速い）～ 9（小さい）。既定値は 6 */
    int32_t lossless;      /* 1 の場合は可逆圧縮。WebP で使う */
    int32_t subsampling;   /* RSISubsampling */
    int32_t compression;   /* RSITiffCompression */
    uint32_t background;   /* 透過している画素の背景の色。0xFFRRGGBB。既定値は白 */
} RSIEncodeOptions;

typedef struct {
    uint8_t *data;         /* 画像ファイルの内容。失敗した場合は NULL */
    size_t size;
} RSIEncodedData;

RSIEncodeResult __stdcall rsimage_encode_memory(
    const RSIPixels *pixels, const RSIEncodeOptions *options,
    RSIAllocateFn allocator, RSIEncodedData *output);
```

展開した画像を、品質 90 の JPEG にする例です。

```c
RSIPixels pixels = { image.image_data, image.size, image.width, image.height, 0, RSI_RGBA };
RSIEncodeOptions options = { sizeof(options), RSI_FILE_JPEG };
options.quality = 90;

RSIEncodedData file;
if (rsimage_encode_memory(&pixels, &options, NULL, &file) == RSI_ENCODE_OK) {
    /* file.data を file.size バイト保存する */
    rsimage_free(file.data);
}
```

| 形式 | 使う設定 | 透過 | 補足 |
|---|---|---|---|
| JPEG | `quality`、`effort`、`subsampling`、`background` | `background` の色と合成する | 縦横それぞれ 65500 ピクセルまで。`lossless` は指定できない |
| PNG | `effort` | 残す | |
| WebP | `lossless`、`quality`、`effort` | 残す | 縦横それぞれ 16383 ピクセルまで。`lossless` が `1` の場合は、`quality` と `effort` は使わない |
| AVIF | `quality`、`effort` | 残す | 縦横それぞれ 65535 ピクセルまで。`lossless` は指定できない |
| TIFF | `compression`、`effort`（Deflate だけ） | 残す | 1 ページだけ |
| BMP | なし | 残す | 無圧縮 |

- 設定は、0 で初期化してから、必要なものだけを指定してください。その形式で使わない設定は無視しますが、範囲外の値は `RSI_ENCODE_INVALID_INPUT` になります
- `quality` の値が同じでも、画質は形式によって違います
- AVIF は、ファイルが小さくなる代わりに時間がかかります。すべての CPU を使っても、1920×1200 の画像で 1 秒近くかかることがあります。急ぐ場合は `effort` を `1` にしてください
- 透過している画素がない場合は、アルファを付けずに保存します
- `background` で黒を指定する場合は、`0xFF000000` にします（`0` は白になります）
- `pixels` の `data` は、呼び出している間だけ参照します
- 形式ごとの大きさの上限を超えた場合や、画素（1 画素 4 バイト）が 2GB 以上の場合は、`RSI_ENCODE_ALLOCATION_FAILURE` になります
- ICC プロファイルは付けません。Display P3 など、sRGB 以外の画像を展開して圧縮すると、色が変わって見えることがあります。画像ファイルの形式を変える場合は、[変換の API](#画像の変換) を使ってください

### 画像の変換

画像ファイルの展開、縮小、圧縮を一度に行います。

```c
/* 変換の結果。RSIDecodeResult と共通するエラーは、同じ値 */
typedef enum {
    RSI_CONVERT_OK = 0,
    RSI_CONVERT_INVALID_INPUT = -1,         /* 引数の誤り */
    RSI_CONVERT_HEADER_PARSE_FAILURE = -2,  /* 元のファイルの構造を読み取れない */
    RSI_CONVERT_FRAME_DECODE_FAILURE = -3,  /* 元のファイルの画素を展開できない */
    RSI_CONVERT_ALLOCATION_FAILURE = -4,    /* 大きさの上限を超えた、またはメモリを確保できない */
    RSI_CONVERT_UNSUPPORTED_INPUT = -5,     /* 元のファイルが、対応していない形式 */
    RSI_CONVERT_INTERNAL_ERROR = -6,        /* 想定外のエラー */
    RSI_CONVERT_ENCODE_FAILURE = -8,        /* 画素を圧縮できない */
    RSI_CONVERT_UNSUPPORTED_OUTPUT = -9     /* 変換後の形式や設定に対応していない */
} RSIConvertResult;

/* 画像ファイルを展開し、max_width × max_height に収まるように縮小して、別の形式に圧縮する */
RSIConvertResult __stdcall rsimage_convert_memory(
    const uint8_t *data, size_t size,
    uint32_t max_width, uint32_t max_height, int32_t filter,  /* RSIResizeFilter */
    const RSIEncodeOptions *options, RSIAllocateFn allocator, RSIEncodedData *output);
```

1920×1080 に収まる大きさの PNG に変換する例です。

```c
RSIEncodeOptions options = { sizeof(options), RSI_FILE_PNG };
RSIEncodedData file;
if (rsimage_convert_memory(data, size, 1920, 1080, RSI_LANCZOS3, &options, NULL, &file) == RSI_CONVERT_OK) {
    /* file.data を file.size バイト保存する */
    rsimage_free(file.data);
}
```

- `options` の決まりは、[画像の圧縮](#画像の圧縮)と同じです
- 拡大はしません。`max_width` と `max_height` の両方を `0` にすると、元の大きさのまま変換します。片方だけを `0` にはできません
- 向きの情報がある画像は、画素の向きを直して保存します
- ICC プロファイルを引き継ぎます。BMP と AVIF には付けられないため、色を sRGB に変換します
- CMYK やグレースケール用の ICC プロファイルは、画素が RGB になるため引き継ぎません。AVIF や PNG で、ICC プロファイルを使わずに番号（CICP）だけで表された色の情報も引き継ぎません
- Exif などの、ほかの情報は引き継ぎません（撮影場所なども残りません）
- 複数のページやフレームがある画像は、最初のものだけを変換します。1 色 16 ビットの画像は、8 ビットになります
- PDF には対応していません。[文書の API](#pdf-と複数ページの-tiff) で展開してから、`rsimage_encode_memory` で圧縮してください

### メモリ

```c
uint8_t *__stdcall rsimage_alloc(size_t size);
void __stdcall rsimage_free(uint8_t *image_data);
```

| 出力のしかた | 画素や、圧縮したデータの解放 |
|---|---|
| `allocator` が `NULL` | `rsimage_free` で解放する。C 言語の `free` などは使えない |
| `allocator` を指定 | 指定した確保関数に合う方法で、呼び出す側が解放する |
| コールバック | 呼び出す側が用意したメモリなので、呼び出す側が管理する |

### 大きさの上限

```c
void __stdcall rsimage_set_max_image_bytes(uint64_t max_bytes);
```

壊れたファイルなどでメモリを使い切らないよう、展開後の大きさに上限があります。超える画像は `RSI_ALLOCATION_FAILURE` になります。

- 初期値は 1GB（1 画素 4 バイトで 16384×16384）です。`0` を指定すると、初期値に戻ります。設定は、以降のすべての展開に使われます
- 設定によらず、出力は 2GB 未満に限ります
- PDF は対象外で、1 ページ 512MB、縦横それぞれ 16384 ピクセルまでに固定です

## ビルド

Rust（1.92 以降）、Visual Studio の「C++ によるデスクトップ開発」、CMake、NASM、pkg-config と、dav1d が必要です。NASM のフォルダは、環境変数 `PATH` に入れてください。

```powershell
.\build64.bat
cargo test --release --target x86_64-pc-windows-msvc
```

`target\x86_64-pc-windows-msvc\release` に `rsimage.dll` ができます。`cargo build` でもビルドできますが、ライブラリの場所（`C:\Users\ユーザー名\.cargo\…`）が DLL の中に残ります。配布する場合は、これを置き換える `build64.bat` を使ってください。

Visual C++ の実行用の部品は、DLL の中に組み込みます（`.cargo/config.toml`）。dav1d も、部品を組み込んだものを使ってください。

実行するには、`rsimage.dll` と同じ場所に `dav1d.dll` が必要です。環境の作り方は、IMV の [README](https://github.com/radian-jp/IMV.Avalonia#画像デコード用-dll-の更新) にまとめています。

### 機能を外してビルドする

必要なツールを用意できない場合は、次の機能を外してビルドできます。何も指定しなければ、すべて有効です。

| 機能 | 必要なもの | 外した場合 |
|---|---|---|
| `avif-decode` | dav1d、pkg-config、実行時の `dav1d.dll` | AVIF を展開できない（未対応の形式のエラーになる） |
| `avif-encode` | NASM | AVIF に圧縮できない（未対応の形式のエラーになる） |
| `turbojpeg` | CMake、NASM | JPEG を `image` クレートで処理する |

`--no-default-features` ですべて外し、残す機能を `--features` に並べます。たとえば、AVIF の展開だけを外す場合は次のようにします。

```powershell
.\build64.bat --no-default-features --features "avif-encode,turbojpeg"
```

`build64.bat` に付けた指定は、そのまま `cargo build` に渡します。

すべて外すと、Rust と Visual Studio の「C++ によるデスクトップ開発」だけでビルドできます。

`turbojpeg` を外すと、JPEG の圧縮は次のように変わります。

- 色差を間引かないため、同じ品質でもファイルが大きくなります。`subsampling` に `RSI_SUBSAMPLING_422` か `RSI_SUBSAMPLING_420` を指定すると、未対応の形式のエラーになります
- `effort` は無視します

## ライセンス

[Unlicense](LICENSE)

使用しているライブラリのライセンスは、[third-party-licenses](third-party-licenses) を参照してください。配布するときは、これらのライセンス文も必要です。
