//! The words typed into a local search field, and the one rule every local
//! list matches them by.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// A local search: the typed words, folded for matching.
///
/// Matching ignores case and accents, so "moe" finds "Moë" and "елка" finds
/// "Ёлка". Every word has to occur somewhere among the fields a list offers,
/// in any order. An empty query matches everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    words: Vec<String>,
}

impl SearchQuery {
    pub fn new(text: &str) -> Self {
        Self {
            words: text.split_whitespace().map(fold).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Whether every word occurs in at least one of `fields`.
    pub fn matches<'a>(&self, fields: impl IntoIterator<Item = &'a str>) -> bool {
        if self.is_empty() {
            return true;
        }
        let fields: Vec<String> = fields.into_iter().map(fold).collect();
        self.words
            .iter()
            .all(|word| fields.iter().any(|field| field.contains(word.as_str())))
    }
}

/// Lower case with the accents taken off: decomposed, then stripped of the
/// combining marks the decomposition split out. A final sigma folds to the
/// plain one, as Unicode case folding has it, so "ος" finds "ΟΣ".
fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ς' { 'σ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_must_match_some_field_ignoring_case_and_accents() {
        let fields = ["Moë", "Cadence Ensemble"];
        for (query, expected) in [
            ("", true),
            ("   ", true),
            ("moe", true),
            ("MOË ensemble", true),
            ("ensemble moe", true),
            ("moe jazz", false),
        ] {
            assert_eq!(
                SearchQuery::new(query).matches(fields),
                expected,
                "{query:?}"
            );
        }
        assert!(SearchQuery::new("ночь").matches(["НОЧЬ"]));
        assert!(SearchQuery::new("елка").matches(["Ёлка"]));
        assert!(SearchQuery::new("ος").matches(["ΟΣ"]));
        assert!(SearchQuery::new("ΟΣ").matches(["ος"]));
    }
}
