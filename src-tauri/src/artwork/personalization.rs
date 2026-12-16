//! Personalized lettering is an independent acceptance requirement, never a geometric tiebreak.
use super::text_match;
use std::collections::HashSet;

pub fn tokens(text: &str) -> Vec<String> {
    // OCR often emits a vertically stacked surname as one letter per line. Keep that identity,
    // including a partial initial, instead of discarding it and retaining only a word like FAMILY.
    let mut normalized = String::new();
    let mut letters = String::new();
    for line in text.lines().chain(std::iter::once("")) {
        let bare = line.trim().trim_matches(|c: char| !c.is_alphanumeric());
        if bare.chars().count() == 1 && bare.chars().all(char::is_alphabetic) {
            letters.push_str(bare);
            continue;
        }
        if !letters.is_empty() {
            normalized.push_str(&letters);
            normalized.push('\n');
            letters.clear();
        }
        let pieces: Vec<_> = bare.split_whitespace().collect();
        if pieces.len() > 1
            && pieces
                .iter()
                .all(|s| s.chars().count() == 1 && s.chars().all(char::is_alphabetic))
        {
            normalized.push_str(&pieces.join(""));
        } else {
            normalized.push_str(line);
        }
        normalized.push('\n');
    }
    let significant: HashSet<_> = text_match::words(&normalized)
        .into_iter()
        .map(|w| w.to_lowercase())
        .collect();
    let cleaned = text_match::without_sizes(&normalized);
    let mut seen = HashSet::new();
    cleaned
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| {
            !matches!(
                w.as_str(),
                "the"
                    | "and"
                    | "for"
                    | "with"
                    | "from"
                    | "path"
                    | "of"
                    | "in"
                    | "cm"
                    | "mm"
                    | "ft"
                    | "on"
                    | "by"
                    | "at"
                    | "to"
            )
        })
        .filter(|w| {
            significant.contains(w)
                || (!w.is_empty() && w.chars().count() <= 2 && w.chars().all(char::is_alphabetic))
        })
        .filter(|w| seen.insert(w.clone()))
        .collect()
}
/// Generic slogans are consistency checks, never enough to identify a personalized product.
pub fn distinctive(words: &[String]) -> bool {
    words.iter().any(|w| {
        w.chars().filter(|c| c.is_alphabetic()).count() >= 3
            && !matches!(
                w.as_str(),
                "family"
                    | "home"
                    | "welcome"
                    | "love"
                    | "year"
                    | "award"
                    | "extra"
                    | "mile"
                    | "our"
                    | "established"
                    | "since"
                    | "custom"
                    | "personalized"
                    | "name"
                    | "sign"
                    | "strength"
                    | "power"
                    | "wellness"
            )
    })
}
pub fn meaningful(words: &[String]) -> bool {
    words.iter().any(|w| w.chars().any(char::is_alphabetic))
}
fn segment(word: &str, expected: &[String]) -> Option<Vec<usize>> {
    let mut dp: Vec<Option<Vec<usize>>> = vec![None; word.len() + 1];
    dp[0] = Some(Vec::new());
    for start in 0..word.len() {
        let Some(path) = dp[start].clone() else {
            continue;
        };
        for (i, wanted) in expected.iter().enumerate() {
            if word[start..].starts_with(wanted) {
                let mut path = path.clone();
                path.push(i);
                dp[start + wanted.len()] = Some(path);
            }
        }
    }
    dp[word.len()].take()
}
/// A single-name crest can repeat its initial beside the complete name. Keep this narrow:
/// exactly one standalone initial and one identical, distinctive name on the other side.
fn same_name_with_monogram(name: &[String], decorated: &[String]) -> bool {
    let [name] = name else {
        return false;
    };
    if !name.chars().all(char::is_alphabetic) || !distinctive(std::slice::from_ref(name)) {
        return false;
    }
    let [first, second] = decorated else {
        return false;
    };
    let initial_matches = |initial: &str| {
        initial.chars().count() == 1 && initial.chars().next() == name.chars().next()
    };
    (first == name && initial_matches(second)) || (second == name && initial_matches(first))
}

