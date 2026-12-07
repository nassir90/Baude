//! A theme's shelf presents as themeshelf.py draws them (for both desktop frontends): one of shelf.presents (a picture of a present, rendered in
//! 3D), and on its front face a label (a square of white paper, its top right corner folded over, a shadow under it)
//! with a page's icon standing off it in layers. Each layer is drawn flat on the plate's own square (0 to S), then
//! mapped in perspective onto shelf.faces' plate and moved toward the eye by its out. Drawn once per present and icon.

use crate::{Color, Face};
use image::{Rgba, RgbaImage};
use resvg::tiny_skia::{
    self, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, Shader,
    SpreadMode, Stroke, Transform,
};

/// The plate's own square, as themeshelf's and the phone's: 0 to S.
const S: f32 = 100.0;
/// Pixels per plate unit for the flat layers (then sampled down onto the face).
const DENSITY: f32 = 4.0;

/// The present with the icon's label on its face, in ink; None if the present can't be read. Without a face (or an
/// icon that can't be read), the present alone.
pub fn dress(
    present: &[u8],
    face: Option<&Face>,
    icon_svg: Option<&[u8]>,
    ink: Color,
) -> Option<RgbaImage> {
    let mut out = image::load_from_memory(present).ok()?.to_rgba8();
    let (Some(face), Some(icon)) = (face, icon_svg.and_then(icon_mask)) else {
        return Some(out);
    };
    let (w, h) = (out.width() as f32, out.height() as f32);
    let plate: Vec<[f32; 2]> = face.plate.iter().map(|[x, y]| [x * w, y * h]).collect();
    let square = [[0.0, 0.0], [S, 0.0], [S, S], [0.0, S]];
    let to_face = homography(&square, &plate);
    let (ox, oy) = (face.out[0] * w, face.out[1] * h);
    let ink = [
        ink.0[0] as f32 / 255.0,
        ink.0[1] as f32 / 255.0,
        ink.0[2] as f32 / 255.0,
    ];
    let side = [ink[0] * 0.5, ink[1] * 0.5, ink[2] * 0.5];
    let fold = S * 0.26;

    let mut layer = |k: f32, flat: &Pixmap| warp(&mut out, flat, &to_face, (ox * k, oy * k));
    layer(
        0.12,
        &flat(|pixmap, t| fill(pixmap, &sheet(fold), solid(0., 0., 0., 0.25), t)),
    );
    layer(0.3, &flat(|pixmap, t| paper(pixmap, fold, t)));
    let mut k = 0.3;
    while k < 1.2 {
        layer(k, &flat(|pixmap, _| stamp(pixmap, &icon, side)));
        k += 0.15;
    }
    layer(1.25, &flat(|pixmap, _| stamp(pixmap, &icon, ink)));
    Some(out)
}

/// A flat layer: the plate's square at DENSITY, drawn in plate units.
fn flat(draw: impl FnOnce(&mut Pixmap, Transform)) -> Pixmap {
    let side = (S * DENSITY) as u32;
    let mut pixmap = Pixmap::new(side, side).unwrap();
    draw(&mut pixmap, Transform::from_scale(DENSITY, DENSITY));
    pixmap
}

fn solid(r: f32, g: f32, b: f32, a: f32) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(tiny_skia::Color::from_rgba(r, g, b, a).unwrap());
    paint.anti_alias = true;
    paint
}

fn gradient(from: (f32, f32), to: (f32, f32), stops: [(f32, [f32; 3]); 2]) -> Paint<'static> {
    let stops = stops
        .iter()
        .map(|(at, [r, g, b])| {
            GradientStop::new(*at, tiny_skia::Color::from_rgba(*r, *g, *b, 1.0).unwrap())
        })
        .collect();
    let shader = LinearGradient::new(
        Point::from_xy(from.0, from.1),
        Point::from_xy(to.0, to.1),
        stops,
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(tiny_skia::Color::WHITE));
    Paint {
        shader,
        anti_alias: true,
        ..Paint::default()
    }
}

fn polygon(points: &[(f32, f32)]) -> tiny_skia::Path {
    let mut path = PathBuilder::new();
    path.move_to(points[0].0, points[0].1);
    for (x, y) in &points[1..] {
        path.line_to(*x, *y);
    }
    path.close();
    path.finish().unwrap()
}

