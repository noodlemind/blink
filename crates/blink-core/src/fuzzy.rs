//! Small typo-tolerance helpers shared by search suggestions and command hints.

/// Edit distance where a swap of two neighbouring characters counts as one edit.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut before_prev: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            row[j] = (prev[j] + 1).min(row[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before_prev[j - 2] + 1);
            }
        }
        before_prev = prev;
        prev = row;
    }
    prev[b.len()]
}

/// Edits tolerated for a word: none when short, since almost everything is close to it.
fn allowed_edits(chars: usize) -> usize {
    match chars {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// Nearest candidate to `word`. Ties go to the most frequent, then the alphabetically first.
pub fn closest<'a>(
    word: &str,
    candidates: impl IntoIterator<Item = (&'a str, u64)>,
) -> Option<&'a str> {
    let len = word.chars().count();
    let limit = allowed_edits(len);
    if limit == 0 {
        return None;
    }
    candidates
        .into_iter()
        .filter(|(term, _)| term.chars().count().abs_diff(len) <= limit)
        .map(|(term, count)| (edit_distance(word, term), std::cmp::Reverse(count), term))
        .filter(|(distance, _, _)| (1..=limit).contains(distance))
        .min()
        .map(|(_, _, term)| term)
}

/// Fixes misspelled words in `query` using words that exist in the notes.
///
/// Returns `None` when nothing needs fixing, a word has no close match, or the query uses
/// operators (`OR`, `-word`, quotes, `#tag`, `@name`) that should be taken literally.
pub fn correct_query(query: &str, vocabulary: &[(String, u64)]) -> Option<String> {
    let mut changed = false;
    let mut words = Vec::new();
    for token in query.split_whitespace() {
        if token.eq_ignore_ascii_case("OR") || token.starts_with(['-', '"', '#', '@', '[']) {
            return None;
        }
        let word = token.to_lowercase();
        let known = word.chars().count() < 4
            || !word.chars().all(char::is_alphabetic)
            || vocabulary.iter().any(|(term, _)| term.starts_with(&word));
        if known {
            words.push(token.to_string());
            continue;
        }
        let terms = vocabulary
            .iter()
            .filter(|(term, _)| term.chars().all(char::is_alphabetic))
            .map(|(term, count)| (term.as_str(), *count));
        words.push(closest(&word, terms)?.to_string());
        changed = true;
    }
    changed.then(|| words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_counts_swaps_as_one_edit() {
        assert_eq!(edit_distance("postgers", "postgres"), 1);
        assert_eq!(edit_distance("databse", "database"), 1);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("café", "cafe"), 1);
    }

    #[test]
    fn corrects_only_unknown_words() {
        let vocab: Vec<(String, u64)> = [("database", 3), ("postgres", 2), ("choice", 1)]
            .map(|(w, n)| (w.to_string(), n))
            .to_vec();
        assert_eq!(
            correct_query("databse choice", &vocab).as_deref(),
            Some("database choice")
        );
        assert_eq!(correct_query("postg", &vocab), None);
        assert_eq!(correct_query("zebra", &vocab), None);
        assert_eq!(correct_query("databse zebra", &vocab), None);
        assert_eq!(correct_query("-databse", &vocab), None);
        assert_eq!(correct_query("abc", &vocab), None);
    }
}
