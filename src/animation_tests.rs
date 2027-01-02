use super::*;
use image::RgbaImage;
use std::ptr::{null, null_mut};

fn options(width: u32, height: u32) -> RSIAnimationOptions {
    RSIAnimationOptions {
        struct_size: size_of::<RSIAnimationOptions>() as u32,
        width,
        height,
        quality: 0,
        effort: 0,
        lossless: 0,
        loop_count: 0,
        filter: 1,
    }
}

/// 閉じ忘れを防ぐ
struct Animation(*mut RSIAnimation);

impl Drop for Animation {
    fn drop(&mut self) {
        rsimage_animation_close(self.0);
    }
}

impl Animation {
    fn new(options: &RSIAnimationOptions) -> Self {
        let mut animation = null_mut();
        assert_eq!(rsimage_animation_create(options, &mut animation), RSIResult::Ok);
        Self(animation)
    }

    fn add(&self, image: &RgbaImage, timestamp: i32) -> RSIResult {
        let pixels = RSIPixels {
            data: image.as_raw().as_ptr(),
            size: image.as_raw().len(),
            width: image.width(),
            height: image.height(),
            stride: 0,
            format: 0,
        };
        rsimage_animation_add(self.0, &pixels, timestamp)
    }

    fn finish(&self, end_timestamp: i32) -> Result<Vec<u8>> {
        let mut output = RSIEncodedData { data: 1 as *mut u8, size: 1 };
        let result = rsimage_animation_finish(self.0, end_timestamp, None, &mut output);
        if result != RSIResult::Ok {
            assert!(output.data.is_null() && output.size == 0);
            return Err(result);
        }
        let data = unsafe { std::slice::from_raw_parts(output.data, output.size) }.to_vec();
        rsimage_free(output.data);
        Ok(data)
    }
}

struct Frame {
    image: RgbaImage,

    /// 表示する時間（ミリ秒）
    duration: i32,
}

/// 展開する。image クレートは、フレームを重ねる計算で色が 1 ずれることがあるため、libwebp を使う
fn decode(data: &[u8]) -> Vec<Frame> {
    unsafe {
        let data = WebPData { bytes: data.as_ptr(), size: data.len() };
        let decoder = WebPAnimDecoderNewInternal(&data, null(), WEBP_DEMUX_ABI_VERSION as i32);
        assert!(!decoder.is_null());
        let mut info = std::mem::zeroed();
        assert_eq!(WebPAnimDecoderGetInfo(decoder, &mut info), 1);
        let (width, height) = (info.canvas_width, info.canvas_height);

        let (mut frames, mut previous) = (vec![], 0);
        while WebPAnimDecoderHasMoreFrames(decoder) != 0 {
            let (mut pixels, mut end) = (null_mut(), 0);
            assert_eq!(WebPAnimDecoderGetNext(decoder, &mut pixels, &mut end), 1);
            let pixels = std::slice::from_raw_parts(pixels, (width * height * 4) as usize).to_vec();
            frames.push(Frame { image: RgbaImage::from_raw(width, height, pixels).unwrap(), duration: end - previous });
            previous = end;
        }
        WebPAnimDecoderDelete(decoder);
        assert_eq!(frames.len(), info.frame_count as usize);
        frames
    }
}

fn durations(frames: &[Frame]) -> Vec<i32> {
    frames.iter().map(|x| x.duration).collect()
}

/// 四角が右に動いていく画像
fn moving(index: u32, alpha: u8) -> RgbaImage {
    RgbaImage::from_fn(64, 48, |x, y| {
        let inside = (index * 8..index * 8 + 16).contains(&x) && (16..32).contains(&y);
        if inside { Rgba([220, 40, 30, 255]) } else { Rgba([20, (x * 2) as u8, (y * 3) as u8, alpha]) }
    })
}

fn max_difference(a: &RgbaImage, b: &RgbaImage) -> u8 {
    assert_eq!(a.dimensions(), b.dimensions());
    a.as_raw().iter().zip(b.as_raw()).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
}

/// アニメーション全体の設定（ANIM）に書かれた、繰り返す回数
fn loop_count(data: &[u8]) -> u16 {
    let position = data.windows(4).position(|x| x == b"ANIM").unwrap();
    u16::from_le_bytes([data[position + 12], data[position + 13]])
}

