//! The color key (`key`, `color byattribute … key true`) in saved images:
//! composited on the CPU into PNGs, written as a gradient with `<text>` in
//! SVGs. Layout is shared with the window (`ColorKey::layout`).

use std::fmt::Write as _;

use flexview_core::Scene;
use flexview_core::attributes::ColorKey;

use crate::labels::{TEXT_PAD, text_coverage};

/// Black or white, whichever reads on the background.
fn text_color(scene: &Scene) -> [u8; 3] {
    let b = scene.graphics.background;
    let lum = 0.299 * b[0] as f32 + 0.587 * b[1] as f32 + 0.114 * b[2] as f32;
    if lum < 127.5 {
        [255, 255, 255]
    } else {
        [0, 0, 0]
    }
}

/// The key to draw, if one is shown.
fn shown_key(scene: &Scene) -> Option<&ColorKey> {
    scene
        .color_key
        .as_ref()
        .filter(|k| k.shown && !k.stops.is_empty())
}

/// Draw the key into an RGBA image of `w × h`.
pub fn draw_png(scene: &Scene, rgba: &mut [u8], w: u32, h: u32) {
    let Some(key) = shown_key(scene) else {
        return;
    };
    let l = key.layout(w as f32, h as f32);
    let text = text_color(scene);
    let mut blend = |x: i64, y: i64, c: [u8; 3], a: f32| {
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 || a <= 0.0 {
            return;
        }
        let i = ((y as u64 * w as u64 + x as u64) * 4) as usize;
        for k in 0..3 {
            rgba[i + k] = (c[k] as f32 * a + rgba[i + k] as f32 * (1.0 - a)).round() as u8;
        }
        rgba[i + 3] = rgba[i + 3].max((a * 255.0) as u8);
    };
    let [x0, y0, x1, y1] = l.bar.map(|v| v.round() as i64);
    let span = (x1 - x0).max(1) as f32;
    for x in x0..x1 {
        let c = key.color_at((x - x0) as f32 / span);
        for y in y0..y1 {
            blend(x, y, [c[0], c[1], c[2]], 1.0);
        }
    }
    // Outline in the text color, faint.
    for x in x0 - 1..=x1 {
        blend(x, y0 - 1, text, 0.35);
        blend(x, y1, text, 0.35);
    }
    for y in y0..y1 {
        blend(x0 - 1, y, text, 0.35);
        blend(x1, y, text, 0.35);
    }
    // `anchor`: 0 left edge at x, 0.5 centered, 1 right edge at x.
    let mut stamp = |s: &str, x: f32, top: f32, anchor: f32| {
        let (tw, th, cov) = text_coverage(s, l.font);
        let pad = TEXT_PAD as f32;
        let ink = tw as f32 - 2.0 * pad;
        let left = x - pad - anchor * ink;
        let left = left.clamp(0.0, (w as f32 - tw as f32).max(0.0)) as i64;
        let top = (top - pad) as i64;
        for yy in 0..th as i64 {
            for xx in 0..tw as i64 {
                let a = cov[(yy * tw as i64 + xx) as usize] as f32 / 255.0;
                blend(left + xx, top + yy, text, a);
            }
        }
    };
    for (x, top, s, anchor) in &l.ticks {
        stamp(s, *x, *top, *anchor);
    }
    if !key.title.is_empty() {
        stamp(&key.title, l.title[0], l.title[1] - l.font, 0.0);
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The key as an SVG group (empty when no key is shown).
pub fn svg(scene: &Scene, w: u32, h: u32) -> String {
    let Some(key) = shown_key(scene) else {
        return String::new();
    };
    let l = key.layout(w as f32, h as f32);
    let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    let text = hex(text_color(scene));
    let (lo, hi) = key.range();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<g id=\"color-key\" font-family=\"Ubuntu, Arial, sans-serif\" font-size=\"{:.1}\" fill=\"{text}\">",
        l.font
    );
    out.push_str(
        "<defs><linearGradient id=\"key-gradient\" x1=\"0\" x2=\"1\" y1=\"0\" y2=\"0\">\n",
    );
    // Enough samples to follow any palette exactly between its stops.
    let mut offsets: Vec<f32> = key
        .stops
        .iter()
        .map(|(v, _)| if hi > lo { (v - lo) / (hi - lo) } else { 0.0 })
        .collect();
    offsets.extend((0..=16).map(|i| i as f32 / 16.0));
    offsets.retain(|t| (0.0..=1.0).contains(t));
    offsets.sort_by(f32::total_cmp);
    offsets.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    for t in offsets {
        let c = key.color_at(t);
        let _ = writeln!(
            out,
            "<stop offset=\"{t:.4}\" stop-color=\"{}\"/>",
            hex([c[0], c[1], c[2]])
        );
    }
    out.push_str("</linearGradient></defs>\n");
    let [x0, y0, x1, y1] = l.bar;
    let _ = writeln!(
        out,
        "<rect x=\"{x0:.1}\" y=\"{y0:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"url(#key-gradient)\" \
         stroke=\"{text}\" stroke-opacity=\"0.35\" stroke-width=\"1\"/>",
        x1 - x0,
        y1 - y0
    );
    for (x, top, s, anchor) in &l.ticks {
        let align = match *anchor {
            a if a < 0.25 => "start",
            a if a > 0.75 => "end",
            _ => "middle",
        };
        let _ = writeln!(
            out,
            "<text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"{align}\">{}</text>",
            top + l.font * 0.8,
            xml_escape(s)
        );
    }
    if !key.title.is_empty() {
        let _ = writeln!(
            out,
            "<text x=\"{:.1}\" y=\"{:.1}\">{}</text>",
            l.title[0],
            l.title[1],
            xml_escape(&key.title)
        );
    }
    out.push_str("</g>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use flexview_core::attributes::KeyPosition;

    #[test]
    fn key_in_png_and_svg() {
        let mut scene = Scene::new();
        scene.graphics.background = [255, 255, 255, 255];
        let (w, h) = (1200u32, 900u32);
        let mut img = vec![255u8; (w * h * 4) as usize];
        draw_png(&scene, &mut img, w, h);
        assert!(img.iter().all(|&b| b == 255), "no key: unchanged");
        assert!(svg(&scene, w, h).is_empty());
        scene.color_key = Some(ColorKey {
            title: "iptm".into(),
            stops: vec![(0.0, [255, 0, 0, 255]), (1.0, [0, 0, 255, 255])],
            shown: true,
            position: KeyPosition::BottomRight,
        });
        draw_png(&scene, &mut img, w, h);
        let l = scene.color_key.as_ref().unwrap().layout(w as f32, h as f32);
        let px = |x: f32, y: f32| {
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            [img[i], img[i + 1], img[i + 2]]
        };
        let mid_y = (l.bar[1] + l.bar[3]) / 2.0;
        assert!(px(l.bar[0] + 1.0, mid_y)[0] > 240, "red end");
        assert!(px(l.bar[2] - 2.0, mid_y)[2] > 240, "blue end");
        // Dark text on the white background, somewhere under the bar.
        let dark = (l.bar[3] as u32..(l.bar[3] + l.font * 1.6) as u32)
            .flat_map(|y| (l.bar[0] as u32..l.bar[2] as u32).map(move |x| (x, y)))
            .any(|(x, y)| px(x as f32, y as f32)[0] < 128);
        assert!(dark, "tick labels drawn");
        let s = svg(&scene, w, h);
        assert!(s.contains("id=\"color-key\"") && s.contains(">iptm</text>"));
        assert!(s.contains("stop-color=\"#ff0000\"") && s.contains("fill=\"#000000\""));
    }
}
