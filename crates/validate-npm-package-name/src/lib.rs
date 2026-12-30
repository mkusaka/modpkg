//! Port of npm/validate-npm-package-name's lib/index.js (ISC, see LICENSE).

mod builtins;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Validation {
    pub valid_for_new_packages: bool,
    pub valid_for_old_packages: bool,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

/// Preserve JS's distinction between a missing property, null and non-string input.
#[derive(Debug)]
pub enum Input<'a> {
    Undefined,
    Null,
    NonString,
    Name(&'a str),
}

/// Exact membership in Node's builtinModules. Package name validation
/// separately lowercases its input before checking for a conflict.
pub fn is_builtin_module(name: &str) -> bool {
    builtins::MODULES.binary_search(&name).is_ok()
}

pub fn validate(name: &str) -> Validation {
    validate_input(Input::Name(name))
}

fn url_friendly(part: &str) -> bool {
    part.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b))
}

const PERIOD: &str = "name cannot start with a period";

/// npm-package-arg consumes only validForOldPackages and errors.
/// Keep the same ordered validation without producing unused warnings.
pub fn validate_legacy(name: &str) -> Result<(), Vec<String>> {
    let result = check(Input::Name(name), false);
    if result.valid_for_old_packages {
        Ok(())
    } else {
        Err(result.errors)
    }
}

pub fn validate_input(input: Input<'_>) -> Validation {
    check(input, true)
}

fn check(input: Input<'_>, report_warnings: bool) -> Validation {
    let mut warnings = Vec::new();
    let mut errors = Vec::new();
    let name = match input {
        Input::Name(name) => name,
        _ => {
            let message = match input {
                Input::Null => "name cannot be null",
                Input::Undefined => "name cannot be undefined",
                _ => "name must be a string",
            };
            return done(warnings, vec![message.into()]);
        }
    };

    if name.is_empty() {
        errors.push("name length must be greater than zero".into());
    }
    if name.starts_with('.') {
        errors.push(PERIOD.into());
    }
    if name.starts_with('-') {
        errors.push("name cannot start with a hyphen".into());
    }
    if name.starts_with('_') {
        errors.push("name cannot start with an underscore".into());
    }
    // ECMAScript trim excludes NEXT LINE and includes the byte order mark.
    if name.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())) != name
    {
        errors.push("name cannot contain leading or trailing spaces".into());
    }
    // Neither reserved spelling has a non-ASCII lowercase equivalent.
    // Registry selectors only need these two comparisons, not a lowercase
    // copy of every package name and non-package input such as a URL.
    for reserved in ["node_modules", "favicon.ico"] {
        if name.eq_ignore_ascii_case(reserved) {
            errors.push(format!("{reserved} is not a valid package name"));
        }
    }
    if report_warnings {
        let folded;
        let lower = if name
            .bytes()
            .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
        {
            name
        } else {
            folded = name.to_lowercase();
            folded.as_str()
        };
        if is_builtin_module(lower) {
            warnings.push(format!("{name} is a core module name"));
        }
        if name.len() > 214 && name.encode_utf16().count() > 214 {
            warnings.push("name can no longer contain more than 214 characters".into());
        }
        if lower != name {
            warnings.push("name can no longer contain capital letters".into());
        }
        if name
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .contains(['~', '\'', '!', '(', ')', '*'])
        {
            warnings.push(r#"name can no longer contain special characters ("~'!()*")"#.into());
        }
    }
    if !url_friendly(name) {
        let scoped = name
            .strip_prefix('@')
            .and_then(|s| s.split_once('/'))
            .filter(|(scope, pkg)| !scope.is_empty() && !pkg.is_empty() && !pkg.contains('/'));
        if let Some((scope, pkg)) = scoped {
            if pkg.starts_with('.') {
                errors.push(PERIOD.into());
            }
            if url_friendly(scope) && url_friendly(pkg) {
                return done(warnings, errors);
            }
        } else if !name.contains('/') && name.starts_with('.') {
            // The upstream optional scope pattern also matches unscoped names.
            errors.push(PERIOD.into());
        }
        errors.push("name can only contain URL-friendly characters".into());
    }
    done(warnings, errors)
}

// npm/cli 7acc3775 npm-package-arg/lib/npa.js checks validForOldPackages
// both when recognizing a bare name and when setting a named request.
#[test]
fn legacy_checks_skip_warnings_but_preserve_all_errors_in_order() {
    for name in ["HTTP", "fs", "@scope/Name!", "mixed~case"] {
        let result = validate(name);
        assert!(result.valid_for_old_packages);
        assert!(!result.warnings.is_empty());
        assert!(validate_legacy(name).is_ok());
    }
    for name in ["", " .", ".bad name", "@a/.pkg", "node_modules", "-x"] {
        let errors = validate_legacy(name).unwrap_err();
        assert_eq!(errors, validate(name).errors);
    }
}

// npm/cli 7acc3775 validate-npm-package-name/lib/index.js checks the
// exclusion list independently of warnings for capital letters.
#[test]
fn legacy_reserved_names_keep_the_lowercase_diagnostic() {
    for reserved in ["node_modules", "favicon.ico"] {
        let name = reserved.to_ascii_uppercase();
        let expected = format!("{reserved} is not a valid package name");
        let full = validate(&name);
        assert_eq!(full.errors, [expected]);
        assert_eq!(
            full.warnings,
            ["name can no longer contain capital letters"]
        );
        assert_eq!(validate_legacy(&name).unwrap_err(), full.errors);
    }
    let errors = validate_legacy("favİcon.ico").unwrap_err();
    assert_eq!(errors, ["name can only contain URL-friendly characters"]);
}

// npm/cli 7acc3775 validate-npm-package-name/lib/index.js tests
// builtin membership on the lowercase spelling and length in UTF-16.
#[test]
fn builtin_membership_and_length_warnings_match_javascript() {
    assert!(builtins::MODULES.windows(2).all(|w| w[0] < w[1]));
    for &name in builtins::MODULES {
        assert!(is_builtin_module(name), "{name}");
        let upper = name.to_ascii_uppercase();
        assert!(!is_builtin_module(&upper));
        let warning = format!("{upper} is a core module name");
        assert!(validate(&upper).warnings.contains(&warning));
    }
    assert!(validate("@scope/http").warnings.is_empty());
    assert!(validate(&"🌱".repeat(107)).warnings.is_empty());
    let too_long = format!("{}a", "🌱".repeat(107));
    assert_eq!(
        validate(&too_long).warnings,
        ["name can no longer contain more than 214 characters"]
    );
    let unusual = validate("Kite");
    assert_eq!(
        unusual.warnings,
        ["name can no longer contain capital letters"]
    );
}

fn done(warnings: Vec<String>, errors: Vec<String>) -> Validation {
    Validation {
        valid_for_new_packages: errors.is_empty() && warnings.is_empty(),
        valid_for_old_packages: errors.is_empty(),
        warnings,
        errors,
    }
}