/// Exact tokens, including names and dates, with a narrow allowance for a repeated monogram.
/// A glued OCR token may be segmented entirely into expected words; partial names never suffice.
pub fn verify(variants: &[String], media: &str) -> Option<Vec<String>> {
    let observed = tokens(media);
    if observed.is_empty() {
        return None;
    }
    let expected: Vec<Vec<String>> = variants
        .iter()
        .map(|v| tokens(v))
        .filter(|v| meaningful(v))
        .collect();
    for variant in &expected {
        if same_name_with_monogram(variant, &observed)
            || same_name_with_monogram(&observed, variant)
        {
            return Some(variant.clone());
        }
        // OCR splits cursive words or apostrophes differently: require the complete same ordered
        // letters/digits, never an edit-distance/name substitution or a partial prefix.
        if observed.concat() == variant.concat() {
            return Some(variant.clone());
        }
        let mut seen = HashSet::new();
        if observed.iter().all(|word| {
            segment(word, variant).is_some_and(|found| {
                seen.extend(found);
                true
            })
        }) && seen.len() == variant.len()
        {
            return Some(variant.clone());
        }
    }
    // A group photo can show several COMPLETE allowed identities. Require each identity's unique
    // words in one coherent run; a union alone would incorrectly accept swapped recipients.
    if expected.len() < 2 {
        return None;
    }
    let union: Vec<String> = expected
        .iter()
        .flatten()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut decoded = Vec::new();
    for word in observed {
        decoded.extend(
            segment(&word, &union)?
                .into_iter()
                .map(|i| union[i].clone()),
        );
    }
    let mut runs: Vec<(usize, HashSet<String>)> = Vec::new();
    for word in &decoded {
        let owners: Vec<_> = expected
            .iter()
            .enumerate()
            .filter(|(_, v)| v.contains(word))
            .map(|(i, _)| i)
            .collect();
        if let [owner] = owners.as_slice() {
            if runs.last().is_none_or(|r| r.0 != *owner) {
                runs.push((*owner, HashSet::new()));
            }
            runs.last_mut()?.1.insert(word.clone());
        }
    }
    let mut complete = HashSet::new();
    for (owner, seen) in runs {
        let unique: Vec<_> = expected[owner]
            .iter()
            .filter(|word| expected.iter().filter(|v| v.contains(word)).count() == 1)
            .collect();
        if unique.is_empty() || !unique.iter().all(|w| seen.contains(*w)) {
            return None;
        }
        if !expected[owner].iter().all(|w| decoded.contains(w)) {
            return None;
        }
        complete.insert(owner);
    }
    if complete.len() < 2 {
        return None;
    }
    let allowed: HashSet<_> = complete
        .iter()
        .flat_map(|&i| expected[i].iter().cloned())
        .collect();
    decoded
        .iter()
        .all(|w| allowed.contains(w))
        .then(|| union.into_iter().filter(|w| allowed.contains(w)).collect())
}

/// Letters inserted, removed or replaced between two words is exactly one.
fn one_edit(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let start = short.iter().zip(&long).take_while(|(x, y)| x == y).count();
    match long.len() - short.len() {
        0 => start < short.len() && short[start + 1..] == long[start + 1..],
        1 => short[start..] == long[start + 1..],
        _ => false,
    }
}

