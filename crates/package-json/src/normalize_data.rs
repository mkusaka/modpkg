//! @npmcli/package-json/lib/normalize-data.js and license.js.
use super::js_space;
use modpkg_hosted_git_info::from_url;
use serde_json::{Map, Value, json};
use url::Url;
type Fields = Map<String, Value>;

pub(crate) fn present(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => true,
    }
}

pub(crate) fn description(readme: &str) -> String {
    // extractDescription splits on LF only. CR remains part of an
    // internal line when joining a paragraph that used Windows endings.
    let mut lines = readme.split('\n').skip_while(|line| {
        let text = line.trim_matches(js_space);
        text.is_empty() || text.starts_with('#')
    });
    let Some(first) = lines.next() else {
        return String::new();
    };
    let mut summary = first.trim_start_matches(js_space).to_owned();
    for line in lines.take_while(|line| !line.trim_matches(js_space).is_empty()) {
        summary.push(' ');
        summary.push_str(line);
    }
    summary.truncate(summary.trim_end_matches(js_space).len());
    summary
}

fn person(value: &Value) -> Result<Value, String> {
    let rendered;
    let raw = if let Some(text) = value.as_str() {
        text
    } else {
        if value.is_null() {
            return Err("Cannot read properties of null (reading 'name')".into());
        }
        // stringifyPerson selects the first truthy alias before converting
        // its value to a string. Even an empty array suppresses the fallback.
        let field = |key: &str| value.get(key).filter(|v| present(v));
        let mut text = field("name")
            .map(super::field_label)
            .transpose()?
            .unwrap_or_default()
            .into_owned();
        if let Some(email) = field("email").or_else(|| field("mail")) {
            text.push_str(" <");
            text.push_str(&super::field_label(email)?);
            text.push('>');
        }
        if let Some(url) = field("url").or_else(|| field("web")) {
            text.push_str(" (");
            text.push_str(&super::field_label(url)?);
            text.push(')');
        }
        rendered = text;
        rendered.as_str()
    };
    let mut parsed = json!({});
    let name = raw
        .split(['(', '<'])
        .next()
        .unwrap_or_default()
        .trim_matches(js_space);
    if !name.is_empty() {
        parsed["name"] = name.into();
    }
    for (key, open, close) in [("email", '<', '>'), ("url", '(', ')')] {
        // npm's first nonempty match cannot contain another delimiter.
        let found = raw.split(open).skip(1).find_map(|part| {
            let (value, _) = part.split_once(close)?;
            (!value.is_empty()).then_some(value)
        });
        if let Some(value) = found {
            parsed[key] = value.into();
        }
    }
    Ok(parsed)
}

impl crate::PackageJson {
    /// @npmcli/package-json/lib/license.js, also used by interactive npm init.
    pub fn valid_license(license: &str) -> bool {
        if matches!(license, "UNLICENSED" | "UNLICENCED") {
            return true;
        }
        for prefix in ["SEE LICENSE IN ", "SEE LICENCE IN "] {
            if let Some(path) = license.strip_prefix(prefix) {
                // The single dot in npm's regex excludes JS line terminators.
                return !path.is_empty() && !path.starts_with(['\n', '\r', '\u{2028}', '\u{2029}']);
            }
        }
        license_expression(license)
    }
}

// npm/cli 7acc3775 pins spdx-license-ids 3.0.23 (including deprecated
// IDs) and spdx-exceptions 2.5.0. Keep only the differences from the
// spdx 0.10.9 identifier tables locked here.
fn known_license(id: &str) -> bool {
    const ADDITIONS: &[&str] = &[
        "ALGLIB-Documentation",
        "Advanced-Cryptics-Dictionary",
        "BOLA-1.1",
        "BSD-3-Clause-Tso",
        "BSD-Mark-Modifications",
        "Buddy",
        "CAPEC-tou",
        "ESA-PL-permissive-2.4",
        "ESA-PL-strong-copyleft-2.4",
        "ESA-PL-weak-copyleft-2.4",
        "HPND-SMC",
        "HPND-sell-variant-critical-systems",
        "ISO-permission",
        "MIT-STK",
        "MMPL-1.0.1",
        "NIST-PD-TNT",
        "OSC-1.0",
        "OSSP",
        "OpenMDW-1.0",
        "ParaType-Free-Font-1.3",
        "SGMLUG-PM",
        "TekHVC",
        "UnRAR",
        "Vixie-Cron",
        "WTFNMFPL",
        "WordNet",
        "X11-no-permit-persons",
        "hyphen-bulgarian",
    ];
    const EXCLUSIONS: &[&str] = &[
        "GFDL-1.1-invariants",
        "GFDL-1.1-no-invariants",
        "GFDL-1.2-invariants",
        "GFDL-1.2-no-invariants",
        "GFDL-1.3-invariants",
        "GFDL-1.3-no-invariants",
        "NOASSERTION",
    ];
    if spdx::license_id(id).is_some() {
        !EXCLUSIONS.contains(&id)
    } else {
        ADDITIONS.contains(&id)
    }
}

