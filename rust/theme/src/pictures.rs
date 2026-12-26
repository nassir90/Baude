//! The small pictures a skin puts on cards, drawn once at 2× into a folder: the postcard's postmarked stamp, the
//! perforated rule, and a Bot card's bow, bauble, holly and star in gold and in the stamp's red.

use std::path::Path;

use image::RgbaImage;
use resvg::tiny_skia::{
    self, Color as SkColor, FillRule, GradientStop, Paint, PathBuilder, Pixmap, Point,
    RadialGradient, Shader, SpreadMode, Stroke, Transform,
};

use crate::{Color, Skin, skinfile::Paper};

type Rgba = [f32; 4];

fn or(given: Option<Color>, or: Rgba) -> Rgba {
    given.map_or(or, |c| c.0.map(|v| f32::from(v) / 255.0))
}

fn paint(c: Rgba) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(
        SkColor::from_rgba(
            c[0].clamp(0., 1.),
            c[1].clamp(0., 1.),
            c[2].clamp(0., 1.),
            c[3].clamp(0., 1.),
        )
        .unwrap(),
    );
    p.anti_alias = true;
    p
}

struct Canvas {
    pixmap: Pixmap,
    base: Transform,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        Self {
            pixmap: Pixmap::new(w * 2, h * 2).unwrap(),
            base: Transform::from_scale(2.0, 2.0),
        }
    }

    fn fill(&mut self, path: Option<tiny_skia::Path>, c: Rgba) {
        self.fill_with(path, c, Transform::identity());
    }

    fn fill_with(&mut self, path: Option<tiny_skia::Path>, c: Rgba, t: Transform) {
        if let Some(path) = path {
            let t = self.base.pre_concat(t);
            self.pixmap
                .fill_path(&path, &paint(c), FillRule::Winding, t, None);
        }
    }

    fn stroke(&mut self, path: Option<tiny_skia::Path>, c: Rgba, width: f32) {
        if let Some(path) = path {
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pixmap
                .stroke_path(&path, &paint(c), &stroke, self.base, None);
        }
    }

    fn save(self, path: &Path) -> std::io::Result<()> {
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        let data: Vec<u8> = self
            .pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        let image = RgbaImage::from_raw(w, h, data).unwrap();
        let tmp = path.with_extension("new");
        image
            .save_with_format(&tmp, image::ImageFormat::Png)
            .map_err(std::io::Error::other)?;
        std::fs::rename(tmp, path)
    }
}

fn circle(cx: f32, cy: f32, r: f32) -> Option<tiny_skia::Path> {
    PathBuilder::from_circle(cx, cy, r)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Option<tiny_skia::Path> {
    tiny_skia::Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect)
}

fn star(cx: f32, cy: f32, r: f32) -> Option<tiny_skia::Path> {
    let mut b = PathBuilder::new();
    for i in 0..10 {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let rr = if i % 2 == 0 { r } else { r * 0.42 };
        let (x, y) = (cx + a.cos() * rr, cy + a.sin() * rr);
        if i == 0 {
            b.move_to(x, y)
        } else {
            b.line_to(x, y)
        }
    }
    b.close();
    b.finish()
}

/// The colours a skin's pictures are drawn in.
#[derive(Debug)]
pub struct Inks {
    stamp: Rgba,
    stamp_ink: Rgba,
    paper: Rgba,
    postmark: Rgba,
    divider: Rgba,
    gold: Rgba,
}

impl Inks {
    pub fn of(skin: &Skin) -> Self {
        let of = |ink: fn(&Paper) -> Option<Color>| skin.postcard.as_ref().and_then(ink);
        Self {
            stamp: or(of(|p| p.stamp), [0.78, 0.15, 0.11, 1.0]),
            stamp_ink: or(of(|p| p.stamp_ink), [1.0, 0.91, 0.69, 1.0]),
            paper: or(of(|p| p.paper), [0.96, 0.93, 0.86, 1.0]),
            postmark: or(of(|p| p.postmark), [0.16, 0.16, 0.63, 0.4]),
            divider: or(of(|p| p.divider), [0.24, 0.12, 0.35, 0.28]),
            gold: or(skin.gold, [1.0, 0.83, 0.42, 1.0]),
        }
    }
}