/// The label's sheet: a square, its top right corner cut where it folds.
fn sheet(fold: f32) -> tiny_skia::Path {
    polygon(&[(0., 0.), (S - fold, 0.), (S, fold), (S, S), (0., S)])
}

fn fill(pixmap: &mut Pixmap, path: &tiny_skia::Path, paint: Paint, t: Transform) {
    pixmap.fill_path(path, &paint, FillRule::Winding, t, None);
}

fn stroke(pixmap: &mut Pixmap, path: &tiny_skia::Path, paint: Paint, t: Transform) {
    let stroke = Stroke {
        width: 0.8,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, t, None);
}

/// The paper: a warm white sheet, its edge, the fold's shadow and the folded flap.
fn paper(pixmap: &mut Pixmap, fold: f32, t: Transform) {
    let sheet = sheet(fold);
    fill(
        pixmap,
        &sheet,
        gradient(
            (0., 0.),
            (S, S),
            [(0., [1., 0.996, 0.98]), (1., [0.937, 0.918, 0.875])],
        ),
        t,
    );
    stroke(pixmap, &sheet, solid(0., 0., 0., 0.13), t);
    let shade = polygon(&[(S - fold, 0.), (S, fold), (S - fold - 4., fold + 4.)]);
    fill(pixmap, &shade, solid(0., 0., 0., 0.19), t);
    let flap = polygon(&[(S - fold, 0.), (S, fold), (S - fold, fold)]);
    fill(
        pixmap,
        &flap,
        gradient(
            (S - fold, fold),
            (S - fold / 2., fold / 2.),
            [(0., [0.863, 0.835, 0.776]), (1., [0.969, 0.953, 0.918])],
        ),
        t,
    );
    stroke(pixmap, &flap, solid(0., 0., 0., 0.15), t);
}

/// A symbolic icon's coverage (its alpha), drawn at the label's icon size: 0.76 of the plate, centred.
fn icon_mask(svg: &[u8]) -> Option<Pixmap> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
    let side = S * 0.76 * DENSITY;
    let mut pixmap = Pixmap::new(side as u32, side as u32)?;
    let size = tree.size();
    let scale = side / size.width().max(size.height());
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(pixmap)
}

/// The icon in colour (a symbolic icon recoloured as GTK does: its coverage, in the one colour), centred on the plate.
fn stamp(pixmap: &mut Pixmap, icon: &Pixmap, [r, g, b]: [f32; 3]) {
    let at = ((S - S * 0.76) / 2. * DENSITY) as i32;
    let mut tinted = icon.clone();
    for pixel in tinted.pixels_mut() {
        *pixel = tiny_skia::ColorU8::from_rgba(
            (r * 255.0) as u8,
            (g * 255.0) as u8,
            (b * 255.0) as u8,
            pixel.alpha(),
        )
        .premultiply();
    }
    pixmap.draw_pixmap(
        at,
        at,
        tinted.as_ref(),
        &tiny_skia::PixmapPaint::default(),
        Transform::identity(),
        None,
    );
}

/// The 3×3 projective map (row-major) taking four points src to four points dst (themeshelf.homography).
fn homography(src: &[[f32; 2]; 4], dst: &[[f32; 2]]) -> [f64; 9] {
    let mut a = [[0f64; 9]; 8];
    for (i, ([x, y], [u, v])) in src.iter().zip(dst).enumerate() {
        let (x, y, u, v) = (*x as f64, *y as f64, *u as f64, *v as f64);
        a[2 * i] = [x, y, 1., 0., 0., 0., -u * x, -u * y, u];
        a[2 * i + 1] = [0., 0., 0., x, y, 1., -v * x, -v * y, v];
    }
    for c in 0..8 {
        let p = (c..8)
            .max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))
            .unwrap();
        a.swap(c, p);
        for r in 0..8 {
            if r != c && a[c][c] != 0. {
                let f = a[r][c] / a[c][c];
                for k in 0..9 {
                    a[r][k] -= f * a[c][k];
                }
            }
        }
    }
    let mut h = [1f64; 9];
    for i in 0..8 {
        h[i] = a[i][8] / a[i][i];
    }
    h
}