#[test]
fn lossless_keeps_pixels_and_times() {
    for alpha in [255, 0, 128] {
        let animation = Animation::new(&RSIAnimationOptions { lossless: 1, loop_count: 3, ..options(64, 48) });
        // 間隔は一定でなくてよく、最初が 0 でなくてもよい
        let times = [100, 133, 200, 1200];
        for (i, time) in times.into_iter().enumerate() {
            assert_eq!(animation.add(&moving(i as u32, alpha), time), RSIResult::Ok);
        }
        let data = animation.finish(1250).unwrap();
        assert_eq!(loop_count(&data), 3);

        let frames = decode(&data);
        assert_eq!(durations(&frames), [33, 67, 1000, 50]);
        for (i, frame) in frames.iter().enumerate() {
            let expected = moving(i as u32, alpha);
            for (a, b) in frame.image.pixels().zip(expected.pixels()) {
                // 完全に透明な画素の色は、残らなくてよい
                assert!(a == b || a[3] == 0 && b[3] == 0, "{alpha} {i}: {a:?} {b:?}");
            }
        }
    }
}

#[test]
fn lossy_is_close_and_quality_changes_size() {
    let encode = |quality| {
        let animation = Animation::new(&RSIAnimationOptions { quality, ..options(64, 48) });
        for i in 0..5 {
            assert_eq!(animation.add(&moving(i, 255), i as i32 * 50), RSIResult::Ok);
        }
        animation.finish(250).unwrap()
    };
    let (low, high) = (encode(10), encode(95));
    assert!(low.len() < high.len());
    assert_eq!(loop_count(&high), 0);

    let frames = decode(&high);
    assert_eq!(frames.len(), 5);
    for (i, frame) in frames.iter().enumerate() {
        let expected = moving(i as u32, 255);
        // 動いた四角が前の位置に残っていれば、差の合計が大きくなる
        let total: u64 = frame.image.as_raw().iter().zip(expected.as_raw()).map(|(a, b)| a.abs_diff(*b) as u64).sum();
        assert!(total / (expected.as_raw().len() as u64) < 6, "{i}: {total}");
    }
}

/// 変化のないフレームは 1 つにまとめられるが、表示する時間は変わらない
#[test]
fn same_frames_keep_total_time() {
    let animation = Animation::new(&options(64, 48));
    for i in 0..10 {
        assert_eq!(animation.add(&moving(i / 5, 255), i as i32 * 40), RSIResult::Ok);
    }
    let frames = decode(&animation.finish(400).unwrap());
    assert_eq!(durations(&frames).iter().sum::<i32>(), 400);
    assert!(frames.len() < 10);
}

#[test]
fn reads_bgra_with_padding() {
    let image = moving(1, 255);
    let stride = 64 * 4 + 12;
    let mut data = vec![];
    for row in image.rows() {
        row.for_each(|x| data.extend([x[2], x[1], x[0], x[3]]));
        data.extend([7; 12]);
    }
    // 最後の行の余白は、なくてもよい
    data.truncate(data.len() - 12);
    let pixels = RSIPixels { data: data.as_ptr(), size: data.len(), width: 64, height: 48, stride, format: 1 };

    for size in [(64, 48), (32, 48)] {
        let animation = Animation::new(&RSIAnimationOptions { lossless: 1, filter: 0, ..options(size.0, size.1) });
        assert_eq!(rsimage_animation_add(animation.0, &pixels, 0), RSIResult::Ok);
        assert_eq!(animation.add(&moving(3, 255), 10), RSIResult::Ok);
        let frames = decode(&animation.finish(20).unwrap());
        let expected = resize(&image, size.0, size.1, FilterType::Nearest);
        assert_eq!(max_difference(&frames[0].image, &expected), 0);
    }
}

#[test]
fn resizes_to_exact_size() {
    for (width, height) in [(20, 48), (100, 100)] {
        let animation = Animation::new(&options(width, height));
        assert_eq!(animation.add(&moving(0, 255), 0), RSIResult::Ok);
        assert_eq!(animation.add(&moving(4, 255), 100), RSIResult::Ok);
        for frame in decode(&animation.finish(200).unwrap()) {
            assert_eq!(frame.image.dimensions(), (width, height));
        }
    }
}