/// Every picture drawn into dir, those not drawn yet.
pub fn draw(inks: &Inks, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let Inks { stamp, stamp_ink: ink, paper, postmark, divider, gold } = *inks;

    let make = |name: &str, w: u32, h: u32, draw: &dyn Fn(&mut Canvas)| -> std::io::Result<()> {
        let path = dir.join(format!("{name}.png"));
        if path.is_file() {
            return Ok(());
        }
        let mut canvas = Canvas::new(w, h);
        draw(&mut canvas);
        canvas.save(&path)
    };

    make("stamp-postmarked", 34, 34, &|c| {
        let (x, y, sw, sh) = (6.0f32, 4.0f32, 22.0f32, 26.0f32);
        c.fill(rect(x - 3., y - 3., sw + 6., sh + 6.), [1., 1., 1., 0.92]);
        c.fill(rect(x, y, sw, sh), stamp);
        let (step, hole) = (4.5f32, 1.5f32);
        let mut t = x - 3. + step / 2.;
        while t < x + sw + 3. {
            for yy in [y - 3., y + sh + 3.] {
                c.fill(circle(t, yy, hole), paper);
            }
            t += step;
        }
        let mut t = y - 3. + step / 2.;
        while t < y + sh + 3. {
            for xx in [x - 3., x + sw + 3.] {
                c.fill(circle(xx, t, hole), paper);
            }
            t += step;
        }
        c.fill(star(x + sw / 2., y + sh / 2., sw * 0.26), ink);
        let (cx, cy, r) = (x - 1., y + sh * 0.72, 10.0);
        c.stroke(circle(cx, cy, r), postmark, 1.4);
        c.stroke(circle(cx, cy, r * 0.72), postmark, 0.9);
    })?;
    make("perforation", 2, 6, &|c| c.fill(rect(0., 0., 1.2, 3.), divider))?;

    for (tone, a) in [("gold", gold), ("red", stamp)] {
        let dk = [a[0] * 0.7, a[1] * 0.7, a[2] * 0.7, 1.0];
        let solid = [a[0], a[1], a[2], 1.0];
        make(&format!("bow-{tone}"), 38, 26, &|c| {
            for side in [-1.0f32, 1.0] {
                let mut b = PathBuilder::new();
                b.move_to(19., 9.);
                b.cubic_to(19. + side * 6., 0., 19. + side * 17., 1., 19. + side * 15., 9.);
                b.cubic_to(19. + side * 14., 15., 19. + side * 6., 14., 19., 9.);
                let path = b.finish();
                c.fill(path.clone(), solid);
                c.stroke(path, dk, 0.8);
                let mut b = PathBuilder::new();
                b.move_to(19., 10.);
                b.line_to(19. + side * 7., 25.);
                b.line_to(19. + side * 3., 23.);
                b.line_to(19. + side * 1., 25.);
                b.close();
                c.fill(b.finish(), solid);
            }
            c.fill(circle(19., 9.5, 3.2), dk);
        })?;
        make(&format!("bauble-{tone}"), 18, 32, &|c| {
            let cap = [gold[0], gold[1], gold[2], 0.9];
            let mut b = PathBuilder::new();
            b.move_to(9., 0.);
            b.line_to(9., 10.);
            c.stroke(b.finish(), cap, 0.8);
            c.fill(rect(6.5, 9., 5., 3.5), cap);
            let light = SkColor::from_rgba(
                (a[0] + 0.45).min(1.),
                (a[1] + 0.45).min(1.),
                (a[2] + 0.45).min(1.),
                1.,
            )
            .unwrap();
            let dark = SkColor::from_rgba(a[0] * 0.6, a[1] * 0.6, a[2] * 0.6, 1.).unwrap();
            let shader = RadialGradient::new(
                Point::from_xy(6.5, 17.),
                Point::from_xy(9., 21.),
                9.,
                vec![GradientStop::new(0., light), GradientStop::new(1., dark)],
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or(Shader::SolidColor(dark));
            let p = Paint {
                shader,
                anti_alias: true,
                ..Paint::default()
            };
            if let Some(path) = circle(9., 21.5, 8.) {
                c.pixmap
                    .fill_path(&path, &p, FillRule::Winding, c.base, None);
            }
        })?;
        make(&format!("holly-{tone}"), 24, 20, &|c| {
            for (cx, cy, turn) in [(8.0f32, 9.0f32, -0.5f32), (16., 9., 0.5)] {
                let mut b = PathBuilder::new();
                b.move_to(-7., 0.);
                for k in 0..4 {
                    let k = k as f32 * 3.5;
                    b.cubic_to(-6. + k, -4., -4.5 + k, -1.5, -3.5 + k, -3.);
                }
                for k in 0..4 {
                    let k = k as f32 * 3.5;
                    b.cubic_to(6. - k, 4., 4.5 - k, 1.5, 3.5 - k, 3.);
                }
                b.close();
                let t = Transform::from_translate(cx, cy).pre_rotate(turn.to_degrees());
                c.fill_with(b.finish(), [0.12, 0.42, 0.22, 1.], t);
            }
            for (bx, by) in [(10.5f32, 13.0f32), (13.5, 13.), (12., 15.5)] {
                c.fill(circle(bx, by, 2.4), solid);
                c.fill(circle(bx - 0.8, by - 0.8, 0.7), [1., 1., 1., 0.6]);
            }
        })?;
        make(&format!("star-{tone}"), 20, 20, &|c| {
            c.fill(star(10., 10.5, 9.5), solid);
            c.fill(star(9., 9., 3.), [1., 1., 1., 0.35]);
        })?;
    }
    Ok(())
}
