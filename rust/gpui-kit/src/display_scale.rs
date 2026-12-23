//! All windows on the GPUI thread follow the same desktop preferences.
//! Keep glyph sizes separate from hit areas and fixed layout dimensions.

use gpui::{Pixels, px};

thread_local! {
    static SCALE: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((1., 1.)) };
}

pub fn set_display_scale(text: f32, icons: f32) {
    SCALE.set((text, icons));
}

pub fn icon_pixels(base: f32) -> Pixels {
    px((base * SCALE.get().1).round())
}

pub fn scaled_code_size(base: Pixels) -> Pixels {
    base * SCALE.get().0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_icon_sizes_follow_independent_scales_without_compounding() {
        for _ in 0..2 {
            set_display_scale(1.25, 2.);
            assert_eq!(icon_pixels(16.), px(32.));
            assert_eq!(icon_pixels(32.), px(64.));
            assert_eq!(scaled_code_size(px(12.)), px(15.));
        }
        set_display_scale(1., 1.);
        assert_eq!(scaled_code_size(px(12.)), px(12.));
        assert_eq!(icon_pixels(16.), px(16.));
    }
}
