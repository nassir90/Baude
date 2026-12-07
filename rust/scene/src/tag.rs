//! A present's tag: its name written on the tag's paper, as scenerender.py's _tag draws it with cairo and Pango (here
//! tiny-skia and ab_glyph, in the package's label font). Paper (tag.paper, #aarrggbb or #rrggbb) rounded at its
//! corners; a hole for its string unless tag.hole is "none"; its words centred with align "center", a soft glow of
//! tag.glow behind them, in up to tag.lines lines, smaller till they fit. Pixels are premultiplied RGBA, as cairo's
//! are, so the shader sees what it sees in the Python app.

use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use serde_json::Value;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::spec::{argb, str_of};

pub struct TagPixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn draw(spec: &Value, label: &str, font: Option<&FontArc>) -> Option<TagPixels> {
    let w = spec
        .get("width")
        .and_then(Value::as_u64)
        .unwrap_or(320)
        .max(1) as u32;
    let h = spec
        .get("height")
        .and_then(Value::as_u64)
        .unwrap_or(96)
        .max(1) as u32;
    let mut pix = Pixmap::new(w, h)?;
    let (wf, hf) = (w as f32, h as f32);
    let r = hf * 0.19;
    fill(
        &mut pix,
        rounded(wf, hf, r)?,
        argb(str_of(spec, "paper"), [0.97, 0.95, 0.89, 1.0]),
    );
    let hole = str_of(spec, "hole").unwrap_or("#c9b98f");
    let left = if hole == "none" { hf * 0.15 } else { hf * 0.44 };
    if hole != "none" {
        let circle = PathBuilder::from_circle(hf * 0.23, hf / 2.0, hf * 0.075)?;
        fill(&mut pix, circle, argb(Some(hole), [0.79, 0.73, 0.56, 1.0]));
    }
    let lines = spec
        .get("lines")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, 3) as usize;
    let centre = str_of(spec, "align") == Some("center");
    let room = wf - left - hf * 0.15;
    let glow = str_of(spec, "glow").map(|g| argb(Some(g), [1.0; 4]));
    let ink = argb(str_of(spec, "ink"), [0.16, 0.11, 0.08, 1.0]);
    if let Some(font) = font {
        let band = hf;
        let mut size = band * 0.5 / lines.min(2) as f32 * if lines > 1 { 1.25 } else { 1.0 };
        let (mut text, mut scaled);
        loop {
            scaled = font.as_scaled(font.pt_to_px_scale(size).unwrap_or(PxScale::from(size)));
            let fits;
            (text, fits) = layout(&scaled, label, room, lines);
            if fits || size <= band * 0.16 {
                break;
            }
            size -= 1.0;
        }
        let line_h = scaled.ascent() - scaled.descent();
        let y = (band - line_h * text.len() as f32) / 2.0;
        let mut paint = |dx: f32, dy: f32, colour: [f32; 4]| {
            for (i, line) in text.iter().enumerate() {
                let lw = width(&scaled, line);
                let x = left + if centre { (room - lw) / 2.0 } else { 0.0 } + dx;
                write(
                    &mut pix,
                    &scaled,
                    line,
                    x,
                    y + dy + scaled.ascent() + line_h * i as f32,
                    colour,
                );
            }
        };
        if let Some(g) = glow {
            let spread = (band * 0.08 / lines as f32).max(1.0);
            let colour = [g[0], g[1], g[2], g[3] * 0.18];
            for (dx, dy) in [
                (-1.0, 0.0),
                (1.0, 0.0),
                (0.0, -1.0),
                (0.0, 1.0),
                (-0.7, -0.7),
                (0.7, 0.7),
                (-0.7, 0.7),
                (0.7, -0.7),
            ] {
                paint(dx * spread, dy * spread + band * 0.012, colour);
            }
        }
        paint(0.0, 0.0, ink);
    }
    Some(TagPixels {
        width: w,
        height: h,
        rgba: pix.take(),
    })
}

