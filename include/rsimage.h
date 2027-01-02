/* rsimage の C 言語用の宣言。説明は README.md を参照 */
#ifndef RSIMAGE_H
#define RSIMAGE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* 結果。-8 と -9 は、圧縮と変換、アニメーションの関数だけが返す */
typedef enum {
    RSI_OK = 0,
    RSI_INVALID_INPUT = -1,         /* 引数の誤り */
    RSI_HEADER_PARSE_FAILURE = -2,  /* ファイルの構造を読み取れない */
    RSI_FRAME_DECODE_FAILURE = -3,  /* 画素を展開できない */
    RSI_ALLOCATION_FAILURE = -4,    /* 大きさの上限を超えた、またはメモリを確保できない */
    RSI_UNSUPPORTED_FORMAT = -5,    /* 元のファイルが、対応していない形式 */
    RSI_INTERNAL_ERROR = -6,        /* 想定外のエラー */
    RSI_PASSWORD_REQUIRED = -7,     /* パスワードが必要な PDF */
    RSI_ENCODE_FAILURE = -8,        /* 画素を圧縮できない */
    RSI_UNSUPPORTED_OUTPUT = -9     /* 圧縮後の形式や設定に対応していない */
} RSIResult;

/* DLL の版。0x00MMmmpp（0.2.0 の場合は 0x000200）。0.1.0 には、この関数がない */
uint32_t __stdcall rsimage_version(void);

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
typedef RSIResult (__stdcall *RSIAllocateExternalBufferFn)(
    uint32_t width, uint32_t height, size_t required_bytes, void *user_data, RSIExternalBuffer *out_buffer);

/* 元の大きさで展開する */
RSIResult __stdcall rsimage_generic_decode_memory(
    const uint8_t *image_data, uint32_t image_data_size,
    RSIPixelFormat format, RSIAllocateFn allocator, RSIDecodedImage *output);

/* 縦横比を保ち、image_width × image_height に収まるように縮小して展開する */
RSIResult __stdcall rsimage_generic_decode_resize_memory(
    const uint8_t *image_data, uint32_t image_data_size,
    uint32_t image_width, uint32_t image_height, RSIResizeFilter filter,
    RSIPixelFormat format, RSIAllocateFn allocator, RSIDecodedImage *output);

/* 上の2つと同じ処理で、コールバックで受け取ったメモリに書き込む */
RSIResult __stdcall rsimage_generic_decode_callback(
    const uint8_t *image_data, uint32_t image_data_size,
    RSIPixelFormat format, RSIAllocateExternalBufferFn allocate_callback, void *user_data, RSIDecodedImage *output);

RSIResult __stdcall rsimage_generic_decode_resize_callback(
    const uint8_t *image_data, uint32_t image_data_size,
    uint32_t image_width, uint32_t image_height, RSIResizeFilter filter,
    RSIPixelFormat format, RSIAllocateExternalBufferFn allocate_callback, void *user_data, RSIDecodedImage *output);

/* JPEG だけを展開する。通常は rsimage_generic_decode_memory を使う */
RSIResult __stdcall rsimage_jpg_decode_memory(
    const uint8_t *jpeg_data, uint32_t jpeg_data_size,
    RSIPixelFormat format, RSIAllocateFn allocator, RSIDecodedImage *output);

typedef struct RSIDocument RSIDocument;

typedef enum { RSI_DOCUMENT_IMAGE = 0, RSI_DOCUMENT_TIFF = 1, RSI_DOCUMENT_PDF = 2 } RSIDocumentFormat;

typedef enum {
    RSI_PAGE_RASTER = 0,  /* 画像。大きさの単位はピクセル */
    RSI_PAGE_VECTOR = 1   /* PDF。好きな大きさで描画できる。大きさの単位はポイント（1/72 インチ） */
} RSIPageKind;

typedef struct { RSIDocumentFormat format; uint32_t page_count; } RSIDocumentInfo;
typedef struct { RSIPageKind kind; float width; float height; } RSIPageInfo;  /* 向きを直した後の大きさ */

RSIResult __stdcall rsimage_document_open(
    const uint8_t *data, size_t size, RSIDocument **document, RSIDocumentInfo *info);

/* page_index は 0 から */
RSIResult __stdcall rsimage_document_page_info(
    const RSIDocument *document, uint32_t page_index, RSIPageInfo *info);

/* 縦横比を保ち、max_width × max_height に収まるように展開する */
RSIResult __stdcall rsimage_document_decode_page(
    const RSIDocument *document, uint32_t page_index, uint32_t max_width, uint32_t max_height,
    RSIResizeFilter filter, RSIPixelFormat format, RSIAllocateFn allocator, RSIDecodedImage *output);

void __stdcall rsimage_document_close(RSIDocument *document);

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

/* 画素を圧縮して、画像ファイルの内容を作る */
RSIResult __stdcall rsimage_encode_memory(
    const RSIPixels *pixels, const RSIEncodeOptions *options,
    RSIAllocateFn allocator, RSIEncodedData *output);

/* 画像ファイルを展開し、max_width × max_height に収まるように縮小して、別の形式に圧縮する */
RSIResult __stdcall rsimage_convert_memory(
    const uint8_t *data, size_t size,
    uint32_t max_width, uint32_t max_height, int32_t filter,  /* RSIResizeFilter */
    const RSIEncodeOptions *options, RSIAllocateFn allocator, RSIEncodedData *output);

/* アニメーション WebP の書き出しの途中の状態 */
typedef struct RSIAnimation RSIAnimation;

/* アニメーションの設定。struct_size、width、height 以外は、0 の場合に既定値を使う */
typedef struct {
    uint32_t struct_size;  /* sizeof(RSIAnimationOptions) */
    uint32_t width;        /* 出力の大きさ。縦横それぞれ 1～16383 */
    uint32_t height;
    int32_t quality;       /* 品質。1～100。既定値は 85 */
    int32_t effort;        /* 圧縮にかける手間。1（速い）～ 9（小さい）。既定値は 6 */
    int32_t lossless;      /* 1 の場合は可逆圧縮 */
    uint32_t loop_count;   /* 繰り返す回数。65535 まで。0 の場合は無限 */
    int32_t filter;        /* RSIResizeFilter。出力と大きさが違うフレームに使う */
} RSIAnimationOptions;

RSIResult __stdcall rsimage_animation_create(
    const RSIAnimationOptions *options, RSIAnimation **animation);

/* フレームを 1 枚加える。timestamp_ms は表示を始める時刻で、前のフレームより後であること */
RSIResult __stdcall rsimage_animation_add(
    RSIAnimation *animation, const RSIPixels *pixels, int32_t timestamp_ms);

/* 書き出しを終えて、ファイルの内容を作る。end_timestamp_ms は、最後のフレームの表示を終える時刻 */
RSIResult __stdcall rsimage_animation_finish(
    RSIAnimation *animation, int32_t end_timestamp_ms,
    RSIAllocateFn allocator, RSIEncodedData *output);

void __stdcall rsimage_animation_close(RSIAnimation *animation);

uint8_t *__stdcall rsimage_alloc(size_t size);
void __stdcall rsimage_free(uint8_t *image_data);

void __stdcall rsimage_set_max_image_bytes(uint64_t max_bytes);

#ifdef __cplusplus
}
#endif

#endif