fn known_exception(id: &str) -> bool {
    const EXCLUSIONS: &[&str] = &[
        "Asterisk-linking-protocols-exception",
        "CGAL-linking-exception",
        "Digia-Qt-LGPL-exception-1.1",
        "GPL-3.0-389-ds-base-exception",
        "Independent-modules-exception",
        "Nokia-Qt-exception-1.1",
        "PCRE2-exception",
        "RRDtool-FLOSS-exception-2.0",
        "erlang-otp-linking-exception",
        "harbour-exception",
        "mxml-exception",
        "polyparse-exception",
        "romic-exception",
    ];
    spdx::exception_id(id).is_some() && !EXCLUSIONS.contains(&id)
}

// npm/cli 7acc3775 spdx-expression-parse/scan.js matches operators
// before identifiers. Only spaces are skipped and '+' must immediately
// follow a license, including a GNU identifier. parse.js allows WITH
// only after a single license. Validation needs no AST or recursion.
fn license_expression(mut source: &str) -> bool {
    let mut depth = 0usize;
    loop {
        source = source.trim_start_matches(' ');
        while let Some(rest) = source.strip_prefix('(') {
            depth += 1;
            source = rest.trim_start_matches(' ');
        }
        let (id, tail) = identifier(source);
        if !known_license(id) {
            return false;
        }
        let rest = tail.strip_prefix('+').unwrap_or(tail);
        source = rest.trim_start_matches(' ');
        if let Some(rest) = operator(source, "WITH") {
            let (exception, tail) = identifier(rest.trim_start_matches(' '));
            if !known_exception(exception) {
                return false;
            }
            source = tail.trim_start_matches(' ');
        }
        while let Some(rest) = source.strip_prefix(')') {
            if depth == 0 {
                return false;
            }
            depth -= 1;
            source = rest.trim_start_matches(' ');
        }
        if source.is_empty() {
            return depth == 0;
        }
        let Some(rest) = operator(source, "OR").or_else(|| operator(source, "AND")) else {
            return false;
        };
        source = rest;
    }
}

fn identifier(source: &str) -> (&str, &str) {
    let end = source
        .bytes()
        .take_while(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
        .count();
    source.split_at(end)
}

fn operator<'a>(source: &'a str, op: &str) -> Option<&'a str> {
    let (head, tail) = source.split_at_checked(op.len())?;
    head.eq_ignore_ascii_case(op).then_some(tail)
}

// npm/cli 7acc3775 @npmcli/package-json/lib/license.js calls
// spdx-expression-parse with npm's own license and exception lists.
#[test]
fn npm_license_identifiers_and_compact_operators() {
    for valid in [
        "Buddy",
        "GFDL-1.2-invariants-only",
        "(MIT-STK)orISC",
        "GPL-2.0+AND(MIT OR WordNet)",
        "MIT WITH LLVM-exception OR ISC",
        "MIT ORMIT",
    ] {
        assert!(crate::PackageJson::valid_license(valid), "{valid:?}");
    }
    for invalid in [
        "NOASSERTION",
        "GFDL-1.2-invariants",
        "MIT WITH CGAL-linking-exception",
        "MIT WITH LLVM-exception+",
        "(MIT) WITH LLVM-exception",
        "MITAND ISC",
        "MIT OR (ISC",
        "(MIT OR )",
        "MIT AND LicenseRef-example",
    ] {
        assert!(!crate::PackageJson::valid_license(invalid), "{invalid:?}");
    }
}

// npm/package-json v8.0.0 test/normalize-data.js fixLicenseField,
// "SPDX LEFT and RIGHT" and "file ref", including JS dot and space handling.
#[test]
fn license_operators_and_file_references_use_node_token_rules() {
    for valid in [
        "MIT or ISC",
        "MIT Or ISC",
        "MIT aNd ISC",
        "GPL-2.0-only with Classpath-exception-2.0",
        "GPL-2.0+",
        "AGPL-3.0+",
        "GPL-2.0+or MIT",
        "LGPL-2.1+ WITH Classpath-exception-2.0",
        "SEE LICENSE IN LICENSE.TXT",
        "SEE LICENCE IN x\nfile",
        "SEE LICENSE IN \u{85}file",
    ] {
        assert!(crate::PackageJson::valid_license(valid), "{valid:?}");
    }
    for invalid in [
        "MIT\tAND ISC",
        "GPL-2.0 +",
        "GPL-2.0++",
        "MIT / ISC",
        "MIT\nAND ISC",
        "SEE LICENSE IN ",
        "SEE LICENSE IN \nfile",
        "SEE LICENCE IN \rfile",
        "SEE LICENSE IN \u{2028}file",
        "SEE LICENSE IN \u{2029}file",
    ] {
        assert!(!crate::PackageJson::valid_license(invalid), "{invalid:?}");
    }
}

fn email(s: &str) -> bool {
    matches!((s.find('@'),s.rfind('.')),(Some(a),Some(b)) if a<b)
}

