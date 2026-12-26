/// Computes normalized character similarity (0.0..=1.0) to suppress OCR single-character jitter
/// when the actual on-screen text has not changed.
pub fn text_similarity(a: &str, b: &str) -> f32 {
    let na: Vec<char> = normalize_chars(a);
    let nb: Vec<char> = normalize_chars(b);

    if na.is_empty() && nb.is_empty() {
        return 1.0;
    }
    let max_len = na.len().max(nb.len());
    if max_len == 0 {
        return 1.0;
    }

    let dist = levenshtein(&na, &nb);
    1.0 - (dist as f32 / max_len as f32)
}

/// Returns true if two consecutive OCR snapshots represent substantially the same words.
pub fn is_same_reading(prev: &str, next: &str) -> bool {
    let sim = text_similarity(prev, next);
    let len = prev.chars().count().max(next.chars().count());
    if len <= 4 {
        sim >= 0.99
    } else if len <= 12 {
        sim >= 0.88
    } else {
        sim >= 0.92
    }
}

fn normalize_chars(s: &str) -> Vec<char> {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];

    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suppresses_single_char_jitter_on_long_sentence() {
        assert!(is_same_reading(
            "Welcome to the real-time screen translator.",
            "Welcome to the real-time screen translater."
        ));
        assert!(!is_same_reading(
            "Welcome to the real-time screen translator.",
            "Please select a region to translate."
        ));
    }
}
