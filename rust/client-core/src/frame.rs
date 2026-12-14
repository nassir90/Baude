//! Read-only resource frames. Bind each query to the host's current context
//! (including server identity for Kubernetes). Never change the user's context.
use crate::{connection::Client, host_ask::call};
use baude_wire::types::{Docker, DockerReply, DockerWhat, Kube, KubeReply, KubeWhat};
use serde_json::{Value, json};

pub fn pages(docker: bool) -> &'static [&'static str] {
    if docker {
        &["containers", "images", "volumes", "networks"]
    } else {
        &["pods", "deployments", "services", "nodes"]
    }
}

fn checked(data: Value) -> Result<Value, String> {
    if let Some(msg) = data["error"].as_str() {
        return Err(msg.into());
    }
    if let Some(dep) = data["missing"]["name"].as_str() {
        return Err(format!("Install {dep} in Settings → Dependencies"));
    }
    if data["removed"] == true {
        return Err("Context no longer available".into());
    }
    if data["fault"].is_object() {
        return Err(data["fault"]["title"]
            .as_str()
            .or_else(|| data["fault"]["why"].as_str())
            .unwrap_or("Could not read resources")
            .into());
    }
    Ok(data)
}
fn context(data: &Value) -> Result<&Value, String> {
    let contexts = data["contexts"]
        .as_array()
        .ok_or("Could not load contexts")?;
    contexts
        .iter()
        .find(|c| c["current"] == true)
        .or_else(|| {
            if contexts.len() == 1 {
                contexts.first()
            } else {
                None
            }
        })
        .ok_or("Select a current context on the host".into())
}
pub async fn resources(client: Option<Client>, docker: bool, page: &str) -> Result<Value, String> {
    if !pages(docker).contains(&page) {
        return Err("Unknown resource".into());
    }
    let list = if docker {
        let d = call::<_, DockerReply>(
            client.clone(),
            &Docker {
                what: Some(DockerWhat::Contexts),
                ..Default::default()
            },
        )
        .await?;
        let data = checked(json!(d))?;
        let selected = context(&data)?;
        let name = selected["name"].as_str().ok_or("Missing context name")?;
        let result = call::<_, DockerReply>(
            client,
            &Docker {
                context: Some(name.into()),
                what: Some(DockerWhat::List),
                page: Some(page.into()),
                ..Default::default()
            },
        )
        .await?;
        json!(result)
    } else {
        let k = call::<_, KubeReply>(
            client.clone(),
            &Kube {
                what: Some(KubeWhat::Contexts),
                ..Default::default()
            },
        )
        .await?;
        let data = checked(json!(k))?;
        let selected = context(&data)?;
        let name = selected["name"].as_str().ok_or("Missing context name")?;
        let result = call::<_, KubeReply>(
            client,
            &Kube {
                context: Some(name.into()),
                server: selected["server"].as_str().map(Into::into),
                what: Some(KubeWhat::List),
                page: Some(page.into()),
                ..Default::default()
            },
        )
        .await?;
        json!(result)
    };
    checked(list)
}

#[test]
fn selects_current_context_without_guessing_between_clusters() {
    assert_eq!(
        context(&json!({"contexts":[{"name":"a"},{"name":"b","current":true}]})).unwrap()["name"],
        "b"
    );
    assert!(context(&json!({"contexts":[{"name":"a"},{"name":"b"}]})).is_err());
    assert!(checked(json!({"missing":{"name":"kubectl"}})).is_err());
}

