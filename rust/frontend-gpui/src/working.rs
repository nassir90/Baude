//! A theme's own mark for something at work (its skin's "working"): its picture, turning and breathing as the skin says,
//! in the place of the spinner and the working dots. Drawn once into the frames of one turn, stepped through by the clock.

use std::{cell::OnceCell, collections::HashSet, f32::consts::TAU, sync::Arc, time::Duration};

use baude_theme::Working;
use gpui::{AnyElement, App, EntityId, Global, IntoElement, ParentElement, RenderImage, RenderOnce, Styled, StyledImage as _, Window, div, img, px};
use gpui_kit::{ActiveTheme as _, Sizable as _};
use image::{Rgba, RgbaImage};

/// How often it's drawn anew: each time the window's laid out again, so no oftener than it looks smooth at its size.
const STEP: Duration = Duration::from_millis(66);
/// A frame's side in the picture's own pixels: a mark 16 px wide on a 2x screen, and a little over.
const SIDE: u32 = 40;
/// Frames in one turn, at most.
const MOST: usize = 90;

struct Mark {
    look: Working,
    frames: OnceCell<Vec<Arc<RenderImage>>>,
}

/// The theme's mark, and the views to be drawn again at the next step.
#[derive(Default)]
struct Marks {
    mark: Option<Mark>,
    waiting: HashSet<EntityId>,
}

impl Global for Marks {}

/// The theme's mark from now on (none: the spinner and the dots).
pub fn take(look: Option<Working>, cx: &mut App) {
    let new = look.map(|look| Mark { look, frames: OnceCell::new() });
    let old = std::mem::replace(&mut cx.default_global::<Marks>().mark, new);
    for frame in old.into_iter().flat_map(|m| m.frames.into_inner().unwrap_or_default()) {
        cx.drop_image(frame, None);
    }
}

/// Something running, small: the theme's mark, else the spinner.
pub fn spinner(cx: &App) -> AnyElement {
    mark(16., cx).unwrap_or_else(|| gpui_kit::spinner::Spinner::new().small().color(cx.theme().muted_foreground).into_any_element())
}

/// The theme's mark this wide; None where it has none.
pub fn mark(size: f32, cx: &App) -> Option<AnyElement> {
    cx.try_global::<Marks>()?.mark.as_ref()?.frames()?;
    Some(Turning { size }.into_any_element())
}

#[derive(IntoElement)]
struct Turning {
    size: f32,
}

impl RenderOnce for Turning {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let still = cx.reduce_motion();
        let frame = cx.try_global::<Marks>().and_then(|m| m.mark.as_ref()).and_then(|mark| {
            let frames = mark.frames()?;
            let since = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
            frames.get(if still { 0 } else { frame_at(since, mark.look.period, frames.len()) }).cloned()
        });
        if !still && frame.is_some() {
            let view = window.current_view();
            // (one step waited for a view, however many marks are in it; none once it's drawn without one)
            if cx.default_global::<Marks>().waiting.insert(view) {
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(STEP).await;
                    cx.update(|cx| {
                        cx.default_global::<Marks>().waiting.remove(&view);
                        cx.notify(view);
                    });
                })
                .detach();
            }
        }
        div().flex_none().size(px(self.size)).children(frame.map(|f| img(f).size_full().object_fit(gpui::ObjectFit::Contain)))
    }
}

/// Which of a turn's frames is shown this long after the start.
fn frame_at(since: Duration, period: f32, frames: usize) -> usize {
    let phase = (since.as_secs_f64() / f64::from(period)).fract();
    ((phase * frames as f64) as usize).min(frames.saturating_sub(1))
}

impl Mark {
    /// One turn's frames, made as they're first asked for; None: a picture that can't be read.
    fn frames(&self) -> Option<&[Arc<RenderImage>]> {
        let frames = self.frames.get_or_init(|| turn(&self.look).into_iter().map(crate::scene::render_image).collect());
        (!frames.is_empty()).then_some(frames)
    }
}

