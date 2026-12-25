//! Theme requests sent one after another, none waited for: each answered in the order they were asked.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

use serde_json::{Value, json};

use super::serve;

#[test]
fn a_listing_asked_for_after_a_save_has_it_and_after_a_removal_hasnt() {
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("run/host.sock");
    let _daemon = serve(home, &socket);
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    const ROUNDS: usize = 10;
    for round in 0..ROUNDS {
        let css = format!("/* {round} */");
        for (n, mut asked) in [
            json!({"op": "theme_save", "name": "Mine", "css": css, "tokens": null}),
            json!({"op": "themes"}),
            json!({"op": "theme_remove", "name": "Mine"}),
            json!({"op": "themes"}),
        ]
        .into_iter()
        .enumerate()
        {
            asked["req"] = json!(round * 4 + n);
            writeln!(stream, "{asked}").unwrap();
        }
    }
    let mut lines = BufReader::new(stream).lines();
    let mut answers = std::iter::from_fn(|| Some(serde_json::from_str::<Value>(&lines.next()?.expect("answered in time")).unwrap()))
        .filter(|said| said.get("req").is_some());
    for round in 0..ROUNDS {
        let mine = |said: &Value| {
            let themes = said["themes"].as_array().unwrap_or_else(|| panic!("no themes: {said}"));
            themes.iter().find(|t| t["name"] == "Mine").map(|t| t["css"].clone())
        };
        let [saved, with, removed, without] = std::array::from_fn(|_| answers.next().unwrap());
        assert_eq!([&saved, &with, &removed, &without].map(|a| a["req"].as_u64().unwrap() as usize), [0, 1, 2, 3].map(|n| round * 4 + n));
        assert_eq!(saved["op"], "theme_saved", "{saved}");
        assert_eq!(mine(&with), Some(json!(format!("/* {round} */"))));
        assert_eq!(mine(&without), None);
    }
}
