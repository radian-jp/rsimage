/* 画像を JPEG、PNG、WebP、AVIF に圧縮して保存する。
   使い方: encode <ファイル> <保存先のフォルダ> */

#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include "rsimage.h"

static uint8_t *read_file(const wchar_t *path, uint32_t *size)
{
    FILE *file = _wfopen(path, L"rb");
    if (!file)
        return NULL;

    _fseeki64(file, 0, SEEK_END);
    int64_t length = _ftelli64(file);
    rewind(file);
    uint8_t *data = length > 0 && length <= UINT32_MAX ? malloc((size_t)length) : NULL;
    if (data && fread(data, 1, (size_t)length, file) != (size_t)length) {
        free(data);
        data = NULL;
    }
    fclose(file);
    *size = (uint32_t)length;
    return data;
}

static int save_file(const wchar_t *path, const RSIEncodedData *data)
{
    FILE *file = _wfopen(path, L"wb");
    if (!file)
        return 0;
    int ok = fwrite(data->data, 1, data->size, file) == data->size;
    return fclose(file) == 0 && ok;
}

static int encode(const RSIDecodedImage *image, RSIFileFormat format, const wchar_t *path)
{
    RSIPixels pixels = { image->image_data, image->size, image->width, image->height, 0, RSI_RGBA };
    /* 指定しない設定は 0 になり、既定値が使われる */
    RSIEncodeOptions options = { sizeof(options), format };
    options.quality = 80;

    RSIEncodedData output;
    RSIResult result = rsimage_encode_memory(&pixels, &options, NULL, &output);
    if (result != RSI_OK) {
        printf("圧縮できませんでした（エラー %d）\n", result);
        return 0;
    }

    int saved = save_file(path, &output);
    if (saved)
        printf("%ls: %zu バイト\n", wcsrchr(path, L'\\') + 1, output.size);
    else
        printf("保存できませんでした\n");
    rsimage_free(output.data);
    return saved;
}

int wmain(int argc, wchar_t **argv)
{
    static const struct { RSIFileFormat format; const wchar_t *extension; } formats[] = {
        { RSI_FILE_JPEG, L"jpg" }, { RSI_FILE_PNG, L"png" }, { RSI_FILE_WEBP, L"webp" }, { RSI_FILE_AVIF, L"avif" }
    };

    SetConsoleOutputCP(CP_UTF8);
    setlocale(LC_CTYPE, ".UTF8");
    if (argc != 3) {
        printf("使い方: encode <ファイル> <保存先のフォルダ>\n");
        return 1;
    }

    uint32_t size = 0;
    uint8_t *data = read_file(argv[1], &size);
    if (!data) {
        printf("ファイルを読み込めませんでした\n");
        return 1;
    }

    RSIDecodedImage image;
    RSIResult result = rsimage_generic_decode_memory(data, size, RSI_RGBA, NULL, &image);
    free(data);
    if (result != RSI_OK) {
        printf("展開できませんでした（エラー %d）\n", result);
        return 1;
    }

    CreateDirectoryW(argv[2], NULL);
    wchar_t name[_MAX_FNAME], path[1024];
    _wsplitpath_s(argv[1], NULL, 0, NULL, 0, name, _MAX_FNAME, NULL, 0);
    int ok = 1;
    for (size_t i = 0; i < _countof(formats) && ok; i++) {
        _snwprintf_s(path, _countof(path), _TRUNCATE, L"%s\\%s_encoded.%s", argv[2], name, formats[i].extension);
        ok = encode(&image, formats[i].format, path);
    }

    rsimage_free(image.image_data);
    return ok ? 0 : 1;
}
