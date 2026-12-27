//! Whitespace position classification and alignment rewards.

use crate::lcs::token_is_ws;

/// Position-based classification of whitespace tokens within a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WhitespaceKind {
    /// Leading whitespace (indentation).
    Leading,
    /// Internal whitespace separating tokens within code or prose.
    Internal,
    /// Trailing whitespace at the line boundary.
    Trailing,
}

impl WhitespaceKind {
    /// Semantic token weight used in subword similarity calculations.
    ///
    /// - `Leading`: Indentation depth weighted at ~1 unit per 4-space indent
    ///   level (minimum 1.0).
    /// - `Internal`: Full character weight as an intra-line structural token
    ///   separator.
    /// - `Trailing`: Zero weight as it carries zero semantic value.
    #[inline]
    pub fn token_weight(&self, char_count: usize) -> f64 {
        match self {
            WhitespaceKind::Leading => ((char_count as f64) * 0.25).max(1.0),
            WhitespaceKind::Internal => char_count as f64,
            WhitespaceKind::Trailing => 0.0,
        }
    }

    /// Gotoh sequence alignment match reward.
    ///
    /// - `Leading`: Standard indentation match reward (2).
    /// - `Internal`: Standard whitespace separator match reward (2).
    /// - `Trailing`: Zero reward so trailing whitespace never latches or
    ///   distorts alignment.
    #[inline]
    pub fn match_reward(&self) -> i32 {
        match self {
            WhitespaceKind::Leading => 2,
            WhitespaceKind::Internal => 2,
            WhitespaceKind::Trailing => 0,
        }
    }
}

/// Classifies a whitespace token at `idx` in `tokens` into its position-based
/// role: leading (indentation), internal (token separator), or trailing
/// whitespace.
///
/// Precondition: `idx < tokens.len()` and `token_is_ws(tokens[idx])`.
pub fn classify_whitespace(tokens: &[&str], idx: usize) -> WhitespaceKind {
    assert!(
        idx < tokens.len(),
        "token index out of bounds: {} >= {}",
        idx,
        tokens.len()
    );
    assert!(
        token_is_ws(tokens[idx]),
        "expected whitespace token at index {}, got {:?}",
        idx,
        tokens[idx]
    );

    let is_leading = tokens[..idx].iter().all(|t| token_is_ws(t));
    let has_non_ws_after = tokens[idx + 1..].iter().any(|t| !token_is_ws(t));

    if is_leading {
        WhitespaceKind::Leading
    } else if !has_non_ws_after {
        WhitespaceKind::Trailing
    } else {
        WhitespaceKind::Internal
    }
}

