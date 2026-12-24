//! The page's dividers: how much of the room each pair of parts shares is dragged, and remembered.

use client_core::state::SettingsFile;
use gpui::{
    AppContext as _, Context, Div, DragMoveEvent, InteractiveElement, IntoElement, ParentElement, Render, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use super::{GitPage, Look};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    /// The pull requests over the log.
    Over,
    /// The column beside the log.
    Side,
    /// The pull requests under the branches, in the column.
    Pulls,
    /// The dock under it all.
    Dock,
}

/// How thick a divider is to the pointer.
pub const GRIP: f32 = 7.;
/// The room left for the log and the dock beside the column.
const BESIDE: f32 = 320.;
/// The narrowest the column's any use.
const COLUMN: f32 = 150.;

impl Split {
    /// Its name in the settings.
    fn key(self) -> &'static str {
        match self {
            Self::Over => "pulls_over_log",
            Self::Side => "column",
            Self::Pulls => "pulls_in_column",
            Self::Dock => "dock",
        }
    }

    /// A share as dragged, made one it can have: the dock's always there, and each of the others can be shut or have
    /// all the room.
    fn fit(self, share: f32, room: f32) -> f32 {
        match self {
            Self::Dock => share.clamp(0.2, 0.8),
            Self::Side if share * room < COLUMN / 2. => 0.,
            Self::Side => (share * room).clamp(COLUMN, (room - BESIDE).max(COLUMN)) / room,
            _ if share < 0.07 => 0.,
            _ if share > 0.93 => 1.,
            _ => share,
        }
    }
}

/// A divider being dragged.
struct Edge(Split);

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A divider: a thin line, brighter under the pointer, in a wider place to take hold of.
pub fn grip(split: Split, look: &Look) -> Stateful<Div> {
    let (upright, accent) = (split == Split::Side, look.accent);
    // (the dock's card has an edge of its own)
    let ink = if split == Split::Dock { gpui::transparent_black() } else { look.theme.border };
    let line = div().bg(ink).group_hover("git-grip", move |el| el.bg(accent));
    div()
        .id(("git-grip", split as usize))
        .group("git-grip")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .map_upright(upright)
        .child(if upright { line.w(px(1.)).h_full() } else { line.h(px(1.)).w_full() })
        .on_drag(split, |split, _, _, cx| cx.new(|_| Edge(*split)))
}

trait Upright {
    fn map_upright(self, upright: bool) -> Self;
}

impl Upright for Stateful<Div> {
    fn map_upright(self, upright: bool) -> Self {
        if upright { self.w(px(GRIP)).h_full().cursor_col_resize() } else { self.h(px(GRIP)).w_full().cursor_row_resize() }
    }
}

/// The room a divider shares out: its drag followed across it.
pub fn shared(room: Div, split: Split, cx: &mut Context<GitPage>) -> Div {
    room.on_drag_move(cx.listener(move |page, e: &DragMoveEvent<Split>, _, cx| {
        if *e.drag(cx) != split {
            return;
        }
        let (at, room) = (e.event.position, e.bounds);
        let (share, across) = match split {
            Split::Over => ((at.y - room.top()) / room.size.height, room.size.height),
            Split::Side => ((at.x - room.left()) / room.size.width, room.size.width),
            Split::Pulls | Split::Dock => ((room.bottom() - at.y) / room.size.height, room.size.height),
        };
        let share = f64::from(split.fit(share, f32::from(across)));
        page.shares.insert(split.key().to_owned(), share);
        page.dragged.insert(split.key().to_owned(), share);
        save_soon(page, cx);
        cx.notify();
    }))
}

impl GitPage {
    /// The share a divider was dragged to (None: never).
    pub(super) fn share(&self, split: Split) -> Option<f32> {
        self.shares.get(split.key()).map(|s| (*s as f32).clamp(0., 1.))
    }

    /// The shares as they were left.
    pub(super) fn read_shares(&mut self) {
        if self.settings.is_none()
            && let Ok(file) = SettingsFile::open_default()
        {
            self.shares = file.current().git_shares.unwrap_or_default();
            self.settings = Some(file);
        }
    }

    /// The column's width beside the log.
    pub(super) fn side(&self) -> f32 {
        let Some(share) = self.share(Split::Side) else { return super::branches::SIDE };
        if share <= 0. { 0. } else { Split::Side.fit(share, self.width) * self.width }
    }
}

fn save_soon(page: &mut GitPage, cx: &mut Context<GitPage>) {
    let task = cx.spawn(async move |this, cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
        let _ = this.update(cx, |page, _| {
            // (only what was dragged here: another window may have moved the others)
            let dragged = std::mem::take(&mut page.dragged);
            if let Some(Err(error)) = page.settings.as_ref().map(|file| file.update(|s| s.git_shares.get_or_insert_default().extend(dragged))) {
                eprintln!("baude: the Git page's dividers not saved: {error}");
            }
        });
    });
    page.saving = Some(task);
}

#[cfg(test)]
mod tests {
    use super::Split;

    #[test]
    fn a_divider_shuts_or_gives_all_the_room() {
        assert_eq!((Split::Over.fit(0.03, 500.), Split::Over.fit(0.4, 500.), Split::Over.fit(0.97, 500.)), (0., 0.4, 1.));
        assert_eq!((Split::Dock.fit(0., 500.), Split::Dock.fit(1., 500.)), (0.2, 0.8));
        // (the column: shut, or wide enough to read, with room beside it)
        assert_eq!(Split::Side.fit(0.05, 900.), 0.);
        assert_eq!((Split::Side.fit(0.1, 900.) * 900.).round(), 150.);
        assert_eq!((Split::Side.fit(1., 900.) * 900.).round(), 580.);
    }
}