/// Ratios for the top, bottom, left and right divider segments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cuts(pub [f64; 4]);
impl Cuts {
    pub fn pixels(self, w: i32, h: i32, g: i32) -> [i32; 4] {
        std::array::from_fn(|i| {
            let (n, min) = if i < 2 { (w - g, 240) } else { (h - g, 135) };
            let n = n.max(0);
            let min = min.min(n / 2);
            (self.0[i] * n as f64)
                .round()
                .clamp(min as f64, (n - min) as f64) as i32
        })
    }
    pub fn linked(self, i: usize) -> bool {
        let cross = (i ^ 2) & !1;
        self.0[cross] != self.0[cross + 1]
    }
    pub fn moved(mut self, i: usize, delta: f64, n: i32, narrow: bool) -> Self {
        if n <= 0 {
            return self;
        }
        let other = i ^ 1;
        let cross = (i ^ 2) & !1;
        let limit = ((if i < 2 { 240.0_f64 } else { 135.0_f64 }) / n as f64).min(0.5);
        let mut next = (self.0[i] + delta / n as f64).clamp(limit, 1. - limit);
        if (next - self.0[other]).abs() * n as f64 <= 5. {
            next = self.0[other];
        }
        if self.linked(i) {
            if narrow && next != self.0[i] {
                // Shift re-joins the perpendicular seam at the nearest endpoint
                // so the indicated segment can slide without overlapping a tile.
                self.0[cross + 1 - (i % 2)] = self.0[cross + i % 2];
            } else {
                self.0[other] = next;
            }
        }
        self.0[i] = next;
        self
    }
    pub fn rect(self, i: usize, w: i32, h: i32, g: i32) -> [i32; 4] {
        let [a, b, c, d] = self.pixels(w, h, g);
        let (x, y, width, height) = match i {
            0 => (0, 0, a, c),
            1 => (a + g, 0, w - a - g, d),
            2 => (0, c + g, b, h - c - g),
            3 => (b + g, d + g, w - b - g, h - d - g),
            4 => (a, 0, g, c.min(d) + g / 2),
            5 => (b, c.max(d) + g / 2, g, h - c.max(d) - g / 2),
            6 => (0, c, a.min(b) + g / 2, g),
            _ => (a.max(b) + g / 2, d, w - a.max(b) - g / 2, g),
        };
        // At a T junction the continuous edge owns the strip between the two stems.
        let (x, y, width, height) = match i {
            4 if c != d => (a, 0, g, (c + d + g) / 2),
            5 if c != d => (b, (c + d + g) / 2, g, h - (c + d + g) / 2),
            6 if a != b => (0, c, (a + b + g) / 2, g),
            7 if a != b => ((a + b + g) / 2, d, w - (a + b + g) / 2, g),
            _ => (x, y, width, height),
        };
        [x, y, width.max(1), height.max(1)]
    }
}
#[cfg(test)]
mod cuts_tests {
    use super::*;
    #[test]
    fn local_then_joined_then_shift() {
        let initial = Cuts([0.5; 4]);
        for i in 0..4 {
            let local = initial.moved(i, 100., 1000, false);
            assert_eq!(local.0[i ^ 1], 0.5);
            let cross = i ^ 2;
            let joined = local.moved(cross, 70., 1000, false);
            assert_eq!(joined.0[cross], joined.0[cross ^ 1]);
            let narrow = local.moved(cross, 70., 1000, true);
            assert_eq!(narrow.0[cross ^ 1], 0.5);
            assert_eq!(narrow.0[i], narrow.0[i ^ 1]);
            assert_eq!(local.moved(i, -98., 1000, false), initial);
        }
    }
}

/// Capture our own native window, including WebKit's independently composited page.
#[cfg(target_os = "macos")]
pub fn snapshot_window(win: &objc2_app_kit::NSWindow, path: &std::path::Path) -> Option<()> {
    use objc2::msg_send;
    use objc2_foundation::{NSRect, NSString, NSURL};
    use std::{ffi::c_void, ptr::NonNull};
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        static CGRectNull: NSRect;
        fn CGWindowListCreateImage(
            rect: NSRect,
            options: u32,
            id: u32,
            image_options: u32,
        ) -> *mut c_void;
        fn CGImageRelease(image: *mut c_void);
    }

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageDestinationCreateWithURL(
            url: *const NSURL,
            uti: *const NSString,
            count: usize,
            opts: *const c_void,
        ) -> *mut c_void;
        fn CGImageDestinationAddImage(dest: *mut c_void, image: *mut c_void, opts: *const c_void);
        fn CGImageDestinationFinalize(dest: *mut c_void) -> u8;
        fn CFRelease(obj: *mut c_void);
    }
    unsafe {
        let id: isize = msg_send![win, windowNumber];
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let image = NonNull::new(CGWindowListCreateImage(CGRectNull, 8, id as u32, 1))?;
        let dest = CGImageDestinationCreateWithURL(&*url, &*NSString::from_str("public.png"), 1, std::ptr::null());
        if dest.is_null() {
            CGImageRelease(image.as_ptr());
            return None;
        }
        CGImageDestinationAddImage(dest, image.as_ptr(), std::ptr::null());
        CGImageRelease(image.as_ptr());
        let ok = CGImageDestinationFinalize(dest);
        CFRelease(dest);
        (ok != 0).then_some(())
    }
}