#[test]
fn single_frame_can_be_opened() {
    let animation = Animation::new(&RSIAnimationOptions { lossless: 1, ..options(64, 48) });
    assert_eq!(animation.add(&moving(0, 255), 0), RSIResult::Ok);
    let image = image::load_from_memory(&animation.finish(100).unwrap()).unwrap().into_rgba8();
    assert_eq!(max_difference(&image, &moving(0, 255)), 0);
}

/// 引数の誤りは無視して続けられる。終えた後は、閉じることだけができる
#[test]
fn invalid_input_does_not_break_animation() {
    use RSIResult::{InvalidInput, Ok};
    let animation = Animation::new(&options(64, 48));
    let image = moving(0, 255);
    assert_eq!(animation.finish(10), Err(InvalidInput));
    assert_eq!(animation.add(&image, -1), InvalidInput);
    assert_eq!(animation.add(&image, 50), Ok);
    assert_eq!(animation.add(&image, 50), InvalidInput);
    assert_eq!(animation.add(&image, 49), InvalidInput);
    assert_eq!(rsimage_animation_add(animation.0, null(), 60), InvalidInput);
    let short = RSIPixels { data: image.as_raw().as_ptr(), size: 100, width: 64, height: 48, stride: 0, format: 0 };
    assert_eq!(rsimage_animation_add(animation.0, &short, 60), InvalidInput);
    assert_eq!(animation.finish(50), Err(InvalidInput));
    assert_eq!(rsimage_animation_finish(animation.0, 60, None, null_mut()), InvalidInput);

    assert_eq!(animation.add(&moving(1, 255), 60), Ok);
    assert_eq!(durations(&decode(&animation.finish(80).unwrap())), [10, 20]);
    assert_eq!(animation.add(&image, 100), InvalidInput);
    assert_eq!(animation.finish(100), Err(InvalidInput));

    assert_eq!(rsimage_animation_add(null_mut(), &short, 0), InvalidInput);
    let mut output = RSIEncodedData { data: null_mut(), size: 0 };
    assert_eq!(rsimage_animation_finish(null_mut(), 0, None, &mut output), InvalidInput);
    rsimage_animation_close(null_mut());
}

#[test]
fn rejects_invalid_options() {
    let base = options(64, 48);
    let invalid = [
        RSIAnimationOptions { struct_size: 4, ..base },
        RSIAnimationOptions { width: 0, ..base },
        RSIAnimationOptions { height: 0, ..base },
        RSIAnimationOptions { quality: 101, ..base },
        RSIAnimationOptions { effort: 10, ..base },
        RSIAnimationOptions { lossless: 2, ..base },
        RSIAnimationOptions { loop_count: 65536, ..base },
        RSIAnimationOptions { filter: 5, ..base },
    ];
    let mut animation = 1 as *mut RSIAnimation;
    for options in &invalid {
        assert_eq!(rsimage_animation_create(options, &mut animation), RSIResult::InvalidInput);
        assert!(animation.is_null());
    }
    assert_eq!(rsimage_animation_create(null(), &mut animation), RSIResult::InvalidInput);
    assert_eq!(rsimage_animation_create(&base, null_mut()), RSIResult::InvalidInput);
    assert_eq!(rsimage_animation_create(&options(16384, 1), &mut animation), RSIResult::AllocationFailure);
}

/// すべての手間の設定で作れる。途中で閉じても問題ない
#[test]
fn all_efforts_work() {
    for lossless in [0, 1] {
        for effort in 1..=9 {
            let animation = Animation::new(&RSIAnimationOptions { lossless, effort, ..options(64, 48) });
            assert_eq!(animation.add(&moving(0, 255), 0), RSIResult::Ok);
            if effort % 2 == 0 {
                continue;
            }
            assert_eq!(animation.add(&moving(2, 255), 100), RSIResult::Ok);
            assert_eq!(decode(&animation.finish(200).unwrap()).len(), 2);
        }
    }
}