fn bugs(
    data: &mut Fields,
    from_repo: Option<String>,
    mut changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    let Some(input) = data.get_mut("bugs").filter(|v| present(v)) else {
        if let Some(url) = from_repo {
            data.insert("bugs".into(), json!({"url":url}));
        }
        return Ok(());
    };
    // fixBugsField replaces the old object before URL.canParse coerces
    // its fields. Preserve that state if coercion throws and move retained
    // values into the new record instead of cloning nested URLs.
    let input = std::mem::replace(input, json!({}));
    let mut result = Fields::new();
    if let Value::String(s) = input {
        if email(&s) {
            result.insert("email".into(), Value::String(s));
        } else if Url::parse(&s).is_ok() {
            result.insert("url".into(), Value::String(s));
        } else {
            change!(
                changes,
                "Bug string field must be url, email, or {{email,url}}"
            );
        }
    } else if let Value::Object(mut map) = input {
        let mut url = "url";
        for key in map.keys() {
            if matches!(key.as_str(), "web" | "name") {
                change!(changes, "bugs['{key}'] should probably be bugs['url'].");
                url = if key == "web" { "web" } else { "name" };
            }
        }
        if let Some(value) = map.remove(url).filter(present) {
            // URL.canParse coerces the input, but npm retains the original
            // JSON value. The email check below explicitly requires a string.
            if Url::parse(&super::field_label(&value)?).is_ok() {
                result.insert("url".into(), value);
            } else {
                change!(changes, "bugs.url field must be a string url. Deleted.");
            }
        }
        if let Some(value) = map.remove("email").filter(present) {
            if value.as_str().is_some_and(email) {
                result.insert("email".into(), value);
            } else {
                change!(changes, "bugs.email field must be a string email. Deleted.");
            }
        }
    }
    if result.is_empty() {
        data.shift_remove("bugs");
        change!(
            changes,
            "Normalized value of bugs field is an empty object. Deleted."
        );
    } else {
        data.insert("bugs".into(), result.into());
    }
    Ok(())
}

fn keywords(raw: &str) -> Vec<Value> {
    // npm splits only on a comma followed by whitespace.
    let mut result = vec![];
    let mut last = 0;
    for (index, _) in raw.match_indices(',') {
        let tail = &raw[index + 1..];
        if tail.starts_with(js_space) {
            result.push(Value::from(&raw[last..index]));
            last = raw.len() - tail.trim_start_matches(js_space).len();
        }
    }
    result.push(Value::from(&raw[last..]));
    result
}

// normalize-data.js uses hasOwnProperty even on a legacy string or
// array dependency list. String indices count UTF-16 code units.
pub(crate) fn indexed_length(deps: &Value) -> Option<usize> {
    match deps {
        Value::Array(items) => Some(items.len()),
        Value::String(text) if !text.is_empty() => Some(text.encode_utf16().count()),
        _ => None,
    }
}

fn normalize_list(
    data: &mut Fields,
    key: &str,
    mut changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    let Some(value) = data.get(key).filter(|v| present(v)) else {
        return Ok(());
    };
    let Some(items) = value.as_array() else {
        data.shift_remove(key);
        let message = match key {
            "files" => "Invalid 'files' member",
            "keywords" => "keywords should be an array of strings",
            _ => "Invalid 'bundleDependencies' list. Must be array of package names",
        };
        change!(changes, "{message}");
        return Ok(());
    };
    // Resolve the dependency container once per list. In particular, a
    // legacy string must not be scanned anew for every bundled name.
    let bundle = key == "bundleDependencies";
    let existing = if bundle {
        data.get("dependencies")
    } else {
        None
    };
    let length = existing.and_then(indexed_length);
    let has_dependency = |name: &str| match length {
        Some(len) => name == "length" || (super::object_key_index(name) as usize) < len,
        None => existing.is_some_and(|d| d.get(name).is_some()),
    };
    let writable = existing.is_none_or(|d| !present(d) || d.is_object() || d.is_array());
    let mut valid = 0;
    let mut deps = Fields::new();
    let result = items.iter().try_for_each(|item| -> Result<(), String> {
        if let Some(name) = item.as_str().filter(|s| !s.is_empty()) {
            valid += 1;
            if bundle && !has_dependency(name) && !deps.contains_key(name) {
                change!(changes, "Non-dependency in bundleDependencies: {name}");
                // Assignment on a string or other truthy primitive cannot
                // create a property. Nor does assigning "*" to __proto__
                // on a plain JS object create an own property.
                if name != "__proto__" && writable {
                    deps.insert(name.to_owned(), "*".into());
                }
            }
        } else if key == "keywords" {
            change!(changes, "keywords should be an array of strings");
        } else if changes.is_some() {
            // changes?.push skips template interpolation when there is no log.
            // Keyword diagnostics never interpolate the invalid member.
            let display = if item.is_null() {
                "null".into()
            } else {
                super::field_label(item)?
            };
            if key == "files" {
                change!(changes, "Invalid filename in 'files' list: {display}");
            } else {
                change!(changes, "Invalid bundleDependencies member: {display}");
            }
        }
        Ok(())
    });
    let filtered = valid != items.len();
    if bundle && valid > 0 {
        // npm initializes a missing or falsy dependencies field only when
        // the first valid bundled name needs to be declared.
        let dependencies = data.entry("dependencies").or_insert(Value::Null);
        if !present(dependencies) {
            *dependencies = json!({});
        }
        if let Some(map) = dependencies.as_object_mut() {
            map.extend(deps);
        } else if let Some(array) = dependencies.as_array_mut() {
            // Numeric property assignments can extend a legacy array.
            // Preserve the dense prefix even for out-of-order names.
            // Never allocate holes based on an untrusted property index.
            while let Some(value) = deps.get(&array.len().to_string()) {
                array.push(value.clone());
            }
        }
    }
    // Array.filter assigns the new list only on success, but dependencies
    // inferred in earlier callbacks remain visible if interpolation throws.
    result?;
    // Keep the original list intact until any diagnostic conversions
    // have succeeded. Retain moves the strings without cloning their data.
    if filtered && let Some(items) = data.get_mut(key).and_then(Value::as_array_mut) {
        items.retain(|item| item.as_str().is_some_and(|name| !name.is_empty()));
    }
    Ok(())
}

