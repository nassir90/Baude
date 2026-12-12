//! Real input on an X display (emissiongtk.XTest): Emission's own, under xvfb-run, never someone's desktop. The
//! pointer moved, buttons and keys pressed through libXtst, as the X server would have them from a mouse and keyboard.

use std::{cell::OnceCell, ffi::CString, os::raw::c_int};

use x11_dl::{xlib, xtest};

pub struct XTest {
    x: xlib::Xlib,
    t: xtest::Xf86vmode,
    d: *mut xlib::Display,
    root: xlib::Window,
}

thread_local! {
    static MADE: OnceCell<Option<&'static XTest>> = const { OnceCell::new() };
}

impl XTest {
    /// Emission's own X display's (EMISSION_VIRTUAL_DISPLAY set by with_display), or None.
    pub fn get() -> Option<&'static XTest> {
        MADE.with(|m| {
            *m.get_or_init(|| {
                if std::env::var_os("EMISSION_VIRTUAL_DISPLAY").is_none() {
                    return None;
                }
                let x = xlib::Xlib::open().ok()?;
                let t = xtest::Xf86vmode::open().ok()?;
                let d = unsafe { (x.XOpenDisplay)(std::ptr::null()) };
                if d.is_null() {
                    return None;
                }
                let root = unsafe { (x.XDefaultRootWindow)(d) };
                Some(&*Box::leak(Box::new(XTest { x, t, d, root })))
            })
        })
    }

    fn flush(&self) {
        unsafe { (self.x.XFlush)(self.d) };
    }

    pub fn origin(&self, xid: u64) -> (i32, i32) {
        let (mut x, mut y, mut child) = (0, 0, 0);
        unsafe {
            (self.x.XTranslateCoordinates)(
                self.d,
                xid as xlib::Window,
                self.root,
                0,
                0,
                &mut x,
                &mut y,
                &mut child,
            )
        };
        (x, y)
    }

    pub fn motion(&self, x: i32, y: i32) {
        unsafe { (self.t.XTestFakeMotionEvent)(self.d, -1, x, y, 0) };
        self.flush();
    }

    pub fn button_state(&self, n: u32, down: bool) {
        unsafe { (self.t.XTestFakeButtonEvent)(self.d, n, c_int::from(down), 0) };
        self.flush();
    }

    pub fn button(&self, n: u32) {
        self.button_state(n, true);
        self.button_state(n, false);
    }

    fn sym(name: &str) -> u64 {
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let code = c as u64;
            return if code < 0x100 {
                code
            } else {
                0x0100_0000 + code
            };
        }
        let Ok(name) = CString::new(name) else {
            return 0;
        };
        unsafe { (xlib::Xlib::open().expect("xlib").XStringToKeysym)(name.as_ptr()) }
    }

    fn code(&self, name: &str) -> Result<u8, String> {
        let sym = Self::sym(name);
        let code = if sym == 0 {
            0
        } else {
            unsafe { (self.x.XKeysymToKeycode)(self.d, sym) }
        };
        if code == 0 {
            Err(format!("no key {name:?} here"))
        } else {
            Ok(code)
        }
    }

    /// Whether ch's key needs Shift for it (its keycode's first keysym another); None: no key makes it here.
    pub fn shifted(&self, ch: char) -> Option<bool> {
        let code = self.code(&ch.to_string()).ok()?;
        #[allow(deprecated)]
        let first = unsafe { (self.x.XKeycodeToKeysym)(self.d, code, 0) };
        Some(first != Self::sym(&ch.to_string()))
    }

    pub fn key(&self, name: &str) -> Result<(), String> {
        let code = u32::from(self.code(name)?);
        unsafe {
            (self.t.XTestFakeKeyEvent)(self.d, code, 1, 0);
            (self.t.XTestFakeKeyEvent)(self.d, code, 0, 0);
        }
        self.flush();
        Ok(())
    }

    /// mods (shift, ctrl, alt, cmd: Control here) held till what's returned is dropped.
    pub fn hold(&self, mods: &[String]) -> Held<'_> {
        let codes: Vec<u32> = mods
            .iter()
            .filter_map(|m| match m.as_str() {
                "shift" => Some("Shift_L"),
                "ctrl" | "cmd" => Some("Control_L"),
                "alt" => Some("Alt_L"),
                _ => None,
            })
            .filter_map(|k| self.code(k).ok().map(u32::from))
            .collect();
        for c in &codes {
            unsafe { (self.t.XTestFakeKeyEvent)(self.d, *c, 1, 0) };
        }
        self.flush();
        Held { xt: self, codes }
    }
}

pub struct Held<'a> {
    xt: &'a XTest,
    codes: Vec<u32>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        for c in self.codes.iter().rev() {
            unsafe { (self.xt.t.XTestFakeKeyEvent)(self.xt.d, *c, 0, 0) };
        }
        self.xt.flush();
    }
}
