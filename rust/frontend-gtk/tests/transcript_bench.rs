//! Main-thread GTK4 benchmark & regression test comparing the previous eager `gtk::Box`
//! transcript rendering against the new virtualised `gtk::ListView` (`TranscriptView`).
//!
//! Runs with `harness = false` so `gtk::init()` executes on the OS main thread (required on macOS).
//! Set `BAUDE_BENCH_TRANSCRIPT=/path/to/session.jsonl` to benchmark a real live chat file.

use std::{
    cell::Cell,
    io::Write as _,
    process::Command,
    sync::Arc,
    time::Instant,
};

use client_core::{history::ChatHistory, state::Transcript};
use frontend_gtk::chat::{self, TranscriptView};
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

fn count_widgets(root: &gtk::Widget) -> usize {
    let mut count = 1;
    let mut child = root.first_child();
    while let Some(c) = child {
        count += count_widgets(&c);
        child = c.next_sibling();
    }
    count
}

fn rss_kb() -> u64 {
    let pid = std::process::id().to_string();
    Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

fn pump_main_loop(iters: usize) {
    let ctx = glib::MainContext::default();
    for _ in 0..iters {
        if !ctx.iteration(false) {
            break;
        }
    }
}

fn make_long_jsonl(turns: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(turns * 2048);
    for i in 0..turns {
        let _ = writeln!(
            out,
            r#"{{"type":"user","uuid":"u-{i}","message":{{"content":"Turn {i}: please inspect module `src/service_{i}.rs` and explain the retry behaviour."}}}}"#
        );
        let _ = writeln!(
            out,
            r#"{{"type":"assistant","uuid":"a-{i}","message":{{"content":[{{"type":"thinking","thinking":"Checking retry logic for turn {i} across `client-core` and `frontend-gtk`."}},{{"type":"tool_use","id":"tool-{i}","name":"Bash","input":{{"command":"rg -n retry rust/client-core/src/","description":"Search retry handling"}}}}]}}}}"#
        );
        let _ = writeln!(
            out,
            r#"{{"type":"user","uuid":"tr-{i}","message":{{"content":[{{"type":"tool_result","tool_use_id":"tool-{i}","content":"rust/client-core/src/connection.rs:59: /// Delays for reconnecting after failure.\nrust/client-core/src/hosts.rs:23: const MESH_RETRY: Duration = Duration::from_secs(5);\nline 3 of output for turn {i}\nline 4 of output for turn {i}"}}]}}}}"#
        );
        let _ = writeln!(
            out,
            r####"{{"type":"assistant","uuid":"r-{i}","message":{{"content":[{{"type":"text","text":"### Findings for turn {i}\n\n- Checked `connection.rs` backoff loop.\n- Verified `hosts.rs` retry interval.\n\n```rust\nfn retry_delay(step: u32) -> u64 {{\n    (1u64 << step.min(5)) * 100\n}}\n```\n\nSummary paragraph for turn {i} with inline `code_snippet_{i}` and details."}}]}}}}"####
        );
    }
    out
}

fn main() {
    if gtk::init().is_err() {
        eprintln!("transcript_bench: no display available, skipping");
        return;
    }
    let mode = std::env::var("BAUDE_BENCH_MODE").unwrap_or_else(|_| "both".into());
    let bytes = std::env::var("BAUDE_BENCH_TRANSCRIPT")
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .unwrap_or_else(|| make_long_jsonl(250));
    let raw_kb = bytes.len() / 1024;
    let mut raw = Transcript::default();
    let size = bytes.len() as u64;
    raw.seed_bytes(0, size, bytes);

    let t_parse = Instant::now();
    let hist = ChatHistory::read(&raw);
    let parse_ms = t_parse.elapsed().as_secs_f64() * 1000.0;
    let block_count = hist.blocks.len();
    assert!(block_count > 0, "transcript produced no blocks");

    let mut eager_widgets = 0usize;
    if mode == "both" || mode == "eager" {
        let rss_before = rss_kb();
        let eager_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&eager_box)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let win = gtk::Window::builder()
            .default_width(900)
            .default_height(700)
            .child(&scroller)
            .build();
        gtk::prelude::WidgetExt::realize(&win);
        let t_eager = Instant::now();
        for block in &hist.blocks {
            let text = chat::linked(block);
            eager_box.append(&chat::render_linked(block, text.as_deref()));
        }
        let build_ms = t_eager.elapsed().as_secs_f64() * 1000.0;
        let _ = eager_box.measure(gtk::Orientation::Vertical, 860);
        pump_main_loop(32);
        let draw_ms = t_eager.elapsed().as_secs_f64() * 1000.0;
        eager_widgets = count_widgets(eager_box.upcast_ref());
        let rss_after = rss_kb();
        println!(
            "EAGER  ({raw_kb} KiB, {block_count} blocks): parse={parse_ms:.1} ms (on main thread), build={build_ms:.1} ms, build+measure={draw_ms:.1} ms, main_thread_total={:.1} ms, widgets={eager_widgets}, rss={} -> {} KiB (+{} KiB)",
            parse_ms + draw_ms,
            rss_before,
            rss_after,
            rss_after.saturating_sub(rss_before),
        );
        win.destroy();
        pump_main_loop(64);
    }

    if mode == "both" || mode == "listview" {
        let arc_blocks: Vec<Arc<_>> = hist.blocks.into_iter().map(Arc::new).collect();
        let rss_before = rss_kb();
        let view = TranscriptView::new();
        let scroller = gtk::ScrolledWindow::builder()
            .child(&view.list)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        view.attach_scroller(&scroller);
        let win = gtk::Window::builder()
            .default_width(900)
            .default_height(700)
            .child(&scroller)
            .build();
        gtk::prelude::WidgetExt::realize(&win);
        let stick = Cell::new(true);

        let t_lv = Instant::now();
        view.sync(&arc_blocks, true, &stick, &scroller);
        let sync_ms = t_lv.elapsed().as_secs_f64() * 1000.0;
        let _ = view.list.measure(gtk::Orientation::Vertical, 860);
        pump_main_loop(32);
        let draw_ms = t_lv.elapsed().as_secs_f64() * 1000.0;
        let lv_widgets = count_widgets(view.list.upcast_ref());
        let rss_after = rss_kb();

        // Exercise relink, full-width toggle, and jump_to.
        view.relink();
        view.set_full_width(true);
        view.set_full_width(false);
        assert!(view.jump_to(0));
        assert!(!view.jump_to(block_count + 10));

        println!(
            "LISTVW ({raw_kb} KiB, {block_count} blocks): parse={parse_ms:.1} ms (off main thread), sync={sync_ms:.1} ms, sync+measure={draw_ms:.1} ms, main_thread_total={draw_ms:.1} ms, widgets={lv_widgets}, rss={} -> {} KiB (+{} KiB)",
            rss_before,
            rss_after,
            rss_after.saturating_sub(rss_before),
        );
        if eager_widgets > 0 {
            assert!(
                lv_widgets < eager_widgets / 5,
                "expected ListView widgets ({lv_widgets}) << eager Box widgets ({eager_widgets})"
            );
        }
        win.destroy();
        pump_main_loop(64);
    }
}
