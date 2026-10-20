//! Validation of `meta.yaml` files.
//!
//! `rovue check` and the editor linter must never disagree, so this module is
//! the single source of truth for what a bad `meta.yaml` is: it depends only on
//! the YAML parser and the reflection database, never on an editor.
//!
//! Every property name, class name and suggestion here comes from the
//! reflection database. Nothing in this file hardcodes a Roblox class, a
//! property or a service name, so a new Studio release needs no change here.

use crate::diagnostics::Diagnostic;
use crate::reflection::ReflectionEngine;
use crate::yaml::MetaFile;
use std::collections::HashSet;

/// Highest edit distance still worth suggesting as a typo fix.
const SUGGESTION_DISTANCE: usize = 2;

/// Validate one `meta.yaml` document.
///
/// `path` is the path reported in diagnostics (project-relative, `/` separators).
/// The list is sorted by anchor then code so repeated runs and the editor's
/// squiggles are stable.
pub fn validate_meta_text(path: &str, text: &str) -> Vec<Diagnostic> {
    let meta = match MetaFile::parse(text) {
        Ok(meta) => meta,
        Err(error) => {
            return vec![Diagnostic::error(
                "RV015",
                path,
                format!("Could not parse this meta.yaml: {error}"),
            )
            .with_anchor("ClassName")];
        }
    };

    // `MetaFile::parse` reads an empty document as `ClassName: Folder` on
    // purpose, so an empty stub is a hint rather than a broken file.
    if text.trim().is_empty() {
        return vec![Diagnostic::info(
            "RV014",
            path,
            "This meta.yaml is empty. Rovue reads it as ClassName: Folder; add ClassName: Folder to make that explicit.",
        )
        .with_anchor("ClassName")];
    }

    let mut diagnostics = Vec::new();

    let Some(declared) = declared_class_name(text) else {
        // Without a class there is nothing to validate properties against.
        diagnostics.push(
            Diagnostic::error(
                "RV014",
                path,
                "ClassName is required: add ClassName: <Class> at the top of the file.",
            )
            .with_anchor("ClassName"),
        );
        return sorted(diagnostics);
    };

    match ReflectionEngine::validate_and_canonicalize_class_name(&declared, false) {
        Ok(canonical) if canonical != declared => {
            // The class exists, only the spelling differs. The project still
            // builds, so this is a style warning rather than a failure.
            diagnostics.push(
                Diagnostic::warning(
                    "RV014",
                    path,
                    format!(
                        "ClassName '{declared}' is written '{canonical}' in the reflection database."
                    ),
                )
                .with_anchor(&declared),
            );
        }
        Ok(_) => {}
        Err(_) => {
            // `is_valid_class_name` fails open when the database cannot be
            // loaded, so a database problem can never be reported as a typo.
            let message = if ReflectionEngine::is_valid_class_name(&declared) {
                format!("ClassName '{declared}' is not accepted by the reflection database.")
            } else {
                format!("Unknown ClassName '{declared}': it is not in the reflection database.")
            };
            diagnostics.push(Diagnostic::error("RV014", path, message).with_anchor(&declared));
            return sorted(diagnostics);
        }
    }

    // An empty valid-property set means the reflection database is unavailable;
    // reporting every property as unknown would be worse than staying silent.
    let valid = ReflectionEngine::get_valid_properties_for_class(&meta.class_name);
    if !valid.is_empty() {
        let valid_lower: HashSet<String> = valid.iter().map(|name| name.to_lowercase()).collect();
        for key in meta.properties.keys() {
            if valid_lower.contains(&key.to_lowercase()) {
                continue;
            }
            let message = match suggestion_for(key, &valid) {
                Some(suggestion) => format!(
                    "Unknown property '{key}' for ClassName '{}'. Did you mean '{suggestion}'?",
                    meta.class_name
                ),
                None => format!(
                    "Unknown property '{key}' for ClassName '{}'.",
                    meta.class_name
                ),
            };
            diagnostics.push(Diagnostic::error("RV016", path, message).with_anchor(key));
        }
    }

    sorted(diagnostics)
}

/// The `ClassName` actually written in the document, when it is a non-empty
/// string. `MetaFile::parse` substitutes `Folder` for a missing or non-string
/// value, which is exactly the case a user has to be told about.
fn declared_class_name(text: &str) -> Option<String> {
    let value: serde_yaml::Value = serde_yaml::from_str(text).ok()?;
    let serde_yaml::Value::Mapping(map) = value else {
        return None;
    };

    for (key, value) in map {
        if key.as_str() == Some("ClassName") {
            let name = value.as_str()?.trim();
            return if name.is_empty() {
                None
            } else {
                Some(name.to_string())
            };
        }
    }
    None
}

