/* 画像や PDF の各ページを、512×512 に収まる大きさの BMP で保存する。
   使い方: thumbnail <ファイル> <保存先のフォルダ> */

#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include "rsimage.h"

#define MAX_SIZE 512

static uint8_t *read_file(const wchar_t *path, size_t *size)
{
    FILE *file = _wfopen(path, L"rb");
    if (!file)
        return NULL;

    _fseeki64(file, 0, SEEK_END);
    *size = (size_t)_ftelli64(file);
    rewind(file);
    uint8_t *data = malloc(*size ? *size : 1);
    if (data && fread(data, 1, *size, file) != *size) {
        free(data);
        data = NULL;
    }
    fclose(file);
    return data;
}

/* BGRA の並びは、32 ビットの BMP と同じ。高さを負にすると、上の行から並ぶ */
static int save_bmp(const wchar_t *path, const RSIDecodedImage *image)
{
    BITMAPFILEHEADER header = { 0 };
    BITMAPINFOHEADER info = { 0 };
    header.bfType = 0x4D42; /* "BM" */
    header.bfOffBits = sizeof(header) + sizeof(info);
    header.bfSize = header.bfOffBits + (DWORD)image->size;
    info.biSize = sizeof(info);
    info.biWidth = (LONG)image->width;
    info.biHeight = -(LONG)image->height;
    info.biPlanes = 1;
    info.biBitCount = 32;

    FILE *file = _wfopen(path, L"wb");
    if (!file)
        return 0;
    int ok = fwrite(&header, sizeof(header), 1, file) == 1
        && fwrite(&info, sizeof(info), 1, file) == 1
        && fwrite(image->image_data, 1, image->size, file) == image->size;
    return fclose(file) == 0 && ok;
}

static RSIDecodeResult save_page(const RSIDocument *document, uint32_t index, const wchar_t *source, const wchar_t *folder)
{
    RSIPageInfo page;
    RSIDecodeResult result = rsimage_document_page_info(document, index, &page);
    if (result != RSI_OK)
        return result;

    RSIDecodedImage image;
    result = rsimage_document_decode_page(document, index, MAX_SIZE, MAX_SIZE, RSI_TRIANGLE, RSI_BGRA, NULL, &image);
    if (result != RSI_OK)
        return result;

    wchar_t name[_MAX_FNAME], path[1024];
    _wsplitpath_s(source, NULL, 0, NULL, 0, name, _MAX_FNAME, NULL, 0);
    _snwprintf_s(path, _countof(path), _TRUNCATE, L"%s\\%s_%u.bmp", folder, name, index + 1);
    if (save_bmp(path, &image))
        printf("%ls_%u.bmp: %g×%g %s → %u×%u\n", name, index + 1, page.width, page.height,
            page.kind == RSI_PAGE_VECTOR ? "ポイント" : "ピクセル", image.width, image.height);
    else
        printf("保存できませんでした: %u ページ目\n", index + 1);

    rsimage_free(image.image_data);
    return RSI_OK;
}

int wmain(int argc, wchar_t **argv)
{
    SetConsoleOutputCP(CP_UTF8);
    setlocale(LC_CTYPE, ".UTF8");
    if (argc != 3) {
        printf("使い方: thumbnail <ファイル> <保存先のフォルダ>\n");
        return 1;
    }

    /* 文書を閉じるまで参照されるので、先に解放しない */
    size_t size = 0;
    uint8_t *data = read_file(argv[1], &size);
    if (!data) {
        printf("ファイルを読み込めませんでした\n");
        return 1;
    }

    RSIDocument *document = NULL;
    RSIDocumentInfo info;
    RSIDecodeResult result = rsimage_document_open(data, size, &document, &info);
    if (result == RSI_OK) {
        CreateDirectoryW(argv[2], NULL);
        for (uint32_t i = 0; i < info.page_count && result == RSI_OK; i++)
            result = save_page(document, i, argv[1], argv[2]);
    }
    if (result != RSI_OK)
        printf("展開できませんでした（エラー %d）\n", result);

    rsimage_document_close(document);
    free(data);
    return result == RSI_OK ? 0 : 1;
}
