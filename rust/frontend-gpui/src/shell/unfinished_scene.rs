//! What's written and picked and not sent as the app restarts itself (BaudeInternal#778), for
//! rust/scenes/unfinished-restart.sh: BAUDE_SCENE_UNFINISHED (Asked, as JSON) is read by both processes. The first fills
//! an agent's questions, an Inbox ask's form and reply, Meta's box and a form of Meta's, asks on the side of a chat, and restarts; the next says
//! what came back, and draws it. Its windows stay off the screen.
use std::time::{Duration, Instant};

use client_core::{
    restart::Unfinished,
    side_panel::{
        Page,
        tasks::{Field, FormValue},
    },
    state::HostItem,
};
use frontend_gpui::meta_forms::MetaFormsOps as _;
use gpui::{AsyncWindowContext, Context, WeakEntity, Window};

use super::{Shell, side_panel::side_questions};

const ASKED: &str = "BAUDE_SCENE_UNFINISHED";
/// What the first process had, as JSON: set for the next one.
const HAD: &str = "BAUDE_SCENE_HAD";

#[derive(Clone, Debug, serde::Deserialize)]
struct Asked {
    /// Its program's file replaced, and gone by itself (Settings → Restart on binary change); else ☰ → Restart Baude.
    by_itself: bool,
    /// The pictures' path, less its end.
    shots: String,
}

pub(super) fn going() -> bool {
    std::env::var_os(ASKED).is_some()
}

impl Shell {
    pub(super) fn scene_unfinished(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(asked) = std::env::var(ASKED) else { return };
        let asked: Asked = serde_json::from_str(&asked).expect(ASKED);
        Self::scene_keep_drawn(window, cx);
        // (none of its windows is seen: macOS would nap it)
        #[cfg(target_os = "macos")]
        std::mem::forget(frontend_gpui::emission::Awake::new("its scene is going"));
        let had = std::env::var(HAD).ok();
        cx.spawn_in(window, async move |owner, cx| {
            let ask = wait_for(&owner, cx, "the questions and the Inbox's ask", |s| {
                let filters = client_core::inbox::Filters { query: "", bots: &Default::default(), hosts: &Default::default() };
                let inbox = s.network.read(|app| client_core::inbox::inbox(app, &filters, client_core::rt::now()));
                inbox.asks.iter().find(|a| a.ask.versions.last().is_some_and(|v| !v.form.is_empty())).cloned().filter(|_| !s.questions.is_empty())
            })
            .await;
            match had {
                Some(had) => came_back(asked, serde_json::from_str(&had).expect(HAD), ask.item(), &owner, cx).await,
                None => {
                    let fields = ask.ask.versions.last().expect("its version").form.iter().map(Field::from_wire).collect();
                    fill_and_restart(asked, ask.item(), fields, &owner, cx).await
                }
            }
        })
        .detach();
    }
}

async fn wait_for<T>(owner: &WeakEntity<Shell>, cx: &mut AsyncWindowContext, what: &str, look: impl Fn(&Shell) -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        cx.background_executor().timer(Duration::from_millis(100)).await;
        if let Some(found) = owner.update(cx, |s, _| look(s)).expect("the window") {
            // (drawn with it)
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            return found;
        }
        assert!(start.elapsed() < Duration::from_secs(120), "never came: {what}");
    }
}

/// The window as the ask's page, and as its chat with Meta over it.
async fn shots(name: String, ask: &HostItem, owner: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) {
    for page in ["inbox", "chat", "side", "meta"] {
        let _ = owner.update(cx, |s, cx| {
            s.view.inbox_open = page == "inbox";
            if page == "inbox" {
                s.open_ask(ask.clone(), cx);
            }
            s.voice.drawer = page == "meta";
            if page == "side" {
                s.show_page(Page::SideQuestions, cx);
            }
            cx.notify();
        });
        cx.background_executor().timer(Duration::from_secs(2)).await;
        let path = format!("{name}-{page}.png");
        let _ = cx.update(|window, cx| {
            let mode = if std::env::var_os("BAUDE_SCENE_DARK").is_some() { gpui_kit::ThemeMode::Dark } else { gpui_kit::ThemeMode::Light };
            let package = frontend_gpui::theme::load(None).expect("the theme");
            let _ = frontend_gpui::theme::apply_with_code_font(&package, mode, None, cx);
            window.refresh();
            window.draw(cx).clear(cx);
            frontend_gpui::snapshot::image(window).expect("a picture").save(&path).expect("the picture");
        });
    }
}