/// A window's panes in a 2×2 grid (GPUI's quad: each pane's cell, 0 top left, 1 top right, 2 bottom left, 3 bottom
/// right, None closed): the moves a split, a swap and a snap make, shared so each head lays panes out the same.
pub mod grid {
    /// left, right, above or below.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Side {
        Left,
        Right,
        Above,
        Below,
    }

    impl Side {
        pub fn parse(side: &str) -> Option<Self> {
            match side {
                "left" => Some(Side::Left),
                "right" => Some(Side::Right),
                "above" | "top" => Some(Side::Above),
                "below" | "bottom" => Some(Side::Below),
                _ => None,
            }
        }
    }

    fn taken(cells: &[Option<usize>], c: usize) -> bool {
        cells.iter().any(|x| *x == Some(c))
    }

    fn shift(cells: &mut [Option<usize>], moves: [(usize, usize); 2]) {
        for x in cells.iter_mut() {
            if let Some(c) = *x
                && let Some((_, to)) = moves.iter().find(|(from, _)| *from == c)
            {
                *x = Some(*to);
            }
        }
    }

    /// The cell beside the one at at, on side (the other column or row moved over to make room at the window's edge,
    /// if it's free): cells as they'd be, and the cell. None: no room there.
    pub fn beside(cells: &[Option<usize>], at: usize, side: Side) -> Option<(Vec<Option<usize>>, usize)> {
        let mut cells = cells.to_vec();
        let (row, col) = (at / 2, at % 2);
        let target = match side {
            Side::Left if col == 1 => at - 1,
            Side::Left if !taken(&cells, 1) && !taken(&cells, 3) => {
                shift(&mut cells, [(0, 1), (2, 3)]);
                at
            }
            Side::Right if col == 0 => at + 1,
            Side::Right if !taken(&cells, 0) && !taken(&cells, 2) => {
                shift(&mut cells, [(1, 0), (3, 2)]);
                at
            }
            Side::Above if row == 1 => at - 2,
            Side::Above if !taken(&cells, 2) && !taken(&cells, 3) => {
                shift(&mut cells, [(0, 2), (1, 3)]);
                at
            }
            Side::Below if row == 0 => at + 2,
            Side::Below if !taken(&cells, 0) && !taken(&cells, 1) => {
                shift(&mut cells, [(2, 0), (3, 1)]);
                at
            }
            _ => return None,
        };
        Some((cells, target))
    }

    /// Panes a and b (indexes into cells) trade places.
    pub fn swap(cells: &mut [Option<usize>], a: usize, b: usize) {
        if a < cells.len() && b < cells.len() {
            cells.swap(a, b);
        }
    }

    /// Pane p moved to side of pane t (a snap): its cell let go, then it's put beside t; a pane already there trades
    /// places with it (to where p was). Err: no room there.
    pub fn move_beside(cells: &mut [Option<usize>], p: usize, t: usize, side: Side) -> Result<(), String> {
        if p == t {
            return Ok(());
        }
        let (Some(from), Some(_)) = (cells.get(p).copied().flatten(), cells.get(t).copied().flatten()) else {
            return Err("Both panes must be open".into());
        };
        let mut without = cells.to_vec();
        without[p] = None;
        let at = without[t].ok_or("The target pane isn't open")?;
        let (mut moved, target) = beside(&without, at, side).ok_or("No room there")?;
        // (one already there: to where the moved one was, if that's free now)
        if let Some(other) = moved.iter().position(|c| *c == Some(target)) {
            if taken(&moved, from) {
                return Err("No room there".into());
            }
            moved[other] = Some(from);
        }
        moved[p] = Some(target);
        cells.copy_from_slice(&moved);
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_pane_moves_beside_another_and_swaps() {
            // (the chat left, a terminal right)
            let mut cells = vec![Some(0), None, Some(1), None];
            swap(&mut cells, 0, 2);
            assert_eq!(cells, vec![Some(1), None, Some(0), None]);
            // (the terminal (pane 2, at 0) under the chat (pane 0, at 1))
            move_beside(&mut cells, 2, 0, Side::Below).unwrap();
            assert_eq!(cells[0], Some(1));
            assert_eq!(cells[2], Some(3));
        }

        #[test]
        fn no_room_is_said() {
            let mut cells = vec![Some(0), Some(1), Some(2), Some(3)];
            assert!(move_beside(&mut cells, 3, 0, Side::Left).is_err());
            assert!(beside(&[Some(0), Some(1), None, None], 0, Side::Left).is_none());
        }
    }
}