/// The single word two readings disagree on, as (artwork, product), when it differs by one letter
/// and everything else is the same. Short words, numbers and dates never qualify: it is a hint for
/// the user and for reading again, not proof that the names are the same.
pub fn one_letter_off(artwork: &str, product: &str) -> Option<(String, String)> {
    let art = tokens(artwork);
    let seen = tokens(product);
    if art.len() != seen.len() {
        return None;
    }
    let only_art: Vec<_> = art.iter().filter(|w| !seen.contains(w)).collect();
    let only_seen: Vec<_> = seen.iter().filter(|w| !art.contains(w)).collect();
    let ([a], [b]) = (only_art.as_slice(), only_seen.as_slice()) else {
        return None;
    };
    let word = |w: &str| w.chars().count() >= 4 && w.chars().all(char::is_alphabetic);
    (word(a) && word(b) && one_edit(a, b)).then(|| ((*a).clone(), (*b).clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_letter_of_one_long_word_counts_as_a_near_miss() {
        assert_eq!(
            one_letter_off("NICK MCARTHY", "NICK MCCARTHY"),
            Some(("mcarthy".into(), "mccarthy".into()))
        );
        assert!(one_letter_off("DR SOFIANE MANNOUBI", "DR SOFIANE MANNOUNI").is_some());
        assert!(one_letter_off("NICK MCCARTHY", "NICK MCCARTHY").is_none());
        assert!(one_letter_off("NICK MCARTHY", "MICK MCCARTHY").is_none());
        assert!(one_letter_off("Adam Cogdill", "Jeff Cogdill").is_none());
        assert!(one_letter_off("GREG 2025", "GREG 2026").is_none());
        assert!(one_letter_off("BOB SMITH", "ROB SMITH").is_none());
        assert!(one_letter_off("MCCARTHY", "NICK MCCARTHY").is_none());
    }

    #[test]
    fn a_single_name_accepts_only_its_repeated_monogram_initial() {
        for decorated in ["G GREG", "GREG G", "G\nGREG"] {
            assert!(verify(&["GREG".into()], decorated).is_some());
            assert!(verify(&[decorated.into()], "GREG").is_some());
        }
        for wrong in ["H GREG", "G H GREG", "G GREGG", "G GRE", "G GEORGE", "G"] {
            assert!(verify(&["GREG".into()], wrong).is_none());
            assert!(verify(&[wrong.into()], "GREG").is_none());
        }
        assert!(verify(&["FAMILY".into()], "F FAMILY").is_none());
        assert!(verify(&["G GREG".into()], "H GREG").is_none());
        assert!(verify(&["Adam Cogdill".into()], "A Adam Cogdill").is_none());
        assert!(verify(&["GREG 2026".into()], "G GREG 2025").is_none());
    }

    #[test]
    fn identical_design_wrong_name_or_one_letter_is_not_a_match() {
        let art = vec!["Dan Feist Extra Mile Award 2026 Adam Cogdill".into()];
        assert!(verify(&art, "Dan Feist Extra Mile Award 2026 Adam Cogdill").is_some());
        assert!(verify(&art, "Dan Feist Extra Mile Award 2026 Adam Cogdilx").is_none());
        assert!(verify(&art, "Dan Feist Extra Mile Award 2026 Jeff Haidex").is_none());
        assert!(verify(&art, "Extra Mile Award 2026").is_none());
        assert!(verify(&art, "").is_none());
        assert!(verify(&art, "DanFeist Extra Mile Award 2026 AdamCogdill").is_some());
    }
    #[test]
    fn whitespace_and_apostrophes_do_not_change_identity_but_letters_still_do() {
        assert!(verify(&["We are OPEN WELCOME".into()], "We are O PEN WELCOME").is_some());
        assert!(verify(&["Merry Christmas Y'all".into()], "Merry Christmas Yall").is_some());
        assert!(verify(
            &["MaryBeth HOLY SPIRIT AT GEIST".into()],
            "Mary Beth HOLY SPIRIT AT GEIST"
        )
        .is_some());
        assert!(verify(&["We are OPEN WELCOME".into()], "We are PEN WELCOME").is_none());
        assert!(verify(&["Cooper".into()], "Coopers").is_none());
        assert!(verify(&["Adam Cogdill".into()], "Jeff Haidex").is_none());
    }

    #[test]
    fn vertical_surnames_survive_and_family_alone_is_not_an_identity() {
        assert_eq!(
            tokens("16,9\"\nP\nH\nA\nM\n-family-\n20\""),
            ["pham", "family"]
        );
        assert!(verify(&["P\nH\nA\nM\nfamily".into()], "PHAM FAMILY").is_some());
        assert!(verify(&["P\nH\nA\nM\nfamily".into()], "PEYTON FAMILY").is_none());
        assert!(verify(&["M\nfamily".into()], "family").is_none());
        assert!(!distinctive(&tokens("family home welcome 2026")));
        assert!(distinctive(&tokens("PHAM FAMILY")));
    }

    #[test]
    fn group_photos_accept_both_allowed_variants_but_not_swapped_names() {
        let a = "Dan Feist Extra Mile Award 2026 Adam Cogdill";
        let b = "MAB Associate of the Year 2026 Jeff Haidex";
        let variants = vec![a.into(), b.into()];
        assert!(verify(&variants, &format!("{a}\n{b}")).is_some());
        assert!(verify(&variants, &format!("{b}\n{a}")).is_some());
        assert!(verify(&variants,"Dan Feist Extra Mile Award 2026 Jeff Haidex\nMAB Associate of the Year 2026 Adam Cogdill").is_none());
        assert!(verify(
            &variants,
            &format!("{a}\nMAB Associate of the Year 2026 Adam Cogdill")
        )
        .is_none());
    }

    #[test]
    fn two_variants_on_one_sheet_cannot_exchange_recipients() {
        let variants = vec![
            "Dan Feist Extra Mile Award 2026 Adam Cogdill".into(),
            "MAB Associate of the Year 2026 Jeff Haidex".into(),
        ];
        assert!(verify(&variants, "MAB Associate of the Year 2026 Jeff Haidex").is_some());
        assert!(verify(&variants, "Dan Feist Extra Mile Award 2026 Jeff Haidex").is_none());
        assert!(verify(&variants, "MAB Associate of the Year 2026 Adam Cogdill").is_none());
        assert!(verify(&variants, "MAB Associate of the Year 2025 Jeff Haidex").is_none());
    }
}
