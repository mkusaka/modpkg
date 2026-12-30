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
    builtins::MODULES.contains(&name)
}

pub fn validate(name: &str) -> Validation {
    validate_input(Input::Name(name))
}

fn url_friendly(part: &str) -> bool {
    part.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b))
}

const PERIOD: &str = "name cannot start with a period";

pub fn validate_input(input: Input<'_>) -> Validation {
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
    let lower = name.to_lowercase();
    if matches!(lower.as_str(), "node_modules" | "favicon.ico") {
        errors.push(format!("{lower} is not a valid package name"));
    }
    if is_builtin_module(&lower) {
        warnings.push(format!("{name} is a core module name"));
    }
    if name.encode_utf16().count() > 214 {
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

fn done(warnings: Vec<String>, errors: Vec<String>) -> Validation {
    Validation {
        valid_for_new_packages: errors.is_empty() && warnings.is_empty(),
        valid_for_old_packages: errors.is_empty(),
        warnings,
        errors,
    }
}
