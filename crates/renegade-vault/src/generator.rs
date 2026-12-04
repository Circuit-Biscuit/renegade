//! The password generator (docs/specs/site-data-and-vault.md, "Saving"): offered on sign-up and
//! change-password fields, strong by default, its length and character classes set in Settings.

use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";
/// Symbols most sites take: no quotes, backslash, angle brackets or space.
const SYMBOLS: &str = "!#$%&*+-.:=?@^_~";

/// The lengths Settings allows.
pub const LENGTHS: std::ops::RangeInclusive<usize> = 8..=64;

/// What a suggested password is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub length: usize,
    pub lower: bool,
    pub upper: bool,
    pub digits: bool,
    pub symbols: bool,
}

impl Default for Recipe {
    /// 20 characters of all four classes (78 characters): about 125 bits.
    fn default() -> Self {
        Self {
            length: 20,
            lower: true,
            upper: true,
            digits: true,
            symbols: true,
        }
    }
}

impl Recipe {
    /// A recipe as Settings gives it: the length within [`LENGTHS`] and at least one class, or
    /// `None`.
    pub fn new(
        length: usize,
        lower: bool,
        upper: bool,
        digits: bool,
        symbols: bool,
    ) -> Option<Self> {
        let recipe = Self {
            length,
            lower,
            upper,
            digits,
            symbols,
        };
        (LENGTHS.contains(&length) && !recipe.classes().is_empty()).then_some(recipe)
    }

    /// As the setting keeps it: `20 lower upper digits symbols`.
    pub fn to_text(self) -> String {
        let mut text = self.length.to_string();
        for (on, name) in [
            (self.lower, "lower"),
            (self.upper, "upper"),
            (self.digits, "digits"),
            (self.symbols, "symbols"),
        ] {
            if on {
                text.push(' ');
                text.push_str(name);
            }
        }
        text
    }

    /// The setting's text read back; the default for anything else.
    pub fn from_text(text: &str) -> Self {
        let mut words = text.split_whitespace();
        let length = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
        let names: Vec<&str> = words.collect();
        let has = |name| names.contains(&name);
        Self::new(
            length,
            has("lower"),
            has("upper"),
            has("digits"),
            has("symbols"),
        )
        .unwrap_or_default()
    }

    fn classes(self) -> Vec<&'static [u8]> {
        [
            (self.lower, LOWER),
            (self.upper, UPPER),
            (self.digits, DIGITS),
            (self.symbols, SYMBOLS),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, set)| set.as_bytes())
        .collect()
    }
}

/// A password made to `recipe`, each character drawn uniformly from all its classes, with every
/// class in it at least once. `None` only if the system's random source fails.
pub fn generate(recipe: Recipe) -> Option<Zeroizing<String>> {
    let recipe = Recipe::new(
        recipe.length,
        recipe.lower,
        recipe.upper,
        recipe.digits,
        recipe.symbols,
    )
    .unwrap_or_default();
    let classes = recipe.classes();
    let all: Vec<u8> = classes.concat();
    let random = SystemRandom::new();
    // Drawn again until every class is in it: a few tries at most for 8 characters of four
    // classes, one nearly always at the default.
    loop {
        let mut password = Zeroizing::new(String::with_capacity(recipe.length));
        for _ in 0..recipe.length {
            password.push(char::from(all[uniform(&random, all.len())?]));
        }
        let complete = (classes.iter()).all(|class| password.bytes().any(|b| class.contains(&b)));
        if complete {
            return Some(password);
        }
    }
}

/// A number below `n` (at most 256), without bias: bytes past the last whole multiple of `n` are
/// drawn again.
fn uniform(random: &SystemRandom, n: usize) -> Option<usize> {
    let limit = 256 - 256 % n;
    loop {
        let mut byte = [0];
        random.fill(&mut byte).ok()?;
        if usize::from(byte[0]) < limit {
            return Some(usize::from(byte[0]) % n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_have_the_length_and_every_class_asked_for() {
        for _ in 0..200 {
            let password = generate(Recipe::default()).unwrap();
            assert_eq!(password.len(), 20);
            for set in [LOWER, UPPER, DIGITS, SYMBOLS] {
                assert!(password.chars().any(|c| set.contains(c)), "{set}");
            }
        }
        let digits = Recipe::new(8, false, false, true, false).unwrap();
        for _ in 0..50 {
            let password = generate(digits).unwrap();
            assert!(password.len() == 8 && password.chars().all(|c| c.is_ascii_digit()));
        }
        assert_ne!(
            *generate(Recipe::default()).unwrap(),
            *generate(Recipe::default()).unwrap()
        );
    }

    #[test]
    fn every_character_comes_up() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            seen.extend(generate(Recipe::default()).unwrap().chars());
        }
        assert_eq!(
            seen.len(),
            LOWER.len() + UPPER.len() + DIGITS.len() + SYMBOLS.len()
        );
    }

    #[test]
    fn recipes_are_checked_and_kept_as_text() {
        assert_eq!(Recipe::new(7, true, true, true, true), None);
        assert_eq!(Recipe::new(65, true, true, true, true), None);
        assert_eq!(Recipe::new(12, false, false, false, false), None);
        let recipe = Recipe::new(32, true, false, true, false).unwrap();
        assert_eq!(recipe.to_text(), "32 lower digits");
        assert_eq!(Recipe::from_text(&recipe.to_text()), recipe);
        assert_eq!(Recipe::from_text("3 lower"), Recipe::default());
        assert_eq!(Recipe::from_text("nonsense"), Recipe::default());
    }
}