pub(crate) fn normalize_keywords(
    data: &mut Fields,
    changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    if let Some(raw) = data.get("keywords").and_then(Value::as_str) {
        data.insert("keywords".into(), Value::Array(keywords(raw)));
    }
    normalize_list(data, "keywords", changes)
}

pub(crate) fn normalize_people(data: &mut Fields) -> Result<(), String> {
    if let Some(value) = data.get_mut("author").filter(|v| present(v)) {
        *value = person(value)?;
    }
    for key in ["maintainers", "contributors"] {
        if let Some(people) = data.get_mut(key).and_then(Value::as_array_mut) {
            *people = people.iter().map(person).collect::<Result<_, _>>()?;
        }
    }
    Ok(())
}

pub(super) fn normalize_data(
    data: &mut Fields,
    mut changes: Option<&mut Vec<String>>,
) -> Result<(), String> {
    const MISSING: &str = "ERROR: No README data found!";
    if data
        .get("description")
        .is_some_and(|v| present(v) && !v.is_string())
    {
        change!(changes, "'description' field should be a string");
        data.shift_remove("description");
    }
    if !data.get("description").is_some_and(present)
        && let Some(readme) = data.get("readme").filter(|v| present(v))
        && readme != MISSING
    {
        let text = readme
            .as_str()
            .ok_or("description.trim is not a function")?;
        data.insert("description".into(), description(text).into());
    }
    if !data.get("description").is_some_and(present) {
        change!(changes, "No description");
    }
    if data.get("modules").is_some_and(present) {
        data.shift_remove("modules");
        change!(changes, "modules field is deprecated");
    }
    normalize_list(data, "files", changes.as_deref_mut())?;
    if let Some(man) = data.get_mut("man").filter(|v| v.is_string() && present(v)) {
        *man = Value::Array(vec![man.take()]);
    }
    // fixBugsField and fixHomepageField only inspect a repository for
    // missing values. An invalid explicit field is removed without retrying.
    let infer_bugs = !data.get("bugs").is_some_and(present);
    let infer_home = !data.get("homepage").is_some_and(present);
    let hosted = data
        .get("repository")
        .filter(|_| infer_bugs || infer_home)
        .and_then(|repo| repo["url"].as_str())
        .and_then(from_url);
    let issues = hosted
        .as_ref()
        .filter(|_| infer_bugs)
        .and_then(|h| h.bugs());
    bugs(data, issues, changes.as_deref_mut())?;
    normalize_keywords(data, changes.as_deref_mut())?;
    if !data.get("bundleDependencies").is_some_and(present)
        && data.get("bundledDependencies").is_some_and(present)
        && let Some(items) = data.shift_remove("bundledDependencies")
    {
        data.insert("bundleDependencies".into(), items);
    }
    normalize_list(data, "bundleDependencies", changes.as_deref_mut())?;
    if infer_home && let Some(host) = hosted {
        data.insert("homepage".into(), host.docs().into());
    }
    if let Some(value) = data.get_mut("homepage").filter(|v| present(v)) {
        if let Some(page) = value.as_str() {
            if Url::parse(page).is_err() {
                *value = format!("http://{page}").into();
            }
        } else {
            change!(changes, "homepage field must be a string url. Deleted.");
            data.shift_remove("homepage");
        }
    }
    if !data.get("readme").is_some_and(present) {
        data.insert("readme".into(), MISSING.into());
        change!(changes, "No README data");
    }
    // SPDX validation and typo lookups only produce change messages.
    // Keep the license diagnostics before any errors from fixPeople.
    if let Some(log) = changes.as_deref_mut() {
        match ["license", "licence"]
            .iter()
            .filter_map(|k| data.get(*k))
            .find(|v| present(v))
        {
            None => log.push("No license field.".into()),
            Some(v) if !v.as_str().is_some_and(crate::PackageJson::valid_license) => {
                log.push("license should be a valid SPDX license expression".into());
            }
            _ => (),
        }
    }
    normalize_people(data)?;
    if let Some(log) = changes {
        for (key, suggestion) in TYPOS {
            if data.contains_key(*key) {
                log.push(format!("{key} should probably be {suggestion}."));
            }
        }
    }
    Ok(())
}
// npm/package-json v8.0.0 normalize-data.js fixLicenseField, fixPeople
// and fixTypos run in that order and only fixPeople changes the manifest.
#[test]
fn optional_diagnostics_do_not_change_normalization_or_error_order() {
    let mut input = json!({
        "description":"sample","readme":"sample","author":"Ada",
        "license":"not a license","depends":{}
    });
    let mut silent = input.clone();
    let mut logged = input.clone();
    let mut changes = Vec::new();
    normalize_data(silent.as_object_mut().unwrap(), None).unwrap();
    normalize_data(logged.as_object_mut().unwrap(), Some(&mut changes)).unwrap();
    assert_eq!(silent, logged);
    assert_eq!(silent["author"], json!({"name":"Ada"}));
    let license = "license should be a valid SPDX license expression";
    assert_eq!(
        changes,
        [license, "depends should probably be dependencies."]
    );

    changes.clear();
    input["contributors"] = json!([null]);
    let fields = input.as_object_mut().unwrap();
    assert!(normalize_data(fields, Some(&mut changes)).is_err());
    assert_eq!(changes, [license]);
}

