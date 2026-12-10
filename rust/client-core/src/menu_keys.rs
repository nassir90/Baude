//! A right-click menu's keys (widgets.mnemonic_menu): each item a key of its own, pressed alone while the menu's
//! open to pick it, and shown beside it as a native menu shows a shortcut (BaudeInternal#626): the first letter of
//! its first word no item before it has, else of a later word, else any letter of it not taken. Rename R,
//! Archive A, then Remove E.

/// Each label's key (lower case) and where it is in the label (a char index), None where every letter's taken.
pub fn menu_keys(labels: &[&str]) -> Vec<Option<(char, usize)>> {
    let mut taken: Vec<char> = Vec::new();
    labels
        .iter()
        .map(|label| {
            let chars: Vec<char> = label.chars().collect();
            let starts = (0..chars.len()).filter(|&i| {
                chars[i].is_alphanumeric() && (i == 0 || !chars[i - 1].is_alphanumeric())
            });
            let picked = starts
                .chain(0..chars.len())
                .find(|&i| chars[i].is_alphanumeric() && !taken.contains(&lower(chars[i])))?;
            let key = lower(chars[picked]);
            taken.push(key);
            Some((key, picked))
        })
        .collect()
}

/// label with an _ before its key (a GTK mnemonic), its own _s doubled.
pub fn mnemonic(label: &str, key: Option<(char, usize)>) -> String {
    let mut out = String::new();
    for (i, c) in label.chars().enumerate() {
        if key.is_some_and(|(_, at)| at == i) {
            out.push('_');
        }
        if c == '_' {
            out.push('_');
        }
        out.push(c);
    }
    out
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_letters_then_later_words_then_any() {
        let keys = menu_keys(&["Rename…", "Archive", "Remove", "Read again", "rr"]);
        let k: Vec<Option<char>> = keys.iter().map(|k| k.map(|(c, _)| c)).collect();
        assert_eq!(k, [Some('r'), Some('a'), Some('e'), Some('d'), None]);
        assert_eq!(mnemonic("Read again", keys[3]), "Rea_d again");
        assert_eq!(mnemonic("Copy_path", Some(('c', 0))), "_Copy__path");
    }
}
