//! Pure glob matching for `rovue.yaml` patterns.
//!
//! The dialect is deliberately small and documented in
//! `docs/plan-sync-schema-and-dx.md` (§6.1). Matching runs on
//! **workspace-relative disk paths** with `/` separators and no leading `./`,
//! is case-sensitive and deterministic, and never touches the filesystem.
//!
//! | Token            | Meaning                                     |
//! |------------------|---------------------------------------------|
//! | `*`              | any run of characters except `/`            |
//! | `?`              | one character except `/`                    |
//! | `**`             | zero or more whole path segments            |
//! | `{a,b}`          | alternation (may nest one level)            |
//! | `[abc]`, `[a-z]` | character class                             |
//! | `[!abc]`         | negated character class                     |
//! | trailing `/`     | the directory itself and everything under it |
//!
//! Anything else is a literal character.

/// Returns true when `pattern` matches `path`.
///
/// Both inputs use `/` separators. An empty pattern matches nothing.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    if pattern.is_empty() {
        return false;
    }

    let pattern = normalize(pattern);
    let path = normalize(path);

    // A trailing `/` means "this directory and everything below it".
    if pattern.ends_with('/') {
        let dir = pattern.trim_end_matches('/');
        if dir.is_empty() {
            return true;
        }
        return path == dir || path.starts_with(&format!("{dir}/"));
    }

    match_pattern(pattern.as_bytes(), path.as_bytes())
}

/// Returns true when any pattern matches `path`.
pub fn matches_any(patterns: &[String], path: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| glob_match(pattern.trim(), path))
}

/// gitignore-style evaluation: the last matching pattern wins, and a pattern
/// prefixed with `!` negates a previous match.
///
/// Returns true when the path ends up matched (and therefore excluded, in the
/// way `.gitignore` semantics are used here).
pub fn matches_with_negation(patterns: &[String], path: &str) -> bool {
    let mut matched = false;
    for pattern in patterns {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (negated, body) = match trimmed.strip_prefix('!') {
            Some(rest) => (true, rest.trim()),
            None => (false, trimmed),
        };
        if body.is_empty() {
            continue;
        }
        if glob_match(body, path) {
            matched = !negated;
        }
    }
    matched
}

/// Collapses `\` to `/` and drops a leading `./`.
fn normalize(value: &str) -> String {
    let mut normalized = value.trim().replace('\\', "/");
    while normalized.starts_with("./") {
        normalized.replace_range(0..2, "");
    }
    normalized
}

/// Recursive matcher over byte slices.
fn match_pattern(pattern: &[u8], path: &[u8]) -> bool {
    if pattern.is_empty() {
        return path.is_empty();
    }

    match pattern[0] {
        b'*' => {
            // `**` spans whole segments, including none at all.
            if pattern.get(1) == Some(&b'*') {
                let mut rest = &pattern[2..];
                // `**/` may match zero segments, so the separator is optional.
                let segment_aligned = rest.first() == Some(&b'/');
                if segment_aligned {
                    rest = &rest[1..];
                }
                // A trailing `**` matches whatever is left, including nothing.
                if rest.is_empty() {
                    return true;
                }
                if match_pattern(rest, path) {
                    return true;
                }
                if segment_aligned {
                    for (index, byte) in path.iter().enumerate() {
                        if *byte == b'/' && match_pattern(rest, &path[index + 1..]) {
                            return true;
                        }
                    }
                } else {
                    // `**.tmp` behaves like `*.tmp` with `/` allowed.
                    for index in 0..path.len() {
                        if match_pattern(rest, &path[index..]) {
                            return true;
                        }
                    }
                }
                return false;
            }

            let rest = &pattern[1..];
            if match_pattern(rest, path) {
                return true;
            }
            for (index, byte) in path.iter().enumerate() {
                if *byte == b'/' {
                    break;
                }
                if match_pattern(rest, &path[index + 1..]) {
                    return true;
                }
            }
            false
        }
        b'?' => {
            if path.is_empty() || path[0] == b'/' {
                return false;
            }
            match_pattern(&pattern[1..], &path[1..])
        }
        b'[' => {
            let Some((class, consumed)) = parse_class(&pattern[1..]) else {
                // An unclosed `[` is a literal.
                return !path.is_empty()
                    && path[0] == b'['
                    && match_pattern(&pattern[1..], &path[1..]);
            };
            if path.is_empty() || path[0] == b'/' {
                return false;
            }
            if class.matches(path[0]) {
                match_pattern(&pattern[consumed + 2..], &path[1..])
            } else {
                false
            }
        }
        b'{' => {
            let Some((options, consumed)) = parse_alternation(&pattern[1..]) else {
                return !path.is_empty()
                    && path[0] == b'{'
                    && match_pattern(&pattern[1..], &path[1..]);
            };
            for option in options {
                let mut combined = option;
                combined.extend_from_slice(&pattern[consumed + 2..]);
                if match_pattern(&combined, path) {
                    return true;
                }
            }
            false
        }
        literal => {
            if path.is_empty() || path[0] != literal {
                return false;
            }
            match_pattern(&pattern[1..], &path[1..])
        }
    }
}

struct CharClass {
    negated: bool,
    ranges: Vec<(u8, u8)>,
}

impl CharClass {
    fn matches(&self, byte: u8) -> bool {
        let hit = self
            .ranges
            .iter()
            .any(|(start, end)| (*start..=*end).contains(&byte));
        hit != self.negated
    }
}