const TYPOS: &[(&str, &str)] = &[
    ("dependancies", "dependencies"),
    ("dependecies", "dependencies"),
    ("depdenencies", "dependencies"),
    ("devEependencies", "devDependencies"),
    ("depends", "dependencies"),
    ("dev-dependencies", "devDependencies"),
    ("devDependences", "devDependencies"),
    ("devDepenencies", "devDependencies"),
    ("devdependencies", "devDependencies"),
    ("repostitory", "repository"),
    ("repo", "repository"),
    ("prefereGlobal", "preferGlobal"),
    ("hompage", "homepage"),
    ("hampage", "homepage"),
    ("autohr", "author"),
    ("autor", "author"),
    ("contributers", "contributors"),
    ("publicationConfig", "publishConfig"),
    ("script", "scripts"),
];

// npm/package-json v8.0.0 test/normalize-data.js fixDescriptionField,
// "non string" and "summarizes readme", including the trim error boundary.
#[test]
fn readme_must_be_text_only_when_deriving_a_description() {
    let mut data = json!({
        "description":true,
        "readme":"# test package\ntest fixture readme\nsecond line\n\nthird line"
    });
    normalize_data(data.as_object_mut().unwrap(), None).unwrap();
    assert_eq!(data["description"], "test fixture readme second line");
    for readme in [json!(true), json!(1), json!([]), json!({})] {
        let mut data = json!({"readme":readme});
        let error = normalize_data(data.as_object_mut().unwrap(), None).unwrap_err();
        assert_eq!(error, "description.trim is not a function");
        data["description"] = json!("existing");
        normalize_data(data.as_object_mut().unwrap(), None).unwrap();
        assert_eq!(data["description"], "existing");
    }
    for readme in [json!(false), json!(0), Value::Null] {
        let mut data = json!({"readme":readme});
        normalize_data(data.as_object_mut().unwrap(), None).unwrap();
        assert_eq!(data["readme"], "ERROR: No README data found!");
        assert!(data.get("description").is_none());
    }
}

// npm/package-json v8.0.0 normalize-data.js fixBugsField and
// fixHomepageField consider the original fields before validating them.
#[test]
fn invalid_explicit_contact_fields_do_not_retry_repository_defaults() {
    let mut data = json!({
        "repository":{"url":"github:org/project"},
        "bugs":"not a URL",
        "homepage":true
    });
    normalize_data(data.as_object_mut().unwrap(), None).unwrap();
    assert!(data.get("bugs").is_none());
    assert!(data.get("homepage").is_none());
    normalize_data(data.as_object_mut().unwrap(), None).unwrap();
    let url = "https://github.com/org/project/issues";
    assert_eq!(data["bugs"]["url"], url);
    assert_eq!(data["homepage"], "https://github.com/org/project#readme");
}

