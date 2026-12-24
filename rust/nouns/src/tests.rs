use super::*;

fn reply(text: &str) -> Message {
    Message { text: text.into(), marked: true }
}

fn typed(text: &str) -> Message {
    Message { text: text.into(), marked: false }
}

fn marked(messages: &[Message], known: &[&str]) -> Vec<Vec<String>> {
    let known: Vec<String> = known.iter().map(|k| k.to_string()).collect();
    Tracker::default().unexplained(messages, &known)
}

fn one(text: &str) -> Vec<String> {
    marked(&[reply(text)], &[]).remove(0)
}

#[test]
fn the_platform_is_unexplained_until_introduced() {
    let says = "Then the platform restarts the current job.";
    assert_eq!(one(says), ["the platform", "the current job"]);
    // (introduced anywhere in the chat: later, or by you)
    assert_eq!(marked(&[reply(says), reply("I set up a new platform.")], &[])[0], ["the current job"]);
    assert_eq!(marked(&[typed("I have a job on an old platform"), reply(says)], &[]), [vec![], Vec::<String>::new()]);
    // (your notes know it, however they say it; an "another" or a "the" of the chat's own doesn't introduce)
    assert_eq!(marked(&[reply(says)], &["- platforms: where apps run"])[0], ["the current job"]);
    assert_eq!(marked(&[typed("restart the platform"), reply(says)], &[])[1], ["the platform", "the current job"]);
}

#[test]
fn what_names_itself_or_every_chat_has_is_left() {
    assert_eq!(one("Click the Save button in the build_app step. The user started the conversation, the chat."), Vec::<String>::new());
    assert_eq!(one("```\nthe worker\n```"), Vec::<String>::new());
}

#[test]
fn words_the_tagger_takes_for_verbs_are_nouns_after_the() {
    assert_eq!(one("The build failed because the staging database was down."), ["The build", "the staging database"]);
    assert_eq!(one("The platform's backend restarts the workers."), ["The platform's backend", "the workers"]);
    assert_eq!(one("The clients reconnect once the scheduler picks up the batches."), ["The clients", "the scheduler", "the batches"]);
}

#[test]
fn a_verb_after_a_known_noun_isnt_part_of_it() {
    let nothing = Vec::<String>::new();
    for says in [
        "There is a script. The script doesn't run, the script’ll stop.",
        "The user can't click it. The conversation doesn't end.",
        "I set up a job. The job's done. The 'job' starts now.",
        "I wrote a daemon, a parser and a server. The daemon spawns workers. The parser skips blank lines. The server logs errors. The server listens.",
        "The first runs hourly. The same goes for tests. The latter means more work. The new one works.",
        "The 404 is expected. The 3 are fine and the 12 were lost.",
    ] {
        assert_eq!(one(says), nothing, "{says}");
    }
    assert_eq!(one("The script doesn't run."), ["The script"]);
    assert_eq!(one("The old build failed, and the server logs grew."), ["The old build", "the server logs"]);
}

#[test]
fn one_and_many_are_the_same_noun() {
    let tagger = brill_tagger();
    let t = Reader { tagger: &tagger };
    for (many, one) in [
        ("platforms", "platform"), ("caches", "cache"), ("branches", "branch"), ("queries", "query"), ("databases", "database"),
        ("processes", "process"), ("status", "status"), ("analyses", "analysis"), ("aliases", "alias"), ("boxes", "box"),
        ("menus", "menu"), ("apis", "api"), ("gpus", "gpu"), ("cookies", "cookie"), ("lenses", "lens"), ("lens", "lens"), ("analysis", "analysis"), ("shelves", "shelf"), ("releases", "release"),
    ] {
        assert_eq!(t.singular(many), one, "{many}");
    }
    assert_eq!(marked(&[reply("I added a cache."), reply("Then the caches are cleared.")], &[])[1], Vec::<String>::new());
}

#[test]
fn a_texts_words() {
    let of = |text: &str| words(text).into_iter().map(|r| text[r].to_owned()).collect::<Vec<_>>();
    assert_eq!(of("The platform's “client-side” build_app, main.rs."), ["The", "platform", "'s", "“", "client-side", "”", "build_app", ",", "main.rs", "."]);
    assert_eq!(of("the jobs' logs (3.5 MB) don't"), ["the", "jobs", "'", "logs", "(", "3.5", "MB", ")", "don't"]);
}

#[test]
fn phrases_are_found_as_drawn() {
    let phrases = ["the platform".to_owned(), "the platform's backend".to_owned()];
    let text = "Then the platform's backend, the\nplatform, the platforms, the platform-wide bathe platform the platform";
    let said: Vec<&str> = find(&phrases, text).into_iter().map(|r| &text[r]).collect();
    assert_eq!(said, ["the platform's backend", "the\nplatform", "the platform"]);
}

#[test]
fn a_text_is_read_once_and_let_go_of() {
    let mut t = Tracker::default();
    t.unexplained(&[reply("the platform")], &[]);
    let first = t.read["the platform"].clone();
    t.unexplained(&[reply("the platform"), reply("the job")], &[]);
    assert!(Arc::ptr_eq(&first, &t.read["the platform"]));
    t.unexplained(&[reply("the job ran")], &[]);
    assert_eq!(t.read.keys().collect::<Vec<_>>(), ["the job ran"]);
}
