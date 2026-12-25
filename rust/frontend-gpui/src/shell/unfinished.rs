//! What a window has written or picked in it and not sent, kept across a restart (BaudeInternal#778): Meta's box and the
//! forms it brought up, the Inbox's replies and forms, the agents' questions half answered, and the side questions with
//! their answers. The chats' own drafts and files are app_dialogs.rs's restored_drafts.

use client_core::restart::{MetaShown, Unfinished};
use frontend_gpui::meta_forms::MetaFormsOps as _;
use gpui::{App, Context, Window};

use super::{Aside, Shell};

impl Shell {
    pub(super) fn kept_unfinished(&self, cx: &App) -> Unfinished {
        let mut kept = Unfinished {
            meta: self.meta.input.read(cx).value().to_string(),
            meta_shown: match self.aside {
                Some(Aside::Meta) => Some(MetaShown::Page),
                _ => self.voice.drawer.then_some(MetaShown::Drawer),
            },
            meta_forms: self.meta_forms_kept(),
            // (those of the last restart whose chats haven't been opened since, but those known not to be asked any more)
            questions: self.network.read(|app| self.unfinished.questions.iter().filter(|q| {
                !app.hosts.remotes.get(&q.chat.host).is_some_and(|r| r.chats_listed)
                    || app.session(&q.chat).and_then(|s| s.asks.as_ref()).is_some_and(|asks| asks.iter().any(|a| a.request_id == q.request))
            }).cloned().collect()),
            side_questions: super::side_panel::side_questions::kept(self),
            ..Unfinished::default()
        };
        self.keep_unsent_elsewhere(&mut kept);
        self.keep_inbox_inputs(&mut kept, cx);
        kept.questions.extend(self.question_forms().filter(|(request, form)| {
            !form.chat.as_ref().is_some_and(|chat| self.answered_asks.contains(&(chat.clone(), (*request).clone())))
        }).filter_map(|(request, form)| form.kept(request, cx)));
        kept
    }

    /// A restart's put back as the window opens; the questions' answers once their chats are read (make_question_forms).
    pub(super) fn put_unfinished(&mut self, mut kept: Unfinished, window: &mut Window, cx: &mut Context<Self>) {
        let meta = std::mem::take(&mut kept.meta);
        if !meta.is_empty() {
            self.meta.input.update(cx, |input, cx| frontend_gpui::message_box::put_back(input, &meta, window, cx));
        }
        match kept.meta_shown.take() {
            Some(MetaShown::Page) => self.aside = Some(Aside::Meta),
            Some(MetaShown::Drawer) => self.voice.drawer = true,
            None => {}
        }
        self.meta_forms_put(std::mem::take(&mut kept.meta_forms), window, cx);
        self.put_inbox_inputs(&mut kept, window, cx);
        super::side_panel::side_questions::put_back(self, std::mem::take(&mut kept.side_questions));
        self.unfinished = kept;
    }
}