// npm/package-json v8.0.0 test/normalize-data.js fixBugsField,
// "bugsTypos" and "object valid url", extended to URL.canParse coercion.
#[test]
fn bugs_url_coercion_keeps_the_original_field_value() {
    for (input, expected) in [
        (json!({"url":["https://example.org/issue"]}), true),
        (json!({"web":[["https://example.org/issue"]]}), true),
        (json!({"url":["invalid"]}), false),
        (json!({"url":[]}), false),
    ] {
        let mut data = json!({"bugs":input});
        bugs(data.as_object_mut().unwrap(), None, None).unwrap();
        if expected {
            let url = input.get("web").unwrap_or(&input["url"]);
            assert_eq!(&data["bugs"]["url"], url);
        } else {
            assert!(data.get("bugs").is_none());
        }
    }
    let mut data = json!({"bugs":{"url":["https://example.org"],"email":["a@example.org"]}});
    let mut changes = Vec::new();
    bugs(data.as_object_mut().unwrap(), None, Some(&mut changes)).unwrap();
    assert_eq!(data["bugs"], json!({"url":["https://example.org"]}));
    assert_eq!(
        changes,
        ["bugs.email field must be a string email. Deleted."]
    );
    let mut pkg = crate::PackageJson::from_content(json!({
        "name":"demo","version":"1.0.0","bugs":{"url":{"toString":1}}
    }))
    .unwrap();
    let error = pkg.normalize_steps(&["normalizeData"], None).unwrap_err();
    assert_eq!(error, "Cannot convert object to primitive value");
    assert_eq!(pkg.content["bugs"], json!({}));

    let mut data = json!({"bugs":{"web":["https://a.test"],"name":["https://b.test"]}});
    let storage = data["bugs"]["name"][0].as_str().unwrap().as_ptr();
    bugs(data.as_object_mut().unwrap(), None, None).unwrap();
    assert_eq!(data["bugs"], json!({"url":["https://b.test"]}));
    assert_eq!(data["bugs"]["url"][0].as_str().unwrap().as_ptr(), storage);
}

// npm/package-json v8.0.0 test/normalize-data.js fixBundleDependenciesField,
// "non-dependency", extended to Object.prototype.hasOwnProperty.call.
#[test]
fn bundle_diagnostics_use_own_properties_of_the_dependency_container() {
    for (deps, expected) in [
        (json!(["one", "two"]), vec!["foo"]),
        (json!("\u{1f600}"), vec!["foo", "foo"]),
    ] {
        let mut data = json!({
            "dependencies": deps,
            "bundleDependencies": ["0", "1", "length", "foo", "foo"]
        });
        let fields = data.as_object_mut().unwrap();
        let mut changes = Vec::new();
        normalize_list(fields, "bundleDependencies", Some(&mut changes)).unwrap();
        let names: Vec<_> = changes
            .iter()
            .map(|s| {
                s.strip_prefix("Non-dependency in bundleDependencies: ")
                    .unwrap()
            })
            .collect();
        assert_eq!(names, expected);
        assert_eq!(fields["dependencies"], deps);
    }
    let mut data = json!({"bundleDependencies":["__proto__", "__proto__"]});
    let fields = data.as_object_mut().unwrap();
    let mut changes = Vec::new();
    normalize_list(fields, "bundleDependencies", Some(&mut changes)).unwrap();
    let message = "Non-dependency in bundleDependencies: __proto__";
    assert_eq!(changes, [message, message]);
    assert_eq!(fields["dependencies"], json!({}));
}

// npm/package-json v8.0.0 normalize-data.js checks UTF-16 indices for
// each member, even when the dependency string contains astral letters.
#[test]
fn bundle_indices_stop_at_the_utf16_boundary() {
    let text = "a😀".repeat(1000);
    let mut data = json!({
        "dependencies":text,
        "bundleDependencies":["2999", "3000", "030", "length", "3000"]
    });
    let fields = data.as_object_mut().unwrap();
    let mut changes = Vec::new();
    normalize_list(fields, "bundleDependencies", Some(&mut changes)).unwrap();
    let prefix = "Non-dependency in bundleDependencies: ";
    let expected = ["3000", "030", "3000"].map(|key| format!("{prefix}{key}"));
    assert_eq!(changes, expected);
    assert_eq!(fields["dependencies"], text);
}

// npm/package-json v8.0.0 test/normalize-data.js fixBundleDependenciesField
// "non-dependency" assigns '*' to a missing own property by name.
#[test]
fn numeric_bundle_names_extend_the_dense_dependency_array() {
    let mut data = json!({
        "dependencies":["old"],
        "bundleDependencies":["2","1","2","01","foo","length","0"]
    });
    let fields = data.as_object_mut().unwrap();
    let mut changes = Vec::new();
    normalize_list(fields, "bundleDependencies", Some(&mut changes)).unwrap();
    assert_eq!(fields["dependencies"], json!(["old", "*", "*"]));
    let prefix = "Non-dependency in bundleDependencies: ";
    let expected = ["2", "1", "01", "foo"].map(|key| format!("{prefix}{key}"));
    assert_eq!(changes, expected);
}

