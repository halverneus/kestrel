//! Turning the settings' free text into vocabulary and replacements, and
//! applying replacements to what Whisper heard.

use crate::config::Replacement;

/// One word or name per line (commas also accepted).
pub fn parse_vocabulary(s: &str) -> Vec<String> {
    s.split(['\n', ','])
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

pub fn format_vocabulary(words: &[String]) -> String {
    words.join("\n")
}

/// One per line: `heard -> typed` (also accepts → or =).
pub fn parse_replacements(s: &str) -> Vec<Replacement> {
    s.lines()
        .filter_map(|line| {
            let (from, to) = ["->", "→", "="].iter().find_map(|sep| line.split_once(sep))?;
            let (from, to) = (from.trim(), to.trim());
            (!from.is_empty()).then(|| Replacement { from: from.into(), to: to.into() })
        })
        .collect()
}

pub fn format_replacements(reps: &[Replacement]) -> String {
    reps.iter().map(|r| format!("{} -> {}", r.from, r.to)).collect::<Vec<_>>().join("\n")
}

/// The prompt Whisper sees: the vocabulary, then what was said so far.
///
/// The list goes in twice. Measured with base.en on "My son Cross is doing
/// his homework" (the name is pronounced like "cross"): one mention of
/// "Krahs" left it as "Cross"; two flipped it to "Krahs", and adding other
/// names to the list didn't weaken that or disturb unrelated speech.
pub fn whisper_prompt(vocabulary: &[String], context: &str) -> String {
    let mut p = String::new();
    if !vocabulary.is_empty() {
        let list = vocabulary.join(", ");
        p.push_str(&format!("{list}, {list}. "));
    }
    p.push_str(context.trim());
    p.trim().to_string()
}

/// Replace whole-word, case-insensitive matches. "Cross" and "cross" both
/// become the replacement; "crossing" and "across" are left alone.
pub fn apply_replacements(text: &str, reps: &[Replacement]) -> String {
    let mut out: Vec<char> = text.chars().collect();
    for r in reps {
        let from: Vec<char> = r.from.chars().collect();
        if from.is_empty() {
            continue;
        }
        let to: Vec<char> = r.to.chars().collect();
        let mut i = 0;
        while i + from.len() <= out.len() {
            let matches = out[i..i + from.len()]
                .iter()
                .zip(&from)
                .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()));
            let starts_word = i == 0 || !out[i - 1].is_alphanumeric();
            let ends_word = i + from.len() == out.len() || !out[i + from.len()].is_alphanumeric();
            if matches && starts_word && ends_word {
                out.splice(i..i + from.len(), to.iter().copied());
                i += to.len().max(1);
            } else {
                i += 1;
            }
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rep(from: &str, to: &str) -> Replacement {
        Replacement { from: from.into(), to: to.into() }
    }

    #[test]
    fn replaces_whole_words_in_any_case() {
        let reps = [rep("Cross", "Krahs")];
        assert_eq!(apply_replacements("My son Cross is ten.", &reps), "My son Krahs is ten.");
        assert_eq!(apply_replacements("cross, are you up?", &reps), "Krahs, are you up?");
    }

    #[test]
    fn leaves_words_that_merely_contain_it() {
        let reps = [rep("cross", "Krahs")];
        assert_eq!(apply_replacements("We walked across the crossing.", &reps), "We walked across the crossing.");
    }

    #[test]
    fn multi_word_phrases_and_empty_targets() {
        let reps = [rep("new line", "\n"), rep("um", "")];
        assert_eq!(apply_replacements("first new line second", &reps), "first \n second");
        assert_eq!(apply_replacements("um hello", &reps), " hello");
    }

    #[test]
    fn parses_settings_text() {
        assert_eq!(parse_vocabulary("Krahs\n Nicole, Raquel\n\n"), vec!["Krahs", "Nicole", "Raquel"]);
        assert_eq!(
            parse_replacements("Cross -> Krahs\nwife → Wyf\nbad line\n"),
            vec![rep("Cross", "Krahs"), rep("wife", "Wyf")]
        );
        assert_eq!(parse_replacements(&format_replacements(&[rep("a", "b")])), vec![rep("a", "b")]);
    }

    #[test]
    fn prompt_puts_vocabulary_first() {
        assert_eq!(whisper_prompt(&["Krahs".into()], "Hello there."), "Krahs, Krahs. Hello there.");
        assert_eq!(whisper_prompt(&[], ""), "");
    }
}
