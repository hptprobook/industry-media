//! The words of the lettering the AI read in an artwork.

use std::collections::HashSet;

/// Words the production sheet prints around a design, not part of it.
const SHEET_WORDS: [&str; 4] = ["left", "right", "inch", "inches"];
/// A number followed by one of these is a size on the sheet.
const UNITS: [&str; 5] = ["cm", "mm", "ft", "inch", "inches"];
/// Colour names written on a colour guide.
const COLOURS: [&str; 12] = [
    "black", "white", "red", "green", "blue", "yellow", "orange", "pink", "purple", "brown",
    "gray", "grey",
];
/// Fewer letters than this are found by chance.
const MIN_CHARS: usize = 4;

/// Latin and Vietnamese letters. The designs use no other script; the reader reports other ones
/// when it misreads ornaments.
fn latin(c: char) -> bool {
    c.is_alphabetic() && (c < '\u{250}' || ('\u{1e00}'..='\u{1eff}').contains(&c))
}

/// The words of an artwork picture worth looking for, as written there.
/// Words of three letters or more and numbers of three digits or more.
pub fn words(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let text = without_sizes(text);
    let tokens: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    let coded = tokens.iter().any(|t| paint_code(t));
    // A label is written in lower case and either sits beside paint codes or is repeated; a family
    // called Green is capitalised.
    let label =
        |w: &str| COLOURS.contains(&w) && (coded || tokens.iter().filter(|t| **t == w).count() > 1);
    tokens
        .iter()
        .copied()
        .filter(|w| !label(w))
        .filter(|w| {
            let count = w.chars().count();
            count >= 3 && (w.chars().all(latin) || w.chars().all(|c| c.is_ascii_digit()))
        })
        .filter(|w| {
            let lower = w.to_lowercase();
            !SHEET_WORDS.contains(&lower.as_str()) && seen.insert(lower)
        })
        .map(str::to_string)
        .collect()
}

/// A paint or material code such as `GY24` or `TDP141`.
fn paint_code(token: &str) -> bool {
    let letters = token.chars().take_while(char::is_ascii_uppercase).count();
    let digits = &token[letters..];
    (1..=4).contains(&letters)
        && (2..=4).contains(&digits.len())
        && digits.chars().all(|c| c.is_ascii_digit())
}

/// The text without the numbers that give a size: `120 cm`, `118"`.
pub(super) fn without_sizes(text: &str) -> String {
    let mut kept = String::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        for (i, token) in tokens.iter().enumerate() {
            let bare = token.trim_start_matches('(');
            let number = bare.starts_with(|c: char| c.is_ascii_digit());
            let size = number
                && (bare.ends_with(['"', '″', '”'])
                    || tokens.get(i + 1).is_some_and(|next| {
                        let unit = next.trim_matches(['(', ')', '.']).to_lowercase();
                        // "in" is also an English word, so only at the end of a line.
                        UNITS.contains(&unit.as_str()) || (unit == "in" && i + 2 == tokens.len())
                    }));
            if !size {
                kept.push_str(token);
                kept.push(' ');
            }
        }
        kept.push('\n');
    }
    kept
}

fn length(words: &[String]) -> usize {
    words.iter().map(|w| w.chars().count()).sum()
}

/// Whether an artwork picture says enough to be matched by its text.
pub fn searchable(words: &[String]) -> bool {
    length(words) >= MIN_CHARS
}