/// Parses a `[...]` class body, returning it plus the number of bytes consumed
/// before the closing `]`.
fn parse_class(pattern: &[u8]) -> Option<(CharClass, usize)> {
    let mut index = 0;
    let negated = matches!(pattern.first(), Some(b'!') | Some(b'^'));
    if negated {
        index += 1;
    }

    let mut ranges = Vec::new();
    let start_index = index;
    while index < pattern.len() && (pattern[index] != b']' || index == start_index) {
        let first = pattern[index];
        let is_range = pattern.get(index + 1) == Some(&b'-')
            && pattern.get(index + 2).is_some_and(|byte| *byte != b']');
        if is_range {
            let last = pattern[index + 2];
            ranges.push((first.min(last), first.max(last)));
            index += 3;
        } else {
            ranges.push((first, first));
            index += 1;
        }
    }

    if index >= pattern.len() {
        return None;
    }

    Some((CharClass { negated, ranges }, index))
}

/// Parses a `{a,b}` body at nesting depth one, returning the options plus the
/// number of bytes consumed before the closing `}`.
fn parse_alternation(pattern: &[u8]) -> Option<(Vec<Vec<u8>>, usize)> {
    let mut index = 0;
    let mut depth = 0usize;
    let mut options = vec![Vec::new()];

    while index < pattern.len() {
        match pattern[index] {
            b'{' => {
                depth += 1;
                options.last_mut()?.push(b'{');
                index += 1;
            }
            b'}' if depth == 0 => return Some((options, index)),
            b'}' => {
                depth -= 1;
                options.last_mut()?.push(b'}');
                index += 1;
            }
            b',' if depth == 0 => {
                options.push(Vec::new());
                index += 1;
            }
            byte => {
                options.last_mut()?.push(byte);
                index += 1;
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_matches_only_itself() {
        assert!(glob_match("src/main.luau", "src/main.luau"));
        assert!(!glob_match("src/main.luau", "src/main.luaux"));
        assert!(!glob_match("src/main.luau", "src/other.luau"));
    }

    #[test]
    fn empty_pattern_matches_nothing() {
        assert!(!glob_match("", "src/main.luau"));
        assert!(!glob_match("", ""));
    }

    #[test]
    fn single_star_does_not_cross_separators() {
        assert!(glob_match("src/*.luau", "src/main.luau"));
        assert!(!glob_match("src/*.luau", "src/nested/main.luau"));
        assert!(glob_match("*.tmp", "scratch.tmp"));
        assert!(!glob_match("*.tmp", "build/scratch.tmp"));
    }

    #[test]
    fn double_star_spans_whole_segments_and_none() {
        assert!(glob_match("**/*.tmp", "scratch.tmp"));
        assert!(glob_match("**/*.tmp", "a/b/scratch.tmp"));
        assert!(glob_match("src/**", "src/main.luau"));
        assert!(glob_match("src/**", "src/a/b/main.luau"));
        assert!(glob_match("src/**/*.spec.luau", "src/a/b/x.spec.luau"));
        assert!(glob_match("src/**/*.spec.luau", "src/x.spec.luau"));
        assert!(!glob_match("**/*.tmp", "scratch.luau"));
    }

    #[test]
    fn question_mark_matches_one_single_character() {
        assert!(glob_match("src/?.luau", "src/a.luau"));
        assert!(!glob_match("src/?.luau", "src/ab.luau"));
        assert!(!glob_match("src/?.luau", "src//.luau"));
    }

    #[test]
    fn alternation_lists_options() {
        assert!(glob_match("src/*.{luau,lua}", "src/main.luau"));
        assert!(glob_match("src/*.{luau,lua}", "src/main.lua"));
        assert!(!glob_match("src/*.{luau,lua}", "src/main.luaux"));
        assert!(glob_match("{src,gen}/api/**", "gen/api/v1.luau"));
    }

    #[test]
    fn character_classes_include_and_negate() {
        assert!(glob_match("src/[abc].luau", "src/a.luau"));
        assert!(!glob_match("src/[abc].luau", "src/z.luau"));
        assert!(glob_match("src/[a-c].luau", "src/b.luau"));
        assert!(glob_match("src/[!abc].luau", "src/z.luau"));
        assert!(!glob_match("src/[!abc].luau", "src/a.luau"));
    }

    #[test]
    fn trailing_slash_matches_the_directory_and_its_contents() {
        assert!(glob_match("src/_scratch/", "src/_scratch"));
        assert!(glob_match("src/_scratch/", "src/_scratch/notes.luau"));
        assert!(!glob_match("src/_scratch/", "src/_scratchy/notes.luau"));
    }

    #[test]
    fn negation_uses_last_match_wins() {
        let patterns = vec!["src/**".to_string(), "!src/keep.luau".to_string()];
        assert!(matches_with_negation(&patterns, "src/drop.luau"));
        assert!(!matches_with_negation(&patterns, "src/keep.luau"));

        let reversed = vec!["!src/keep.luau".to_string(), "src/**".to_string()];
        assert!(matches_with_negation(&reversed, "src/keep.luau"));
    }

    #[test]
    fn matches_any_short_circuits_across_patterns() {
        let patterns = vec!["**/.DS_Store".to_string(), "**/*.tmp".to_string()];
        assert!(matches_any(&patterns, "a/.DS_Store"));
        assert!(matches_any(&patterns, "b/c.tmp"));
        assert!(!matches_any(&patterns, "b/c.luau"));
        assert!(!matches_any(&[], "b/c.luau"));
    }

    #[test]
    fn windows_separators_and_dot_slash_are_normalized() {
        assert!(glob_match("src/**/*.luau", "src\\shared\\init.luau"));
        assert!(glob_match("./src/*.luau", "src/main.luau"));
    }

    #[test]
    fn patterns_without_wildcards_match_a_directory_prefix_when_trailing_slash() {
        assert!(glob_match("vendor/models/", "vendor/models/part.rbxm"));
        assert!(!glob_match("vendor/models", "vendor/models/part.rbxm"));
        assert!(glob_match("vendor/models", "vendor/models"));
    }
}