// npm/package-json v8.0.0 test/normalize-data.js fixBundleDependenciesField,
// "non-dependency", including the lazy initialization of dependencies.
#[test]
fn inferred_bundles_replace_falsy_dependencies_only_for_valid_members() {
    let message = "Non-dependency in bundleDependencies: demo";
    for deps in [Value::Null, json!(false), json!(0), json!("")] {
        let mut data = json!({"dependencies":deps,"bundleDependencies":[null, false]});
        let fields = data.as_object_mut().unwrap();
        normalize_list(fields, "bundleDependencies", None).unwrap();
        assert_eq!(fields["dependencies"], deps);
        fields.insert("bundleDependencies".into(), json!(["demo", "demo"]));
        let mut changes = Vec::new();
        normalize_list(fields, "bundleDependencies", Some(&mut changes)).unwrap();
        assert_eq!(fields["dependencies"], json!({"demo":"*"}));
        assert_eq!(fields["bundleDependencies"], json!(["demo", "demo"]));
        assert_eq!(changes, [message]);
    }

    let mut data = json!({"dependencies":{"demo":false},"bundleDependencies":["demo"]});
    let fields = data.as_object_mut().unwrap();
    let mut changes = Vec::new();
    normalize_list(fields, "bundleDependencies", Some(&mut changes)).unwrap();
    assert!(changes.is_empty());
    assert_eq!(fields["dependencies"], json!({"demo":false}));
}

// npm/package-json v8.0.0 test/normalize-data.js "filters non strings".
#[test]
fn valid_list_entries_keep_their_order_and_storage_after_filtering() {
    for key in ["files", "keywords", "bundleDependencies"] {
        let mut data = json!({(key):[false, "first", "", "last", null, "first"]});
        let fields = data.as_object_mut().unwrap();
        let first = fields[key][1].as_str().unwrap().as_ptr();
        normalize_list(fields, key, None).unwrap();
        assert_eq!(fields[key], json!(["first", "last", "first"]));
        assert_eq!(fields[key][0].as_str().unwrap().as_ptr(), first);
        let mut changes = Vec::new();
        normalize_list(fields, key, Some(&mut changes)).unwrap();
        assert!(changes.is_empty());
        assert_eq!(fields[key][0].as_str().unwrap().as_ptr(), first);
    }
}

// npm/package-json v8.0.0 test/normalize-data.js "invalid entry" and
// "filters non strings", extended to optional diagnostic interpolation.
#[test]
fn list_errors_only_coerce_values_used_in_diagnostics() {
    for key in ["files", "bundleDependencies"] {
        for item in [json!({"toString":1}), json!([{"toString":1}])] {
            let mut data = json!({(key):[item,"kept"]});
            let mut changes = Vec::new();
            let fields = data.as_object_mut().unwrap();
            let error = normalize_list(fields, key, Some(&mut changes)).unwrap_err();
            assert_eq!(error, "Cannot convert object to primitive value");
            assert!(changes.is_empty());
            assert_eq!(fields[key], json!([item, "kept"]));
            normalize_list(fields, key, None).unwrap();
            assert_eq!(fields[key], json!(["kept"]));
        }
    }

    let mut data = json!({"keywords":[{"toString":1},"kept"]});
    let mut changes = Vec::new();
    let fields = data.as_object_mut().unwrap();
    normalize_keywords(fields, Some(&mut changes)).unwrap();
    assert_eq!(fields["keywords"], json!(["kept"]));
    assert_eq!(changes, ["keywords should be an array of strings"]);
}

// npm/package-json v8.0.0 normalize-data.js fixBundleDependenciesField,
// extending test/normalize-data.js "invalid entry" to a throwing diagnostic.
#[test]
fn bundle_errors_keep_only_dependencies_inferred_before_the_failure() {
    let members = json!(["a", "b", {"toString":1}, "c"]);
    for (initial, first) in [(json!(false), "*"), (json!({"a":"1"}), "1")] {
        let mut data = json!({"bundleDependencies":members,"dependencies":initial});
        let fields = data.as_object_mut().unwrap();
        let mut changes = Vec::new();
        let error = normalize_list(fields, "bundleDependencies", Some(&mut changes)).unwrap_err();
        assert_eq!(error, "Cannot convert object to primitive value");
        assert_eq!(fields["bundleDependencies"], members);
        assert_eq!(fields["dependencies"], json!({"a":first,"b":"*"}));
        let mut expected = vec!["Non-dependency in bundleDependencies: b"];
        if first == "*" {
            expected.insert(0, "Non-dependency in bundleDependencies: a");
        }
        assert_eq!(changes, expected);
    }
}

