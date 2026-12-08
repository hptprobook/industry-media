//! Does a photo show the words of an artwork? Reading errors of one letter are tolerated.

use std::collections::HashSet;

/// Words the production sheet prints around a design, not part of it.
const SHEET_WORDS: [&str; 3] = ["left", "right", "inch"];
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
    text.split(|c: char| !c.is_alphanumeric())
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

fn length(words: &[String]) -> usize {
    words.iter().map(|w| w.chars().count()).sum()
}

/// Whether an artwork picture says enough to be matched by its text.
pub fn searchable(words: &[String]) -> bool {
    length(words) >= MIN_CHARS
}

/// The text of one photo or video, prepared once and compared with every order.
pub struct Haystack {
    words: Vec<Vec<char>>,
    /// Everything without spaces: finds a word the reader split or glued to its neighbour.
    squashed: String,
}

impl Haystack {
    pub fn new(text: &str) -> Self {
        let lower = text.to_lowercase();
        let split = || lower.split(|c: char| !c.is_alphanumeric());
        Self {
            words: split()
                .filter(|w| !w.is_empty())
                .map(|w| w.chars().collect())
                .collect(),
            squashed: split().collect(),
        }
    }

    fn contains(&self, word: &str) -> bool {
        let lower = word.to_lowercase();
        let chars: Vec<char> = lower.chars().collect();
        // A number or a short word must be exact; a long name may have lost its ornate initial.
        let allowed = match chars.len() {
            _ if !chars.iter().all(|c| c.is_alphabetic()) => 0,
            0..=4 => 0,
            5..=7 => 1,
            _ => 2,
        };
        self.words
            .iter()
            .any(|other| *other == chars || (allowed > 0 && distance(&chars, other) <= allowed))
            || (chars.len() >= 6 && self.squashed.contains(&lower))
    }

    /// The artwork words found, when they make up at least half of its letters.
    /// The second value is that share, for ordering.
    pub fn find(&self, wanted: &[String]) -> Option<(Vec<String>, f32)> {
        if !searchable(wanted) {
            return None;
        }
        let found: Vec<String> = wanted
            .iter()
            .filter(|w| self.contains(w))
            .cloned()
            .collect();
        let (hit, all) = (length(&found), length(wanted));
        (hit >= MIN_CHARS && hit * 2 >= all).then(|| (found, hit as f32 / all as f32))
    }
}

/// Levenshtein distance.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let replace = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = replace.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}
