//! A theme package's scene rendered to a PNG, at a size, a time and a shot:
//!
//!     cargo run -p baude-scene --example render -- PACKAGE.baudetheme OUT.png [options]
//!
//! --size WxH (1250x760), --time SECONDS (4), --shot home|inbox|chat (home), --stage X,Y,W,H (the part of the area
//! the shot's framed in, as the desktop window frames it beside its sidebar), --items "a;b;c" (the chats under the
//! tree; some made-up ones by default), --frames N (frames drawn before the one saved, a 30th of a second apart),
//! --hop X,Y,N (then the pointer comes to the present there, which hops, and N frames more are drawn),
//! --glass X,Y,W,H (a glass pane over the scene, blurred inside: the chat's, say).

use std::{path::PathBuf, process::ExitCode, time::Instant};

use baude_scene::{Item, Pane, Rect, SceneRenderer, Shot};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("render: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(package), Some(out)) = (args.next(), args.next()) else {
        return Err(
            "usage: render PACKAGE OUT.png [--size WxH] [--time S] [--shot home|inbox|chat] \
                    [--stage X,Y,W,H] [--items a;b;c] [--frames N] [--pick X,Y]..."
                .into(),
        );
    };
    let (mut size, mut time, mut shot, mut stage, mut frames) =
        ((1250, 760), 4.0, Shot::Home, None, 1);
    let mut glass = Vec::new();
    let mut picks = Vec::new();
    let mut hop = None;
    let mut items = "Login bug;Refactor settings;Check every module;List the files;Recipe box web app;Install uv and node"
        .to_owned();
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--size" => {
                let (w, h) = value.split_once('x').ok_or("--size is WxH")?;
                size = (w.parse()?, h.parse()?);
            }
            "--time" => time = value.parse()?,
            "--shot" => {
                shot = match value.as_str() {
                    "home" => Shot::Home,
                    "inbox" => Shot::Inbox,
                    "chat" => Shot::Chat,
                    _ => return Err("--shot is home, inbox or chat".into()),
                }
            }
            "--stage" => stage = Some(rect(&value)?),
            "--glass" => glass.push(Pane {
                rect: rect(&value)?,
                radius: 14.0,
            }),
            "--items" => items = value,
            "--frames" => frames = value.parse::<u32>()?.max(1),
            "--pick" => {
                let (x, y) = value.split_once(',').ok_or("--pick is X,Y")?;
                picks.push((x.parse::<f32>()?, y.parse::<f32>()?));
            }
            "--hop" => {
                let v: Vec<f32> = value.split(',').map(str::parse).collect::<Result<_, _>>()?;
                let [x, y, n] = v[..] else {
                    return Err("--hop is X,Y,FRAMES".into());
                };
                hop = Some((x, y, n as u32));
            }
            _ => return Err(format!("unknown option {flag}").into()),
        }
    }
    let theme = baude_theme::Theme::load(&PathBuf::from(&package), baude_wire::constants::VERSION)?;
    let started = Instant::now();
    let Some(mut scene) = SceneRenderer::new(&theme)? else {
        return Err(format!("{package} has no scene").into());
    };
    eprintln!(
        "loaded in {:.0} ms (software GL: {})",
        started.elapsed().as_secs_f64() * 1000.0,
        scene.software()
    );
    let items: Vec<Item> = items
        .split(';')
        .filter(|s| !s.is_empty())
        .enumerate()
        .map(|(i, label)| Item::chat(format!("chat-{i}"), label))
        .collect();
    scene.set_items(&items)?;
    scene.set_stage(stage);
    scene.set_frost(glass);
    let mut image = None;
    for k in (0..frames).rev() {
        let started = Instant::now();
        image = Some(scene.render(size.0, size.1, time - f64::from(k) / 30.0, shot)?);
        eprintln!(
            "frame in {:.0} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    if let Some((x, y, n)) = hop {
        let key = scene.present_at(x, y).ok_or("no present there to hop")?;
        println!("{key} hops: {}", scene.hop(&key));
        for k in 1..=n {
            image = Some(scene.render(size.0, size.1, time + f64::from(k) / 30.0, shot)?);
        }
    }
    // (the present under each point asked, as a click there picks it: SceneRenderer::present_at)
    for (x, y) in picks {
        println!(
            "{x},{y}: {}",
            scene.present_at(x, y).as_deref().unwrap_or("-")
        );
    }
    let image = image.expect("a frame was drawn");
    image.save(&out)?;
    eprintln!("{out}: {}x{}", image.width(), image.height());
    Ok(())
}

fn rect(value: &str) -> Result<Rect, Box<dyn std::error::Error>> {
    let v: Vec<f32> = value.split(',').map(str::parse).collect::<Result<_, _>>()?;
    let [x, y, width, height] = v[..] else {
        return Err("a rect is X,Y,W,H".into());
    };
    Ok(Rect {
        x,
        y,
        width,
        height,
    })
}
