//! Fuzzy matching for the command palette and Quick Open.
//!
//! A query matches a text when its characters appear in the text in order
//! (`ordit` finds `order_items`). Case and spaces in the query are ignored.
//! The score rewards what a person means when typing a short query: a
//! contiguous match, a match at the start of a word (`oi` → **o**rder\_**i**tems)
//! and a match at the very start of the text.

/// How well `query` matches `text`, or `None` when it does not match.
/// Higher is better. An empty query matches everything with score 0.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let needle: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(lower)
        .collect();
    if needle.is_empty() {
        return Some(0);
    }
    let hay: Vec<char> = text.chars().collect();
    let lower: Vec<char> = hay.iter().copied().map(lower).collect();

    // best[i]: the best score of a match of `needle[..=j]` whose last
    // character sits at text position `i` (None: impossible). Picking the
    // best positions, not the first ones, finds the contiguous `ord` in
    // `customer_orders` instead of the scattered letters of `customer`.
    let n = lower.len().min(MAX_TEXT);
    let mut best: Vec<Option<i32>> = (0..n)
        .map(|i| (lower[i] == needle[0]).then(|| 1 + position_bonus(&hay, i)))
        .collect();
    for &want in &needle[1..] {
        let mut next: Vec<Option<i32>> = vec![None; n];
        for i in 1..n {
            if lower[i] != want {
                continue;
            }
            let here = 1 + position_bonus(&hay, i);
            next[i] = (0..i)
                .filter_map(|p| {
                    let before = best[p]?;
                    let link = if p + 1 == i {
                        5 // consecutive
                    } else {
                        -((i - p - 1).min(5) as i32) // a gap costs a little
                    };
                    Some(before + link)
                })
                .max()
                .map(|b| b + here);
        }
        best = next;
    }
    let mut score = best.into_iter().flatten().max()?;
    let joined: String = needle.iter().collect();
    if lower.iter().collect::<String>().contains(&joined) {
        score += 20; // the query appears as one piece
    }
    Some(score)
}

/// One character to lowercase, so positions in the lowercased text stay those
/// of the original (`İ` lowercases to two characters; the first is kept).
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Longer texts are matched on their first characters only.
const MAX_TEXT: usize = 256;

fn position_bonus(hay: &[char], i: usize) -> i32 {
    if i == 0 {
        10 // starts the text
    } else if is_word_start(hay, i) {
        8
    } else {
        0
    }
}

fn is_word_start(hay: &[char], i: usize) -> bool {
    let (prev, cur) = (hay[i - 1], hay[i]);
    !prev.is_alphanumeric() || (prev.is_lowercase() && cur.is_uppercase())
}

/// Indices of `texts` that match `query`, best match first. Equal scores keep
/// their original order, so a list that is already sorted stays sorted.
pub fn rank<S: AsRef<str>>(query: &str, texts: &[S]) -> Vec<usize> {
    let mut hits: Vec<(i32, usize)> = texts
        .iter()
        .enumerate()
        .filter_map(|(i, t)| score(query, t.as_ref()).map(|s| (s, i)))
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_matches_everything_in_order() {
        assert_eq!(rank("", &["b", "a", "c"]), [0, 1, 2]);
        assert_eq!(rank("   ", &["b", "a"]), [0, 1]);
    }

    #[test]
    fn characters_must_appear_in_order() {
        assert!(score("ordit", "order_items").is_some());
        assert!(score("tio", "order_items").is_none());
        assert!(score("zzz", "order_items").is_none());
    }

    #[test]
    fn ignores_case_and_spaces_in_the_query() {
        assert!(score("NEW con", "New Console").is_some());
        assert!(score("new console", "NEW CONSOLE").is_some());
    }

    #[test]
    fn contiguous_and_word_start_matches_rank_first() {
        let texts = ["customer_orders", "orders", "order_items", "reorder_log"];
        let order = rank("ord", &texts);
        assert_eq!(texts[order[0]], "orders", "prefix of the whole text first");
        assert_eq!(texts[order[1]], "order_items");
        // `reorder_log` only has the match in the middle of a word.
        assert_eq!(texts[*order.last().unwrap()], "reorder_log");
    }

    #[test]
    fn initials_of_words_match() {
        let texts = ["order_items", "outbox_instances", "orders"];
        let order = rank("oi", &texts);
        assert_eq!(order.len(), 2, "`orders` has no i");
        assert!(texts[order[0]] == "order_items" || texts[order[0]] == "outbox_instances");
    }

    #[test]
    fn equal_scores_keep_their_order() {
        assert_eq!(rank("a", &["xa", "ya", "za"]), [0, 1, 2]);
    }

    #[test]
    fn non_ascii_text_matches() {
        assert!(score("đơn", "Đơn hàng").is_some());
        assert!(
            score("hang", "Đơn hàng").is_none(),
            "accents are not folded"
        );
    }
}