// npm/package-json v8.0.0 test/normalize-data.js fixFilesField and
// fixBundleDependenciesField. Keep duplicate valid entries but infer
// each missing dependency only once, in its first occurrence order.
#[test]
fn list_diagnostics_use_javascript_string_conversion() {
    let members = json!([{"field":1}, ["x", null, "y"], null, 1.0, "z", "a", "z"]);
    let mut data = json!({"files":members,"bundleDependencies":members});
    let fields = data.as_object_mut().unwrap();
    let mut changes = Vec::new();
    for (key, prefix) in [
        ("files", "Invalid filename in 'files' list"),
        ("bundleDependencies", "Invalid bundleDependencies member"),
    ] {
        changes.clear();
        normalize_list(fields, key, Some(&mut changes)).unwrap();
        assert_eq!(fields[key], json!(["z", "a", "z"]));
        let mut expected = ["[object Object]", "x,,y", "null", "1"]
            .into_iter()
            .map(|text| format!("{prefix}: {text}"))
            .collect::<Vec<_>>();
        if key == "bundleDependencies" {
            expected.push("Non-dependency in bundleDependencies: z".into());
            expected.push("Non-dependency in bundleDependencies: a".into());
        }
        assert_eq!(changes, expected);
    }
    assert_eq!(fields["dependencies"].to_string(), r#"{"z":"*","a":"*"}"#);
}

// npm/package-json v8.0.0 test/normalize-data.js "summarizes readme".
// Only initial headings are skipped. The final trim applies to the
// entire paragraph rather than changing internal spacing.
#[test]
fn readme_preserves_internal_spaces_and_headings_in_a_paragraph() {
    let readme = "\n  # title\n\n   text  \n  ## second\nend  \n \nignored";
    assert_eq!(description(readme), "text     ## second end");
    assert_eq!(description("  # one\n## two\n\n"), "");
    assert_eq!(description("  first\r\n  last  \r\n"), "first\r   last");
}

// npm/package-json v8.0.0 test/normalize-data.js "summarizes readme"
// and "splits string" with ECMAScript whitespace and CRLF inputs.
#[test]
fn readme_and_keywords_match_javascript_whitespace() {
    let windows = "# h\r\n\r\nOne\r\nTwo\r\n\r\nother";
    let bom = "\u{feff}# h\n\u{feff}\nText\u{feff}";
    let next = "\u{85}Lead\u{85}\n\nmore";
    assert_eq!(description(windows), "One\r Two");
    assert_eq!(description(bom), "Text");
    assert_eq!(description(next), "\u{85}Lead\u{85}");
    let tags = keywords("one,\u{feff}two,\u{85}three, \tfour");
    assert_eq!(tags, ["one", "two,\u{85}three", "four"]);
}

// npm/package-json v8.0.0 normalize-data.js fixManField and
// fixKeywordsField wrap a man string and filter empty keyword tokens.
#[test]
fn normalized_lists_keep_the_original_manual_and_split_keywords_once() {
    let mut data = json!({"man":"docs/tool.1","keywords":"one, , two,three, "});
    let original = data["man"].as_str().unwrap().as_ptr();
    normalize_data(data.as_object_mut().unwrap(), None).unwrap();
    assert_eq!(data["man"], json!(["docs/tool.1"]));
    assert_eq!(data["man"][0].as_str().unwrap().as_ptr(), original);
    assert_eq!(data["keywords"], json!(["one", "two,three"]));
}

// npm/package-json v8.0.0 test/normalize-data.js fixPeople,
// "name url and email" and "web and mail".
#[test]
fn people_use_the_first_complete_token_and_nonempty_aliases() {
    let raw = json!("Name <> <abc> () (url)");
    let expected = json!({"name":"Name","email":"abc","url":"url"});
    assert_eq!(person(&raw).unwrap(), expected);
    let nested = json!("\u{feff}Name\u{feff} <<abc>> ((url))");
    assert_eq!(person(&nested).unwrap(), expected);
    let aliases = json!({"name":"Name","email":"","mail":"abc","url":"","web":"url"});
    assert_eq!(person(&aliases).unwrap(), expected);
}

// npm/package-json v8.0.0 test/normalize-data.js fixPeople, extended to
// null entries and string conversion failures in the selected aliases.
#[test]
fn people_conversion_rejects_null_members_and_nonprimitive_fields() {
    for key in ["maintainers", "contributors"] {
        let mut data = json!({(key):["first",null]});
        let error = normalize_people(data.as_object_mut().unwrap()).unwrap_err();
        assert_eq!(error, "Cannot read properties of null (reading 'name')");
        assert_eq!(data[key], json!(["first", null]));
    }
    let mut data = json!({"author":null,"contributors":[false,0,""]});
    normalize_people(data.as_object_mut().unwrap()).unwrap();
    assert!(data["author"].is_null());
    assert_eq!(data["contributors"], json!([{}, {}, {}]));
    let invalid = json!({"url":{"toString":1},"web":"fallback"});
    let error = person(&invalid).unwrap_err();
    assert_eq!(error, "Cannot convert object to primitive value");
    let valid = json!({"email":"a","mail":{"toString":1}});
    assert_eq!(person(&valid).unwrap(), json!({"email":"a"}));
}

// npm/package-json v8.0.0 test/normalize-data.js, fixPeople "web and mail".
#[test]
fn people_choose_aliases_before_string_conversion() {
    for (input, expected) in [
        (
            json!({"name":123,"email":true,"web":["site"]}),
            json!({"name":"123","email":"true","url":"site"}),
        ),
        (
            json!({"name":false,"mail":42,"url":false,"web":6}),
            json!({"email":"42","url":"6"}),
        ),
        (
            json!({"name":["A","B"],"email":[],"mail":"backup","url":true}),
            json!({"name":"A,B","url":"true"}),
        ),
        (
            json!({"name":{},"mail":0,"web":[null,"foo"]}),
            json!({"name":"[object Object]","url":",foo"}),
        ),
    ] {
        assert_eq!(person(&input).unwrap(), expected);
    }
}
