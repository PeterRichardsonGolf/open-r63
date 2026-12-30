//! The FPS counter through the renderer that draws it in the window, at several sizes.
//!
//! `RS3_COUNTER_SHOTS=<dir>` saves the pictures; `RS3_COUNTER_BACK=<file.png>` is the image drawn
//! under the counter where its size fits (else a plain one).

use d3d8::{Image, Rect, Renderer, WgpuRenderer};
use rs3_launch::devenv::fps_counter::{Screen, Shown};

mod common;

const TEXT: &str = "118 FPS   8.5 ms";
const A8R8G8B8: u32 = 21;

/// (window, the text's middle, the line its letters stand on, the height of its capitals) with the
/// HUD in the 16:9 middle: the middle is 136 pixels from the HUD's right edge at 1080 lines, the
/// line 93 from the top.
const PLACES: [((u32, u32), u32, u32, u32); 6] = [
    ((1920, 1080), 1784, 93, 12),
    ((1024, 768), 927, 66, 9),
    ((3440, 1440), 2819, 124, 16),
    ((800, 600), 724, 52, 7),
    ((2560, 1440), 2379, 124, 16),
    ((3840, 2160), 3568, 186, 24),
];

/// `RS3_COUNTER_BACK` as BGRA when it is `w` x `h`, else a mid grey.
fn back(w: u32, h: u32) -> Vec<u8> {
    let plain = || [90, 90, 90, 255].repeat((w * h) as usize);
    let Some(path) = std::env::var_os("RS3_COUNTER_BACK") else {
        return plain();
    };
    let file = std::io::BufReader::new(std::fs::File::open(path).unwrap());
    let mut r = png::Decoder::new(file).read_info().unwrap();
    if (r.info().width, r.info().height) != (w, h) {
        return plain();
    }
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    let n = info.color_type.samples();
    buf[..info.buffer_size()]
        .chunks(n)
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect()
}

#[test]
fn the_counter_is_drawn_at_its_place_and_only_in_the_window() {
    if !d3d8::gpu_available() {
        return common::skipped("fps_counter", "no GPU");
    }
    for ((w, h), middle, baseline, cap) in PLACES {
        let mut r = WgpuRenderer::new_offscreen(w, h).expect("GPU");
        r.write_back_buffer(A8R8G8B8, Rect { x: 0, y: 0, w, h }, 4 * w, &back(w, h));
        let before = r.shown_image().unwrap();
        let c = Shown::new(
            TEXT,
            &Screen {
                back: (w, h),
                host: (w, h),
                wide: Some((1.0, 1.778)),
            },
        );
        r.set_counter(Some(&c.img), c.x, c.y);
        let shown = r.shown_image().unwrap();
        let changed: Vec<(u32, u32)> = (0..w * h)
            .filter(|i| {
                let o = (*i * 4) as usize;
                before.rgba[o..o + 4]
                    .iter()
                    .zip(&shown.rgba[o..o + 4])
                    .any(|(a, b)| a.abs_diff(*b) > 8)
            })
            .map(|i| (i % w, i / w))
            .collect();
        assert!(changed.len() > 100, "{w}x{h}: {} pixels", changed.len());
        let ends = |v: Vec<u32>| (*v.iter().min().unwrap(), *v.iter().max().unwrap());
        let (left, right) = ends(changed.iter().map(|c| c.0).collect());
        let (top, bottom) = ends(changed.iter().map(|c| c.1).collect());
        // The shadow reaches a little past the letters, to the right and below; the round letters
        // go a little past their lines.
        let slack = 1 + h.div_ceil(1080);
        assert!(
            ((left + right) / 2).abs_diff(middle) <= 2 * slack,
            "{w}x{h}: {left} to {right}, wanted around {middle}"
        );
        assert!(
            (baseline..=baseline + slack).contains(&bottom),
            "{w}x{h}: down to {bottom}"
        );
        assert!(
            (baseline - cap - slack..=baseline - cap).contains(&top),
            "{w}x{h}: from {top}"
        );
        // The letters themselves, light over the grey, stand on the line.
        let light = |x: &u32| {
            (top..=bottom)
                .rev()
                .find(|y| shown.rgba[((y * w + x) * 4) as usize] > 170)
        };
        if std::env::var_os("RS3_COUNTER_BACK").is_none() {
            let lowest = (left..=right).filter_map(|x| light(&x)).max().unwrap();
            assert!(
                (baseline - 1..baseline + slack).contains(&lowest),
                "{w}x{h}: letters down to {lowest}"
            );
        }
        assert!(
            r.read_back().unwrap().rgba == before.rgba,
            "{w}x{h}: a screenshot has no counter"
        );
        if let Some(dir) = std::env::var_os("RS3_COUNTER_SHOTS") {
            save(
                &std::path::Path::new(&dir).join(format!("shot-{w}x{h}.png")),
                &shown,
            );
        }
    }
}

fn save(path: &std::path::Path, img: &Image) {
    rs3_launch::save_png(path, img).unwrap();
}
