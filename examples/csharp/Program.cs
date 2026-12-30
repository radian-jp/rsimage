// 画像や PDF の各ページを、512×512 に収まる大きさの BMP で保存する。
// 使い方: thumbnail <ファイル> <保存先のフォルダ>

using System.Runtime.InteropServices;
using System.Text;

const int MaxSize = 512;
const int Bgra = 1;
const int Triangle = 1;

Console.OutputEncoding = Encoding.UTF8;
if (args.Length != 2)
{
    Console.WriteLine("使い方: thumbnail <ファイル> <保存先のフォルダ>");
    return 1;
}

// 文書を閉じるまで参照されるので、その間は GC で動かないように固定する
var file = default(GCHandle);
nint document = 0;
try
{
    var data = File.ReadAllBytes(args[0]);
    file = GCHandle.Alloc(data, GCHandleType.Pinned);
    Check(Rsimage.rsimage_document_open(file.AddrOfPinnedObject(), (nuint)data.Length, out document, out var info));

    Directory.CreateDirectory(args[1]);
    for (var i = 0u; i < info.PageCount; i++)
    {
        Check(Rsimage.rsimage_document_page_info(document, i, out var page));
        Check(Rsimage.rsimage_document_decode_page(document, i, MaxSize, MaxSize, Triangle, Bgra, 0, out var image));
        try
        {
            var name = $"{Path.GetFileNameWithoutExtension(args[0])}_{i + 1}.bmp";
            SaveBmp(Path.Combine(args[1], name), image);
            Console.WriteLine($"{name}: {page.Width}×{page.Height} {(page.Kind == 1 ? "ポイント" : "ピクセル")} → {image.Width}×{image.Height}");
        }
        finally
        {
            Rsimage.rsimage_free(image.ImageData);
        }
    }
    return 0;
}
catch (Exception ex) when (ex is InvalidDataException or IOException or UnauthorizedAccessException)
{
    Console.WriteLine(ex.Message);
    return 1;
}
finally
{
    Rsimage.rsimage_document_close(document);
    if (file.IsAllocated)
        file.Free();
}

static void Check(int result)
{
    if (result != 0)
        throw new InvalidDataException($"展開できませんでした（エラー {result}）");
}

// BGRA の並びは、32 ビットの BMP と同じ。高さを負にすると、上の行から並ぶ
static void SaveBmp(string path, RSIDecodedImage image)
{
    const int HeaderSize = 54;
    var pixels = new byte[image.Size];
    Marshal.Copy(image.ImageData, pixels, 0, pixels.Length);

    using var writer = new BinaryWriter(File.Create(path));
    writer.Write("BM"u8);
    writer.Write(HeaderSize + pixels.Length);
    writer.Write(0);
    writer.Write(HeaderSize);
    writer.Write(40);
    writer.Write((int)image.Width);
    writer.Write(-(int)image.Height);
    writer.Write((short)1);
    writer.Write((short)32);
    writer.Write(new byte[24]);
    writer.Write(pixels);
}

[StructLayout(LayoutKind.Sequential)]
struct RSIDecodedImage
{
    public uint Width, Height;
    public nuint Size;
    public nint ImageData, ImageObjectHandle;
}

[StructLayout(LayoutKind.Sequential)]
struct RSIDocumentInfo
{
    public int Format;
    public uint PageCount;
}

[StructLayout(LayoutKind.Sequential)]
struct RSIPageInfo
{
    public int Kind;
    public float Width, Height;
}

static class Rsimage
{
    const string Dll = "rsimage.dll";

    [DllImport(Dll)]
    public static extern int rsimage_document_open(nint data, nuint size, out nint document, out RSIDocumentInfo info);

    [DllImport(Dll)]
    public static extern int rsimage_document_page_info(nint document, uint pageIndex, out RSIPageInfo info);

    [DllImport(Dll)]
    public static extern int rsimage_document_decode_page(
        nint document, uint pageIndex, uint maxWidth, uint maxHeight,
        int filter, int format, nint allocator, out RSIDecodedImage output);

    [DllImport(Dll)]
    public static extern void rsimage_document_close(nint document);

    [DllImport(Dll)]
    public static extern void rsimage_free(nint imageData);
}