async fn fill_and_restart(asked: Asked, ask: HostItem, fields: Vec<Field>, owner: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) {
    // (one asked on the side and answered, and one being typed)
    let _ = owner.update(cx, |s, cx| {
        s.view.inbox_open = false;
        side_questions::ask(s, "Which session has waited longest?", cx);
    });
    wait_for(owner, cx, "the side question's answer", |s| {
        side_questions::kept(s).iter().any(|(_, q)| q.list.iter().any(|q| !q.past.is_empty() && q.draft.is_empty())).then_some(())
    })
    .await;
    let _ = owner.update(cx, |s, cx| {
        super::side_panel::lists::with(s, cx, |chat, _, _| {
            chat.questions.list[0].draft = "And the one after it?".into();
            chat.questions.draft = "Did the nightly build pass?".into();
        });
    });
    let page = ask.clone();
    let _ = owner.update(cx, |s, cx| {
        s.view.inbox_open = true;
        s.open_ask(page, cx);
    });
    cx.background_executor().timer(Duration::from_secs(2)).await;
    let _ = owner.update_in(cx, |s, window, cx| {
        let write = s.inbox_inputs.writes.get(&ask).cloned().expect("its box");
        write.update(cx, |input, cx| input.set_value("Not before the tests pass on both.", window, cx));
        s.scene_attach(ask.clone());
        for field in &fields {
            let value = match field.kind.as_str() {
                "bool" => FormValue::Bool(field.name == "publish"),
                "choice" => FormValue::Choice(field.choices.as_ref().and_then(|c| c.get(1)).cloned().expect("a second choice")),
                "number" => FormValue::Text("6".into()),
                _ => FormValue::Text("Leave last night's build up till this one's done.".into()),
            };
            s.scene_fill(&ask, field, value, window, cx);
        }
        let form = s.questions.values().next().cloned().expect("the questions");
        *form.picks.borrow_mut() = vec![([1].into(), false), ([0].into(), true)];
        form.own[1].update(cx, |input, cx| input.set_value("The ones nobody opens", window, cx));
        s.meta.input.update(cx, |input, cx| input.set_value("Which chats are waiting on me?", window, cx));
        let values = [("folder".to_owned(), "~/projects/garden".to_owned()), ("prompt".to_owned(), "Plan the south bed".to_owned())].into();
        s.meta_form_open("f1", "spawn_agent", &values, window, cx).expect("Meta's form");
    });
    shots(format!("{}-before", asked.shots), &ask, owner, cx).await;
    let had = owner.update(cx, |s, cx| s.kept_unfinished(cx)).expect("the window");
    eprintln!("unfinished-scene before: {}", short(&had));
    // SAFETY: a scene's own process, about to be replaced.
    unsafe { std::env::set_var(HAD, serde_json::to_string(&had).expect("JSON")) };
    let went = Instant::now();
    if asked.by_itself {
        super::dictation_restart_scene::replace_program();
    } else {
        let handle = owner.update(cx, |s, _| s.window).expect("the window");
        let _ = handle.update(cx, |_, window, cx| owner.update(cx, |s, cx| s.restart_app(window, cx)));
    }
    while went.elapsed() < Duration::from_secs(150) {
        cx.background_executor().timer(Duration::from_secs(1)).await;
    }
    eprintln!("unfinished-scene: the app never restarted");
    let _ = cx.update(|_, cx| cx.quit());
}

/// (the files' bytes aren't said)
fn short(kept: &Unfinished) -> String {
    serde_json::to_string(&Unfinished { reply_files: Vec::new(), ..kept.clone() }).expect("JSON")
}

async fn came_back(asked: Asked, had: Unfinished, ask: HostItem, owner: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) {
    let (now, waiting) = owner.update(cx, |s, cx| (s.kept_unfinished(cx), s.unfinished.questions.len())).expect("the window");
    eprintln!("unfinished-scene after: {}", short(&now));
    let said = |what: &str, same: bool| eprintln!("unfinished-scene {what}: {}", if same { "back" } else { "LOST" });
    said("Meta's box", now.meta == had.meta && now.meta_shown == had.meta_shown);
    said("Meta's form", now.meta_forms == had.meta_forms);
    said("the Inbox reply", now.replies == had.replies);
    said("the files on it", now.reply_files == had.reply_files);
    said("the side questions", !had.side_questions.is_empty() && now.side_questions == had.side_questions);
    said("the ask's form", now.answers == had.answers);
    // (in their form, not only kept for it)
    said("the questions", now.questions == had.questions && waiting == 0);
    shots(format!("{}-after", asked.shots), &ask, owner, cx).await;
    let _ = cx.update(|_, cx| cx.quit());
}
