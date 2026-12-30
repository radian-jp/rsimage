# rsimage

画像と PDF を、RGBA か BGRA の画素に展開するライブラリです。Rust で書かれていて、C 形式の API なので、C#、C++ などから使えます。

画像・動画ビューアーの [IMV](https://github.com/radian-jp/IMV.Avalonia) のために作ったものです。

- **メモリ上のデータだけを扱う**: ファイルを開く API はありません。読み込みは呼び出す側で行います（例外は、[PDF のフォント](#フォント)だけです）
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

確認しているのは Windows だけです。

## 使い方

C# で、画像を 256×256 に収まるように縮小して展開する例です。

```csharp
using System.Runtime.InteropServices;

var file = File.ReadAllBytes("sample.jpg");
var result = Rsimage.rsimage_generic_decode_resize_memory(
    file, (uint)file.Length, 256, 256, filter: 1, format: 1, allocator: 0, out var image);
if (result != 0)
    throw new InvalidDataException($"展開できませんでした: {result}");

try
{
    var pixels = new byte[image.Size];
    Marshal.Copy(image.ImageData, pixels, 0, pixels.Length);
    Console.WriteLine($"{image.Width}×{image.Height}、左上の画素は B={pixels[0]} G={pixels[1]} R={pixels[2]} A={pixels[3]}");
}
finally
{
    Rsimage.rsimage_free(image.ImageData);
}

[StructLayout(LayoutKind.Sequential)]
struct RSIDecodedImage
{
    public uint Width, Height;
    public nuint Size;
    public nint ImageData, ImageObjectHandle;
}

static class Rsimage
{
    [DllImport("rsimage.dll")]
    public static extern int rsimage_generic_decode_resize_memory(
        byte[] imageData, uint imageDataSize, uint width, uint height,
        int filter, int format, nint allocator, out RSIDecodedImage output);

    [DllImport("rsimage.dll")]
    public static extern void rsimage_free(nint imageData);
}
```

## API

### 共通の決まり

- 戻り値は `RSIDecodeResult` です。`0`（`Ok`）以外は失敗で、出力の内容は使えません
- 呼び出し規約は `extern "system"` です（32 ビットの Windows では stdcall）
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

### メモリ

```c
uint8_t *__stdcall rsimage_alloc(size_t size);
void __stdcall rsimage_free(uint8_t *image_data);
```

| 展開のしかた | 画素の解放 |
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

Rust（1.92 以降）、Visual Studio の「C++ によるデスクトップ開発」、CMake、NASM、pkg-config と、dav1d が必要です。

```powershell
cargo build --release --target x86_64-pc-windows-msvc
cargo test --release --target x86_64-pc-windows-msvc
```

実行するには、`rsimage.dll` と同じ場所に `dav1d.dll` が必要です。環境の作り方は、IMV の [README](https://github.com/radian-jp/IMV.Avalonia#画像デコード用-dll-の更新) にまとめています。

## ライセンス

[Unlicense](LICENSE)

使用しているライブラリのライセンスは、[third-party-licenses](third-party-licenses) を参照してください。配布するときは、これらのライセンス文も必要です。