/// The closest known property name, when one is close enough to be a typo.
fn suggestion_for(key: &str, valid: &HashSet<String>) -> Option<String> {
    let needle = key.to_lowercase();
    let mut best: Option<(usize, &String)> = None;

    for candidate in valid {
        let lowered = candidate.to_lowercase();
        if lowered.len().abs_diff(needle.len()) > SUGGESTION_DISTANCE {
            continue;
        }
        let distance = edit_distance(&needle, &lowered);
        if distance == 0 || distance > SUGGESTION_DISTANCE {
            continue;
        }
        let is_better = match best {
            None => true,
            Some((best_distance, best_candidate)) => {
                distance < best_distance
                    || (distance == best_distance && candidate.as_str() < best_candidate.as_str())
            }
        };
        if is_better {
            best = Some((distance, candidate));
        }
    }

    best.map(|(_, candidate)| candidate.clone())
}

/// Levenshtein distance, iterative and allocation-light: both inputs are short
/// property names.
fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.is_empty() {
        return right.len();
    }
    if right.is_empty() {
        return left.len();
    }

    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0usize; right.len() + 1];

    for (i, left_char) in left.iter().enumerate() {
        current[0] = i + 1;
        for (j, right_char) in right.iter().enumerate() {
            let substitution = previous[j] + usize::from(left_char != right_char);
            current[j + 1] = substitution.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }

    previous[right.len()]
}

fn sorted(mut diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    diagnostics.sort_by(|left, right| {
        left.anchor
            .cmp(&right.anchor)
            .then_with(|| left.code.cmp(&right.code))
            .then_with(|| left.message.cmp(&right.message))
    });
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Severity;

    const VALID_PART: &str = "ClassName: Part\nProperties:\n  Anchored: true\n  Size: [4, 1, 2]\n";

    #[test]
    fn valid_part_file_has_no_diagnostics() {
        assert!(validate_meta_text("src/Part/meta.yaml", VALID_PART).is_empty());
    }

    #[test]
    fn missing_class_name_is_an_error() {
        let diagnostics =
            validate_meta_text("src/Part/meta.yaml", "Properties:\n  Anchored: true\n");

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "RV014");
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert_eq!(
            diagnostics[0].message,
            "ClassName is required: add ClassName: <Class> at the top of the file."
        );
        assert_eq!(diagnostics[0].anchor.as_deref(), Some("ClassName"));
        assert_eq!(diagnostics[0].path, "src/Part/meta.yaml");
    }

    #[test]
    fn unknown_property_suggests_the_closest_valid_name() {
        let diagnostics = validate_meta_text(
            "src/Part/meta.yaml",
            "ClassName: Part\nProperties:\n  Anchorred: true\n",
        );

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "RV016");
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert_eq!(diagnostics[0].anchor.as_deref(), Some("Anchorred"));
        assert!(
            diagnostics[0].message.contains("Did you mean 'Anchored'?"),
            "expected a suggestion, got: {}",
            diagnostics[0].message
        );
    }

    #[test]
    fn a_property_with_no_close_match_gets_no_suggestion() {
        let diagnostics = validate_meta_text(
            "src/Part/meta.yaml",
            "ClassName: Part\nProperties:\n  Zzzz: 1\n",
        );

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "RV016");
        assert!(!diagnostics[0].message.contains("Did you mean"));
    }

    #[test]
    fn unknown_class_name_is_a_single_error() {
        let diagnostics = validate_meta_text(
            "src/X/meta.yaml",
            "ClassName: NotARealClass\nProperties:\n  Anchored: true\n",
        );

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "RV014");
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert_eq!(diagnostics[0].anchor.as_deref(), Some("NotARealClass"));
    }

    #[test]
    fn invalid_yaml_is_reported_as_rv015() {
        let diagnostics = validate_meta_text(
            "src/X/meta.yaml",
            "ClassName: Part\nProperties:\n  Size: [1, 2\n",
        );

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "RV015");
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert_eq!(diagnostics[0].anchor.as_deref(), Some("ClassName"));
    }

    #[test]
    fn diagnostics_are_sorted_by_anchor_then_code() {
        let diagnostics = validate_meta_text(
            "src/Part/meta.yaml",
            "ClassName: Part\nProperties:\n  Zzzz: 1\n  Anchorred: true\n",
        );

        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].anchor.as_deref(), Some("Anchorred"));
        assert_eq!(diagnostics[1].anchor.as_deref(), Some("Zzzz"));
    }

    #[test]
    fn an_empty_file_is_a_hint_rather_than_an_error() {
        let diagnostics = validate_meta_text("src/Part/meta.yaml", "\n  \n");

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "RV014");
        assert_eq!(diagnostics[0].severity, Severity::Info);
    }

    #[test]
    fn a_case_difference_is_a_warning_not_an_error() {
        let diagnostics = validate_meta_text("src/Part/meta.yaml", "ClassName: part\n");

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "RV014");
        assert_eq!(diagnostics[0].severity, Severity::Warning);
        assert!(
            diagnostics[0].message.contains("'Part'"),
            "expected the canonical spelling, got: {}",
            diagnostics[0].message
        );
    }

    #[test]
    fn a_valid_class_with_no_properties_has_no_diagnostics() {
        assert!(validate_meta_text("src/F/meta.yaml", "ClassName: Folder\n").is_empty());
    }
}