fn invert(h: &[f64; 9]) -> [f64; 9] {
    let [a, b, c, d, e, f, g, i, j] = *h;
    let det = a * (e * j - f * i) - b * (d * j - f * g) + c * (d * i - e * g);
    [
        (e * j - f * i) / det,
        (c * i - b * j) / det,
        (b * f - c * e) / det,
        (f * g - d * j) / det,
        (a * j - c * g) / det,
        (c * d - a * f) / det,
        (d * i - e * g) / det,
        (b * g - a * i) / det,
        (a * e - b * d) / det,
    ]
}

fn apply(h: &[f64; 9], x: f64, y: f64) -> (f64, f64) {
    let w = h[6] * x + h[7] * y + h[8];
    (
        (h[0] * x + h[1] * y + h[2]) / w,
        (h[3] * x + h[4] * y + h[5]) / w,
    )
}

/// A flat layer laid over the picture: mapped by to_face, moved by offset, sampled bilinearly, composited over.
fn warp(out: &mut RgbaImage, flat: &Pixmap, to_face: &[f64; 9], (dx, dy): (f32, f32)) {
    let back = invert(to_face);
    let corners = [
        (0., 0.),
        (S as f64, 0.),
        (S as f64, S as f64),
        (0., S as f64),
    ]
    .map(|(x, y)| apply(to_face, x, y));
    let (x0, x1) = corners
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), (x, _)| {
            (lo.min(*x), hi.max(*x))
        });
    let (y0, y1) = corners
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), (_, y)| {
            (lo.min(*y), hi.max(*y))
        });
    let (w, h) = (out.width() as i64, out.height() as i64);
    let x0 = ((x0 + dx as f64).floor() as i64).clamp(0, w);
    let x1 = ((x1 + dx as f64).ceil() as i64).clamp(0, w);
    let y0 = ((y0 + dy as f64).floor() as i64).clamp(0, h);
    let y1 = ((y1 + dy as f64).ceil() as i64).clamp(0, h);
    let side = flat.width() as f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let (u, v) = apply(
                &back,
                x as f64 + 0.5 - dx as f64,
                y as f64 + 0.5 - dy as f64,
            );
            let (u, v) = (u * DENSITY as f64 - 0.5, v * DENSITY as f64 - 0.5);
            if u < -1. || v < -1. || u > side || v > side {
                continue;
            }
            let src = sample(flat, u, v);
            if src[3] <= 0. {
                continue;
            }
            let dst = out.get_pixel_mut(x as u32, y as u32);
            *dst = over(src, *dst);
        }
    }
}

/// Bilinear sample of a premultiplied pixmap: premultiplied RGBA in 0..1.
fn sample(pixmap: &Pixmap, u: f64, v: f64) -> [f32; 4] {
    let (w, h) = (pixmap.width() as i64, pixmap.height() as i64);
    let (fx, fy) = (u.floor(), v.floor());
    let (tx, ty) = ((u - fx) as f32, (v - fy) as f32);
    let at = |x: i64, y: i64| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w || y >= h {
            return [0.; 4];
        }
        let p = pixmap.pixel(x as u32, y as u32).unwrap();
        [p.red(), p.green(), p.blue(), p.alpha()].map(|c| c as f32 / 255.0)
    };
    let (x, y) = (fx as i64, fy as i64);
    let (a, b, c, d) = (at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1));
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * tx;
        let bottom = c[i] + (d[i] - c[i]) * tx;
        top + (bottom - top) * ty
    })
}

/// A premultiplied source over a straight-alpha picture pixel.
fn over(src: [f32; 4], dst: Rgba<u8>) -> Rgba<u8> {
    let da = dst.0[3] as f32 / 255.0;
    let d = [0, 1, 2].map(|i| dst.0[i] as f32 / 255.0 * da);
    let a = src[3] + da * (1. - src[3]);
    if a <= 0. {
        return Rgba([0, 0, 0, 0]);
    }
    let rgb = [0, 1, 2].map(|i| {
        ((src[i] + d[i] * (1. - src[3])) / a * 255.0)
            .round()
            .clamp(0., 255.) as u8
    });
    Rgba([rgb[0], rgb[1], rgb[2], (a * 255.0).round() as u8])
}
