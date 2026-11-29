#![allow(non_snake_case, dead_code)]

use crate::backend::mod_support;

/// One Psych rating quote: the text shown for an accuracy threshold.
#[derive(Clone, Debug, PartialEq)]
pub struct RatingQuote {
    pub quote: String,
    pub threshold: f32,
}

impl RatingQuote {
    fn new(quote: &str, threshold: f32) -> Self {
        Self {
            quote: quote.to_string(),
            threshold,
        }
    }
}

/// Rust Engine's historical Psych thresholds. This is the embedded fallback
/// for the default `Psych Quotes` option so an install without assets keeps
/// the same rating names as before; a `Psych Quotes.txt` in assets or a mod
/// overrides it with the full JS Engine list.
const PSYCH_QUOTES: &[(&str, f32)] = &[
    ("You Suck!", 0.2),
    ("Shit", 0.4),
    ("Bad", 0.5),
    ("Bruh", 0.6),
    ("Meh", 0.69),
    ("Nice", 0.7),
    ("Good", 0.8),
    ("Great", 0.9),
    ("Sick!", 1.0),
    ("Perfect!!", 1.0),
];

const QUOTES: &[(&str, f32)] = &[
    ("you suck ass lol", 0.2),
    ("you aint doin good", 0.4),
    ("Bad", 0.5),
    ("Bruh", 0.6),
    ("Meh", 0.69),
    ("funny number", 0.69417),
    ("( ͡° ͜ʖ ͡°)", 0.6943),
    ("funny number", 0.7),
    ("nice", 0.8),
    ("awesome", 0.9),
    ("thats amazing", 1.0),
    ("PERFECT!!!!!!", 1.0),
];

const LETTERS: &[(&str, f32)] = &[
    ("HOW?", 0.2),
    ("F", 0.4),
    ("E", 0.5),
    ("D", 0.6),
    ("C", 0.69),
    ("FUNNY", 0.7),
    ("B", 0.8),
    ("A", 0.9),
    ("S", 0.97),
    ("S+", 1.0),
    ("X", 1.0),
];

const KADE: &[(&str, f32)] = &[
    ("F", 0.5),
    ("D", 0.6),
    ("C", 0.7),
    ("B", 0.8),
    ("A", 0.85),
    ("A.", 0.9),
    ("A:", 0.93),
    ("AA", 0.965),
    ("AA.", 0.99),
    ("AA:", 0.997),
    ("AAA", 0.998),
    ("AAA.", 0.999),
    ("AAA:", 0.99955),
    ("AAAA", 0.9997),
    ("AAAA.", 0.9998),
    ("AAAA:", 0.999935),
    ("AAAAA", 1.0),
    ("Perfect", 1.0),
];

const BRAINROT: &[(&str, f32)] = &[
    ("Only in Ohio!", 0.2),
    ("You suck ass!", 0.4),
    ("Mid", 0.5),
    ("Bad", 0.6),
    ("Not Bussin", 0.69),
    ("FUNNY", 0.69417),
    ("sex + weed", 0.6943),
    ("FUNNY", 0.7),
    ("Skibidi", 0.8),
    ("Fanum Tax", 0.9),
    ("GYATT!", 1.0),
    ("SUPER, DUPER GYATT!", 1.0),
];

const SHAGGYVERSE: &[(&str, f32)] = &[
    ("G - Ruh Rouh!", 0.2),
    ("F - OOF", 0.4),
    ("E - Like, You're Bad", 0.5),
    ("D - Like, how are you still alive?", 0.6),
    ("C - ZOINKS!", 0.69),
    ("Nice, WOW, that's a funny number man!", 0.7),
    ("B - That's like, really cool...", 0.75),
    ("B+ - Hey man, you're starting to improve!", 0.8),
    ("A - This is a challenge!", 0.85),
    ("AA - Hey Scoob, this kid is good!", 0.9),
    ("S - Like, Thats Good", 0.95),
    ("SS - Like, Thats Great", 0.97),
    ("SSS - Like, Thats Sick!", 1.0),
    ("SSSS - Like, WOW", 1.0),
];

fn builtin_quotes(name: &str) -> Option<&'static [(&'static str, f32)]> {
    match name.to_ascii_lowercase().as_str() {
        "psych quotes" => Some(PSYCH_QUOTES),
        "quotes" => Some(QUOTES),
        "letters" => Some(LETTERS),
        "kade" => Some(KADE),
        "brainrot" => Some(BRAINROT),
        "shaggyverse quotes" => Some(SHAGGYVERSE),
        _ => None,
    }
}

fn quotes_from_pairs(pairs: &[(&str, f32)]) -> Vec<RatingQuote> {
    pairs
        .iter()
        .map(|(quote, threshold)| RatingQuote::new(quote, *threshold))
        .collect()
}