fn rounded(w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    // (a circle's quarter as a cubic: its handles k × r long)
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(r, 0.0);
    pb.line_to(w - r, 0.0);
    pb.cubic_to(w - r + k, 0.0, w, r - k, w, r);
    pb.line_to(w, h - r);
    pb.cubic_to(w, h - r + k, w - r + k, h, w - r, h);
    pb.line_to(r, h);
    pb.cubic_to(r - k, h, 0.0, h - r + k, 0.0, h - r);
    pb.line_to(0.0, r);
    pb.cubic_to(0.0, r - k, r - k, 0.0, r, 0.0);
    pb.close();
    pb.finish()
}

fn fill(pix: &mut Pixmap, path: tiny_skia::Path, c: [f32; 4]) {
    let mut paint = Paint::default();
    paint.set_color_rgba8(byte(c[0]), byte(c[1]), byte(c[2]), byte(c[3]));
    paint.anti_alias = true;
    pix.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn width<F: Font>(font: &ab_glyph::PxScaleFont<F>, text: &str) -> f32 {
    let mut w = 0.0;
    let mut last = None;
    for c in text.chars() {
        let id = font.glyph_id(c);
        if let Some(prev) = last {
            w += font.kern(prev, id);
        }
        w += font.h_advance(id);
        last = Some(id);
    }
    w
}

/// The label in at most `lines` lines of `room` px (wrapped at words, or within one too long for a line), and
/// whether it fit; what didn't is cut short with an ellipsis, as Pango's END ellipsizing does.
fn layout<F: Font>(
    font: &ab_glyph::PxScaleFont<F>,
    text: &str,
    room: f32,
    lines: usize,
) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::new();
    if lines == 1 {
        out.push(text.to_owned());
    } else {
        for word in text.split_whitespace() {
            if let Some(line) = out.last_mut() {
                let joined = format!("{line} {word}");
                if width(font, &joined) <= room {
                    *line = joined;
                    continue;
                }
            }
            // (a word on a line of its own: broken where it reaches the edge, if it's too long for one)
            let mut line = String::new();
            for c in word.chars() {
                if !line.is_empty() && width(font, &format!("{line}{c}")) > room {
                    out.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
            out.push(line);
        }
        if out.is_empty() {
            out.push(String::new());
        }
    }
    let mut fits = out.len() <= lines;
    out.truncate(lines);
    let last = out.len() - 1;
    if !fits || width(font, &out[last]) > room {
        fits = false;
        let mut cut: Vec<char> = out[last].chars().collect();
        while !cut.is_empty() && width(font, &format!("{}…", cut.iter().collect::<String>())) > room
        {
            cut.pop();
        }
        out[last] = format!("{}…", cut.iter().collect::<String>().trim_end());
    }
    (out, fits)
}

/// A line of text drawn at (x, baseline) in a straight colour, over what's there (premultiplied).
fn write<F: Font>(
    pix: &mut Pixmap,
    font: &ab_glyph::PxScaleFont<F>,
    text: &str,
    x: f32,
    baseline: f32,
    c: [f32; 4],
) {
    let (w, h) = (pix.width() as i32, pix.height() as i32);
    let data = pix.data_mut();
    let mut caret = x;
    let mut last = None;
    for ch in text.chars() {
        let id = font.glyph_id(ch);
        if let Some(prev) = last {
            caret += font.kern(prev, id);
        }
        let glyph = id.with_scale_and_position(font.scale(), point(caret, baseline));
        caret += font.h_advance(id);
        last = Some(id);
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let b = outline.px_bounds();
        outline.draw(|gx, gy, cover| {
            let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
            if px < 0 || py < 0 || px >= w || py >= h {
                return;
            }
            let a = c[3] * cover.clamp(0.0, 1.0);
            let i = (py * w + px) as usize * 4;
            for k in 0..3 {
                let dst = f32::from(data[i + k]) / 255.0;
                data[i + k] = byte(c[k] * a + dst * (1.0 - a));
            }
            let dst = f32::from(data[i + 3]) / 255.0;
            data[i + 3] = byte(a + dst * (1.0 - a));
        });
    }
}
