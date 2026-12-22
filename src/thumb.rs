//! Built-in thumbnail renderer, so chafa is optional.
//!
//! Each character cell shows two pixels: the upper half block `▀` takes the
//! top pixel as its foreground colour and the bottom pixel as its background.
//! Terminal cells are about twice as tall as wide, so the pixels come out
//! roughly square.

use image::imageops::FilterType;
use std::fmt::Write;
use std::path::Path;

/// Renders the image at `path` to fit in `cols` x `rows` cells, as lines of
/// 24-bit-colour escape sequences. None if the file cannot be decoded.
pub fn render(path: &Path, cols: usize, rows: usize) -> Option<String> {
    render_with(path, cols, rows, truecolor_supported())
}

/// Every modern terminal handles 24-bit colour except macOS's Terminal.app
/// before macOS 26, which gets the 256-colour palette instead. COLORTERM
/// overrides the guess either way.
fn truecolor_supported() -> bool {
    match std::env::var("COLORTERM") {
        Ok(v) if v == "truecolor" || v == "24bit" => true,
        _ => std::env::var("TERM_PROGRAM").map_or(true, |t| t != "Apple_Terminal"),
    }
}

/// The SGR colour parameters for an RGB colour as foreground (38) or
/// background (48).
fn sgr(layer: u8, [r, g, b]: [u8; 3], truecolor: bool) -> String {
    if truecolor {
        format!("{layer};2;{r};{g};{b}")
    } else {
        format!("{layer};5;{}", xterm256(r, g, b))
    }
}

/// Nearest colour in the xterm 256-colour palette: the 6x6x6 cube or the
/// 24-step grey ramp, whichever is closer.
fn xterm256(r: u8, g: u8, b: u8) -> u8 {
    const LEVELS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let near = |v: u8| -> usize { (0..6).min_by_key(|&i| (LEVELS[i] - v as i32).abs()).unwrap_or(0) };
    let (ri, gi, bi) = (near(r), near(g), near(b));
    let cube = (LEVELS[ri], LEVELS[gi], LEVELS[bi]);
    let avg = (r as i32 + g as i32 + b as i32) / 3;
    let gi_ = ((avg - 8).max(0) / 10).min(23);
    let grey = 8 + gi_ * 10;
    let dist =
        |(a, b2, c): (i32, i32, i32)| (a - r as i32).pow(2) + (b2 - g as i32).pow(2) + (c - b as i32).pow(2);
    if dist((grey, grey, grey)) < dist(cube) {
        (232 + gi_) as u8
    } else {
        (16 + 36 * ri + 6 * gi + bi) as u8
    }
}

fn render_with(path: &Path, cols: usize, rows: usize, truecolor: bool) -> Option<String> {
    if cols == 0 || rows == 0 {
        return None;
    }
    let img = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?
        .to_rgb8();
    let (iw, ih) = img.dimensions();
    if iw == 0 || ih == 0 {
        return None;
    }
    let scale = f64::min(cols as f64 / iw as f64, (rows * 2) as f64 / ih as f64);
    let w = ((iw as f64 * scale).round() as u32).max(1);
    let h = ((ih as f64 * scale).round() as u32).max(1);
    let img = image::imageops::resize(&img, w, h, FilterType::Triangle);

    let mut out = String::with_capacity((w * h) as usize * 20);
    for y in (0..h).step_by(2) {
        let mut last: Option<([u8; 3], Option<[u8; 3]>)> = None;
        for x in 0..w {
            let top = img.get_pixel(x, y).0;
            let bottom = (y + 1 < h).then(|| img.get_pixel(x, y + 1).0);
            // Only emit colour codes when they change: much less output.
            if last != Some((top, bottom)) {
                let fg = sgr(38, top, truecolor);
                match bottom {
                    Some(bottom) => {
                        let _ = write!(out, "\x1b[{fg};{}m", sgr(48, bottom, truecolor));
                    }
                    None => {
                        let _ = write!(out, "\x1b[0;{fg}m");
                    }
                }
                last = Some((top, bottom));
            }
            out.push('▀');
        }
        out.push_str("\x1b[0m\n");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn sample(w: u32, h: u32) -> std::path::PathBuf {
        // Tests run in parallel and delete their image, so never share one.
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("crabtube-thumb-test-{}-{n}.png", std::process::id()));
        image::RgbImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                [255, 0, 0].into()
            } else {
                [0, 0, 255].into()
            }
        })
        .save(&path)
        .unwrap();
        path
    }

    #[test]
    fn fits_wide_image_to_width() {
        let p = sample(160, 90);
        let s = render_with(&p, 32, 20, true).unwrap();
        let lines: Vec<&str> = s.lines().collect();
        assert_eq!(lines.len(), 9); // 32 x 18 pixels -> 9 rows of cells
        assert_eq!(lines[0].matches('▀').count(), 32);
        assert!(lines[0].starts_with("\x1b[38;2;255;0;0;48;2;255;0;0m"));
        assert!(lines[0].contains("0;0;255"));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn falls_back_to_256_colours() {
        let p = sample(160, 90);
        let s = render_with(&p, 32, 20, false).unwrap();
        assert!(s.starts_with("\x1b[38;5;196;48;5;196m")); // pure red
        assert!(s.contains("38;5;21;48;5;21m")); // pure blue
        assert!(!s.contains(";2;"));
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn maps_to_xterm_palette() {
        assert_eq!(xterm256(0, 0, 0), 16);
        assert_eq!(xterm256(255, 255, 255), 231);
        assert_eq!(xterm256(128, 128, 128), 244);
        assert_eq!(xterm256(255, 0, 0), 196);
    }

    #[test]
    fn fits_tall_image_to_height() {
        let p = sample(50, 100);
        let s = render(&p, 80, 5).unwrap();
        assert_eq!(s.lines().count(), 5);
        assert_eq!(s.lines().next().unwrap().matches('▀').count(), 5);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn rejects_non_images() {
        let p = std::env::temp_dir().join(format!("crabtube-not-image-{}.jpg", std::process::id()));
        std::fs::write(&p, "<html>").unwrap();
        assert!(render(&p, 10, 10).is_none());
        assert!(render(Path::new("/no/such/file.jpg"), 10, 10).is_none());
        let _ = std::fs::remove_file(p);
    }
}