/// Every quote set available from the embedded defaults plus `list.txt` files
/// supplied by the base assets or any enabled mod.
pub fn available_quote_sets() -> Vec<String> {
    let mut sets = vec![
        "Psych Quotes".to_string(),
        "Quotes".to_string(),
        "Letters".to_string(),
        "Kade".to_string(),
        "Brainrot".to_string(),
        "Shaggyverse Quotes".to_string(),
    ];
    for line in mod_support::merged_text_lines("assets/data/ratingQuotes/list.txt") {
        if !sets.iter().any(|set| set.eq_ignore_ascii_case(&line)) {
            sets.push(line);
        }
    }
    sets
}

/// Parses Psych's `quote, threshold` format. The last comma is the separator,
/// so quotes may contain commas themselves.
pub fn parse_rating_quotes(lines: &[String]) -> Vec<RatingQuote> {
    let mut quotes = Vec::new();
    for raw_line in lines {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(comma) = line.rfind(',') else {
            continue;
        };
        let threshold = line[comma + 1..].trim().parse::<f32>().ok();
        let Some(threshold) = threshold.filter(|value| value.is_finite()) else {
            continue;
        };
        let quote = line[..comma].trim();
        if quote.is_empty() {
            continue;
        }
        quotes.push(RatingQuote::new(quote, threshold));
    }
    quotes
}

/// Loads a quote set from assets/mods, falling back to the embedded list and
/// finally to Psych's default quotes.
pub fn load_rating_quotes(name: &str) -> Vec<RatingQuote> {
    let path = format!("assets/data/ratingQuotes/{name}.txt");
    let parsed = parse_rating_quotes(&mod_support::merged_text_lines(path));
    if !parsed.is_empty() {
        return parsed;
    }
    builtin_quotes(name)
        .map(quotes_from_pairs)
        .unwrap_or_else(|| quotes_from_pairs(PSYCH_QUOTES))
}

/// The embedded fallback used by `Psych Quotes`. Kept separate from
/// `rating_name_for_quotes` so callers that only need the default name do not
/// allocate a `String` or load assets.
pub fn default_rating_name(percent: f32) -> &'static str {
    let last = PSYCH_QUOTES[PSYCH_QUOTES.len() - 1].0;
    if percent >= 1.0 {
        return last;
    }
    for &(name, threshold) in PSYCH_QUOTES.iter().take(PSYCH_QUOTES.len() - 1) {
        if percent < threshold {
            return name;
        }
    }
    last
}

/// Psych's `getRatingName`: the last entry owns 100% and the loop uses
/// strict comparisons against every earlier threshold.
pub fn rating_name_for_quotes(quotes: &[RatingQuote], percent: f32) -> String {
    if quotes.is_empty() {
        return "?".to_string();
    }
    let last = quotes.last().expect("quotes is not empty");
    if percent >= 1.0 {
        return last.quote.clone();
    }
    for quote in quotes.iter().take(quotes.len().saturating_sub(1)) {
        if percent < quote.threshold {
            return quote.quote.clone();
        }
    }
    last.quote.clone()
}

#[cfg(test)]
mod tests {
    use super::{
        PSYCH_QUOTES, available_quote_sets, builtin_quotes, default_rating_name,
        parse_rating_quotes, quotes_from_pairs, rating_name_for_quotes,
    };

    #[test]
    fn parses_quotes_with_commas_using_the_last_separator() {
        let quotes = parse_rating_quotes(&[
            "Nice, but not great, 0.7".to_string(),
            "Perfect, 1".to_string(),
            "not a quote".to_string(),
        ]);
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[0].quote, "Nice, but not great");
        assert_eq!(quotes[0].threshold, 0.7);
        assert_eq!(quotes[1].quote, "Perfect");
    }

    #[test]
    fn embedded_psych_quotes_match_the_previous_defaults() {
        // Use the embedded list directly: an install with `Psych Quotes.txt`
        // in assets legitimately loads the longer JS Engine list instead.
        let quotes = quotes_from_pairs(builtin_quotes("Psych Quotes").expect("embedded quotes"));
        assert_eq!(quotes.len(), PSYCH_QUOTES.len());
        for (percent, expected) in [
            (0.0, "You Suck!"),
            (0.2, "Shit"),
            (0.4, "Bad"),
            (0.5, "Bruh"),
            (0.6, "Meh"),
            (0.69, "Nice"),
            (0.7, "Good"),
            (0.8, "Great"),
            (0.9, "Sick!"),
            (1.0, "Perfect!!"),
        ] {
            assert_eq!(rating_name_for_quotes(&quotes, percent), expected);
            assert_eq!(default_rating_name(percent), expected);
        }
    }

    #[test]
    fn built_in_quote_sets_are_always_offered() {
        let sets = available_quote_sets();
        for expected in ["Psych Quotes", "Quotes", "Letters", "Kade", "Brainrot"] {
            assert!(sets.iter().any(|set| set == expected), "missing {expected}");
        }
    }
}
