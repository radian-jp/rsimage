// 画像を JPEG、PNG、WebP、AVIF に圧縮して保存する。
// 使い方: encode <ファイル> <保存先のフォルダ>

using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

const int Rgba = 0;

Console.OutputEncoding = Encoding.UTF8;
if (args.Length != 2)
{
    Console.WriteLine("使い方: encode <ファイル> <保存先のフォルダ>");
    return 1;
}

try
{
    var data = File.ReadAllBytes(args[0]);
    Check(Rsimage.rsimage_generic_decode_memory(data, (uint)data.Length, Rgba, 0, out var image), "展開");
    try
    {
        Directory.CreateDirectory(args[1]);
        // RSIFileFormat の値と拡張子
        foreach (var (format, extension) in new[] { (1, "jpg"), (2, "png"), (3, "webp"), (4, "avif") })
        {
            var file = Encode(image, format);
            var name = $"{Path.GetFileNameWithoutExtension(args[0])}_encoded.{extension}";
            File.WriteAllBytes(Path.Combine(args[1], name), file);
            Console.WriteLine($"{name}: {file.Length} バイト");
        }
    }
    finally
    {
        Rsimage.rsimage_free(image.ImageData);
    }
    return 0;
}
catch (Exception ex) when (ex is InvalidDataException or IOException or UnauthorizedAccessException)
{
    Console.WriteLine(ex.Message);
    return 1;
}

static byte[] Encode(RSIDecodedImage image, int format)
{
    var pixels = new RSIPixels
    {
        Data = image.ImageData,
        Size = image.Size,
        Width = image.Width,
        Height = image.Height,
        Format = Rgba,
    };
    // 指定しない設定は 0 になり、既定値が使われる
    var options = new RSIEncodeOptions
    {
        StructSize = (uint)Unsafe.SizeOf<RSIEncodeOptions>(),
        Format = format,
        Quality = 80,
    };

    Check(Rsimage.rsimage_encode_memory(pixels, options, 0, out var output), "圧縮");
    try
    {
        var file = new byte[output.Size];
        Marshal.Copy(output.Data, file, 0, file.Length);
        return file;
    }
    finally
    {
        Rsimage.rsimage_free(output.Data);
    }
}

static void Check(int result, string action)
{
    if (result != 0)
        throw new InvalidDataException($"{action}できませんでした（エラー {result}）");
}

[StructLayout(LayoutKind.Sequential)]
struct RSIDecodedImage
{
    public uint Width, Height;
    public nuint Size;
    public nint ImageData, ImageObjectHandle;
}

[StructLayout(LayoutKind.Sequential)]
struct RSIPixels
{
    public nint Data;
    public nuint Size;
    public uint Width, Height;
    public nuint Stride;
    public int Format;
}

[StructLayout(LayoutKind.Sequential)]
struct RSIEncodeOptions
{
    public uint StructSize;
    public int Format, Quality, Effort, Lossless, Subsampling, Compression;
    public uint Background;
}

[StructLayout(LayoutKind.Sequential)]
struct RSIEncodedData
{
    public nint Data;
    public nuint Size;
}

static class Rsimage
{
    const string Dll = "rsimage.dll";

    [DllImport(Dll)]
    public static extern int rsimage_generic_decode_memory(
        byte[] data, uint size, int format, nint allocator, out RSIDecodedImage output);

    [DllImport(Dll)]
    public static extern int rsimage_encode_memory(
        in RSIPixels pixels, in RSIEncodeOptions options, nint allocator, out RSIEncodedData output);

    [DllImport(Dll)]
    public static extern void rsimage_free(nint data);
}
