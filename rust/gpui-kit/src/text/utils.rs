/// What a list item starts with: its own number, or a bullet, • and one level in ◦, in turn, as pages and the boxes
/// messages are written in have them.
pub(super) fn list_item_prefix(number: usize, ordered: bool, depth: usize) -> String {
    if ordered {
        format!("{number}. ")
    } else if depth % 2 == 1 {
        "◦ ".into()
    } else {
        "• ".into()
    }
}

#[cfg(test)]
mod tests {
    use super::list_item_prefix;

    #[test]
    fn items_start_with_their_number_or_a_bullet_by_level() {
        assert_eq!([0, 1, 2].map(|depth| list_item_prefix(3, true, depth)), ["3. "; 3]);
        assert_eq!([0, 1, 2, 3].map(|depth| list_item_prefix(0, false, depth)), ["• ", "◦ ", "• ", "◦ "]);
    }
}
