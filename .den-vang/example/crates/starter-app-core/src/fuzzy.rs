//! Fuzzy matching for the command palette, case- and Vietnamese-diacritic-insensitive.

const MAX_TEXT: usize = 256;

/// How well `query` matches `text`, or `None` when it does not match.
/// Higher is better. An empty query matches everything with score 0.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let needle: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .filter_map(fold_char)
        .collect();
    if needle.is_empty() {
        return Some(0);
    }

    let mut hay = Vec::new();
    let mut folded = Vec::new();
    for ch in text.chars() {
        if let Some(f) = fold_char(ch) {
            hay.push(ch);
            folded.push(f);
            if folded.len() >= MAX_TEXT {
                break;
            }
        }
    }
    let n = folded.len();
    if n == 0 {
        return None;
    }

    let mut best: Vec<Option<i32>> = (0..n)
        .map(|i| (folded[i] == needle[0]).then(|| 1 + position_bonus(&hay, i)))
        .collect();
    for &want in &needle[1..] {
        let mut next: Vec<Option<i32>> = vec![None; n];
        for i in 1..n {
            if folded[i] != want {
                continue;
            }
            let here = 1 + position_bonus(&hay, i);
            next[i] = (0..i)
                .filter_map(|p| {
                    let before = best[p]?;
                    let link = if p + 1 == i {
                        5
                    } else {
                        -((i - p - 1).min(5) as i32)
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
    if folded.iter().collect::<String>().contains(&joined) {
        score += 20;
    }
    Some(score)
}

fn position_bonus(hay: &[char], i: usize) -> i32 {
    if i == 0 {
        10
    } else if is_word_start(hay, i) {
        8
    } else {
        0
    }
}

fn is_word_start(hay: &[char], i: usize) -> bool {
    let prev = hay[i - 1];
    let cur = hay[i];
    matches!(prev, ' ' | '_' | '-' | '.' | '/' | ':') || (prev.is_lowercase() && cur.is_uppercase())
}

/// Lowercase and fold Vietnamese diacritics (returns `None` for standalone combining marks).
fn fold_char(c: char) -> Option<char> {
    if ('\u{0300}'..='\u{036f}').contains(&c) {
        return None;
    }
    let lower = c.to_lowercase().next().unwrap_or(c);
    Some(match lower {
        'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ằ' | 'ắ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ầ' | 'ấ' | 'ẩ'
        | 'ẫ' | 'ậ' => 'a',
        'đ' => 'd',
        'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ề' | 'ế' | 'ể' | 'ễ' | 'ệ' => 'e',
        'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' => 'i',
        'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ồ' | 'ố' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ờ' | 'ớ' | 'ở'
        | 'ỡ' | 'ợ' => 'o',
        'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ứ' | 'ử' | 'ữ' | 'ự' => 'u',
        'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' => 'y',
        other => other,
    })
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn the_best_match_comes_first() {
        // Empty query matches everything.
        assert_eq!(score("", "New Tab"), Some(0));

        // Non-matching query returns None.
        assert_eq!(score("xyz", "New Tab"), None);

        // Case-insensitive and word-start ranking: "nt" prefers "New Tab" over "Nudge it".
        let exact_initials = score("nt", "New Tab").unwrap();
        let scattered = score("nt", "Nudge it").unwrap();
        assert!(
            exact_initials > scattered,
            "expected {exact_initials} > {scattered}"
        );

        // Contiguous match beats scattered match.
        let contiguous = score("tab", "New Tab").unwrap();
        let gapped = score("tab", "Take A Break").unwrap();
        assert!(contiguous > gapped, "expected {contiguous} > {gapped}");

        // Vietnamese diacritic-insensitive matching.
        assert!(score("so tay", "Sổ Tay").is_some());
        assert!(score("dong", "Đóng Tab").is_some());
        assert!(score("cai dat", "Cài đặt").is_some());
    }
}