/// Returns the `WhitespaceKind` if the token at `idx` is whitespace, or `None`
/// otherwise.
pub fn classify_token_whitespace(tokens: &[&str], idx: usize) -> Option<WhitespaceKind> {
    if idx < tokens.len() && token_is_ws(tokens[idx]) {
        Some(classify_whitespace(tokens, idx))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lcs::tokenize_line;

    #[test]
    fn test_classify_whitespace_roles() {
        // Leading, internal, and trailing in a single line:
        // "    let   x   =   1;   "
        let tokens: Vec<&str> = tokenize_line("    let   x   =   1;   ").collect();
        // tokens: ["    ", "let", "   ", "x", "   ", "=", "   ", "1", ";", "
        // "]
        assert_eq!(classify_whitespace(&tokens, 0), WhitespaceKind::Leading);
        assert_eq!(classify_whitespace(&tokens, 2), WhitespaceKind::Internal);
        assert_eq!(classify_whitespace(&tokens, 4), WhitespaceKind::Internal);
        assert_eq!(classify_whitespace(&tokens, 6), WhitespaceKind::Internal);
        assert_eq!(
            classify_whitespace(&tokens, tokens.len() - 1),
            WhitespaceKind::Trailing
        );

        // Multi-token leading whitespace (e.g. tabs and spaces):
        let multi_lead: Vec<&str> = vec!["\t", "    ", "foo"];
        assert_eq!(classify_whitespace(&multi_lead, 0), WhitespaceKind::Leading);
        assert_eq!(classify_whitespace(&multi_lead, 1), WhitespaceKind::Leading);

        // Multi-token trailing whitespace:
        let multi_trail: Vec<&str> = vec!["foo", "  ", "\t"];
        assert_eq!(
            classify_whitespace(&multi_trail, 1),
            WhitespaceKind::Trailing
        );
        assert_eq!(
            classify_whitespace(&multi_trail, 2),
            WhitespaceKind::Trailing
        );

        // Line with solely whitespace:
        let all_ws_single: Vec<&str> = vec!["    "];
        assert_eq!(
            classify_whitespace(&all_ws_single, 0),
            WhitespaceKind::Leading
        );
        let all_ws_multi: Vec<&str> = vec!["  ", "\t", " "];
        assert_eq!(
            classify_whitespace(&all_ws_multi, 0),
            WhitespaceKind::Leading
        );
        assert_eq!(
            classify_whitespace(&all_ws_multi, 1),
            WhitespaceKind::Leading
        );
        assert_eq!(
            classify_whitespace(&all_ws_multi, 2),
            WhitespaceKind::Leading
        );
    }

    #[test]
    fn test_classify_token_whitespace() {
        let tokens: Vec<&str> = tokenize_line("  let x; ").collect();
        assert_eq!(
            classify_token_whitespace(&tokens, 0),
            Some(WhitespaceKind::Leading)
        );
        assert_eq!(classify_token_whitespace(&tokens, 1), None); // "let"
        assert_eq!(
            classify_token_whitespace(&tokens, 2),
            Some(WhitespaceKind::Internal)
        );
        assert_eq!(classify_token_whitespace(&tokens, 3), None); // "x"
        assert_eq!(classify_token_whitespace(&tokens, 4), None); // ";"
        assert_eq!(
            classify_token_whitespace(&tokens, 5),
            Some(WhitespaceKind::Trailing)
        );
        assert_eq!(classify_token_whitespace(&tokens, 99), None); // out of bounds
    }

    #[test]
    fn test_whitespace_kind_weights_and_rewards() {
        // Leading: 1 unit per ~4 spaces, minimum 1.0
        assert_eq!(WhitespaceKind::Leading.token_weight(1), 1.0);
        assert_eq!(WhitespaceKind::Leading.token_weight(4), 1.0);
        assert_eq!(WhitespaceKind::Leading.token_weight(8), 2.0);
        assert_eq!(WhitespaceKind::Leading.token_weight(44), 11.0);

        // Internal: full character count
        assert_eq!(WhitespaceKind::Internal.token_weight(1), 1.0);
        assert_eq!(WhitespaceKind::Internal.token_weight(4), 4.0);
        assert_eq!(WhitespaceKind::Internal.token_weight(10), 10.0);

        // Trailing: zero weight
        assert_eq!(WhitespaceKind::Trailing.token_weight(1), 0.0);
        assert_eq!(WhitespaceKind::Trailing.token_weight(20), 0.0);

        // Match rewards
        assert_eq!(WhitespaceKind::Leading.match_reward(), 2);
        assert_eq!(WhitespaceKind::Internal.match_reward(), 2);
        assert_eq!(WhitespaceKind::Trailing.match_reward(), 0);
    }

    #[test]
    #[should_panic(expected = "token index out of bounds")]
    fn test_classify_whitespace_out_of_bounds() {
        let tokens: Vec<&str> = vec![" "];
        classify_whitespace(&tokens, 5);
    }

    #[test]
    #[should_panic(expected = "expected whitespace token")]
    fn test_classify_whitespace_non_ws() {
        let tokens: Vec<&str> = vec!["let"];
        classify_whitespace(&tokens, 0);
    }
}