/// The picture at each step of one turn: turned, and at the turn's middle smaller and fainter, as the skin says.
fn turn(look: &Working) -> Vec<RgbaImage> {
    let Ok(picture) = image::load_from_memory(&look.picture) else {
        eprintln!("baude: the theme's working picture can't be read");
        return Vec::new();
    };
    let picture = picture.resize(SIDE * 2, SIDE * 2, image::imageops::FilterType::Triangle).to_rgba8();
    let count = ((look.period / STEP.as_secs_f32()).round() as usize).clamp(1, MOST);
    (0..count)
        .map(|i| {
            let phase = i as f32 / count as f32;
            let breath = if look.pulses { (1. - (TAU * phase).cos()) / 2. } else { 0. };
            posed(&picture, if look.spins { TAU * phase } else { 0. }, 1. - 0.12 * breath, 1. - 0.45 * breath)
        })
        .collect()
}

/// The picture turned by angle about its middle, at this scale and opacity, SIDE px square.
fn posed(picture: &RgbaImage, angle: f32, scale: f32, opacity: f32) -> RgbaImage {
    let (w, h) = (picture.width() as f32, picture.height() as f32);
    let (sin, cos) = angle.sin_cos();
    let step = w.max(h) / SIDE as f32 / scale;
    // (its colours weighed by their alpha, so its see-through edge doesn't darken it)
    let at = |x: f32, y: f32| -> [f32; 4] {
        let (x, y) = (x - 0.5, y - 0.5);
        let mut sum = [0.; 4];
        for (dx, dy) in [(0., 0.), (1., 0.), (0., 1.), (1., 1.)] {
            let (px, py) = (x.floor() + dx, y.floor() + dy);
            if px < 0. || py < 0. || px >= w || py >= h {
                continue;
            }
            let weight = (1. - (x - px).abs()) * (1. - (y - py).abs());
            let [r, g, b, a] = picture.get_pixel(px as u32, py as u32).0.map(f32::from);
            for (sum, v) in sum.iter_mut().zip([r * a, g * a, b * a, a]) {
                *sum += v * weight;
            }
        }
        sum
    };
    RgbaImage::from_fn(SIDE, SIDE, |x, y| {
        let mut sum = [0.; 4];
        for (ox, oy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            let (dx, dy) = ((x as f32 + ox - SIDE as f32 / 2.) * step, (y as f32 + oy - SIDE as f32 / 2.) * step);
            let here = at(w / 2. + dx * cos + dy * sin, h / 2. - dx * sin + dy * cos);
            for (sum, v) in sum.iter_mut().zip(here) {
                *sum += v;
            }
        }
        let [r, g, b, a] = sum;
        if a <= 0. { Rgba([0; 4]) } else { Rgba([(r / a).round() as u8, (g / a).round() as u8, (b / a).round() as u8, (a / 4. * opacity).round() as u8]) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture red at its top half, see-through at its foot.
    fn look(spins: bool, pulses: bool) -> Working {
        let half = RgbaImage::from_fn(80, 80, |_, y| if y < 40 { Rgba([200, 0, 0, 255]) } else { Rgba([0; 4]) });
        let mut png = std::io::Cursor::new(Vec::new());
        half.write_to(&mut png, image::ImageFormat::Png).unwrap();
        Working { picture: png.into_inner(), spins, pulses, period: 0.066 * 4. }
    }

    #[test]
    fn a_turn_goes_clockwise_and_breathes() {
        let frames = turn(&look(true, false));
        assert_eq!(frames.len(), 4);
        let red = |i: usize, x: u32, y: u32| frames[i].get_pixel(x, y).0 == [200, 0, 0, 255];
        // (its top, a quarter on its right, then its foot)
        assert!(red(0, 20, 10) && !red(0, 20, 30));
        assert!(red(1, 30, 20) && !red(1, 10, 20));
        assert!(red(2, 20, 30) && !red(2, 20, 10));
        let frames = turn(&look(false, true));
        assert_eq!((frames[0].get_pixel(20, 10).0[3], frames[2].get_pixel(20, 10).0[3]), (255, 140));
        assert_eq!(frames[2].get_pixel(20, 10).0[..3], [200, 0, 0], "fainter, not darker");
    }

    #[test]
    fn its_frame_goes_by_the_clock() {
        let at = |ms| frame_at(Duration::from_millis(ms), 2., 40);
        assert_eq!([at(0), at(49), at(50), at(1999), at(2000)], [0, 0, 1, 39, 0]);
    }

    #[test]
    fn a_picture_that_cant_be_read_is_no_mark() {
        assert!(turn(&Working { picture: b"no".to_vec(), spins: true, pulses: true, period: 2.4 }).is_empty());
    }
}
