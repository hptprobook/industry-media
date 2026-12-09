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
/// Exact tokens, including names and dates. A glued OCR token may be segmented entirely into
/// expected words, but prefixes/extra letters/fuzzy edit-distance matches never prove identity.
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

#[cfg(test)]
mod tests {
    use super::*;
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

#[cfg(test)]
#[tokio::test]
#[ignore = "requires PERSONALIZATION_ARTWORK; read-only real sheet OCR"]
async fn real_two_recipient_sheet_preserves_separate_identities() {
    use super::ocr::{SystemTextReader, TextReader};
    let bytes = std::fs::read(std::env::var("PERSONALIZATION_ARTWORK").unwrap()).unwrap();
    let image = super::frames::decode(&bytes).unwrap();
    let panels = super::cutout::text_panels(&image);
    assert!(
        panels.len() >= 2,
        "the two designs must have separate OCR identities"
    );
    let mut variants = Vec::new();
    for panel in panels {
        variants.push(SystemTextReader.read_artwork(vec![panel]).await.unwrap());
    }
    println!("separate panel OCR: {variants:?}");
    assert!(verify(&variants, "Dan Feist Extra Mile Award 2026 Adam Cogdill").is_some());
    assert!(verify(&variants, "MAB Associate of the Year 2026 Jeff Haidex").is_some());
    assert!(verify(&variants, "Dan Feist Extra Mile Award 2026 Jeff Haidex").is_none());
    assert!(verify(&variants, "MAB Associate of the Year 2026 Adam Cogdill").is_none());
}
