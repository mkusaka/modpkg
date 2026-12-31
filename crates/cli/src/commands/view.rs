//! Registry selection and field projection from npm/cli lib/commands/view.js.
use crate::utils::error_message::{terminal_json, terminal_lines};
use crate::utils::exit_handler::ExitHandler;
use crate::utils::queryable;
use modpkg_node_semver::{Options, Range, SemVer};
use modpkg_npm_package_arg::{Kind, PackageSpec, npa};
use serde_json::{Map, Value};
use std::io::IsTerminal;
use std::path::Path;

// View.exec reads and parses the file directly, without read-package.js
// error prefixes or package normalization.
fn local_manifest(root: &Path) -> Result<Value, String> {
    use std::io::ErrorKind;
    let file = root.join("package.json");
    let path = file.display();
    let directory = "EISDIR: illegal operation on a directory, read";
    let bytes = std::fs::read(&file).map_err(|err| match err.kind() {
        ErrorKind::NotFound => format!("ENOENT: no such file or directory, open '{path}'"),
        ErrorKind::NotADirectory => format!("ENOTDIR: not a directory, open '{path}'"),
        ErrorKind::IsADirectory => directory.to_owned(),
        // Windows can refuse to open a directory before readFile gets
        // to the read syscall. Keep ordinary access failures distinct.
        #[cfg(windows)]
        ErrorKind::PermissionDenied if file.symlink_metadata().is_ok_and(|m| m.is_dir()) => {
            directory.to_owned()
        }
        _ => err.to_string(),
    })?;
    let data = String::from_utf8_lossy(&bytes);
    let input = data.strip_prefix('\u{feff}').unwrap_or(&data);
    serde_json::from_str(input).map_err(|error| {
        let detail = modpkg_package_json::blank_json_error(input.as_bytes())
            .unwrap_or_else(|| error.to_string());
        format!("EJSONPARSE: {detail}")
    })
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

// Template literals and computed property names distinguish missing
// properties, explicit nulls and JavaScript's other string conversions.
fn interpolated(value: Option<&Value>) -> Result<std::borrow::Cow<'_, str>, String> {
    match value {
        None => Ok("undefined".into()),
        Some(Value::Null) => Ok("null".into()),
        Some(value) => modpkg_package_json::field_label(value),
    }
}

fn cleanup(v: &mut Value) -> Result<(), String> {
    use modpkg_package_json::field_label;

    if let Some(a) = v.as_array_mut() {
        for item in a {
            cleanup(item)?;
        }
    } else if let Some(m) = v.as_object()
        && m.len() <= 3
        && truthy(&v["name"])
    {
        // view.js tests truthiness before interpolating each person
        // field. In particular an empty array contributes an empty label.
        let email = truthy(&v["email"]);
        let url = truthy(&v["url"]);
        let fields = 1 + usize::from(email) + usize::from(url);
        if m.len() == fields || truthy(&v["trustedPublisher"]) {
            let mut text = field_label(&v["name"])?.into_owned();
            if email {
                text.push_str(" <");
                text.push_str(&field_label(&v["email"])?);
                text.push('>');
            }
            if url {
                text.push_str(" (");
                text.push_str(&field_label(&v["url"])?);
                text.push(')');
            }
            *v = text.into();
        }
    }
    Ok(())
}

type Row = (String, Value, queryable::Expanded);

fn select(
    cfg: &modpkg_config::Config,
    mut pack: Value,
    spec: &str,
    fields: &[String],
    pretty: bool,
) -> Result<Vec<Row>, String> {
    let u = &pack["time"]["unpublished"];
    if truthy(u) {
        return Err(format!(
            "E404: {}: Unpublished on {}",
            pack["_id"].as_str().unwrap_or("unknown"),
            interpolated(u.get("time"))?
        ));
    }
    let tag = &pack["dist-tags"][spec];
    // #getData passes a truthy tag to semver.satisfies verbatim. Only
    // the error message coerces a non-string tag to its display text.
    let invalid_tag = truthy(tag) && !tag.is_string();
    let (want, range) = if invalid_tag {
        (modpkg_package_json::field_label(tag)?.into_owned(), None)
    } else {
        let want = tag.as_str().filter(|s| !s.is_empty()).unwrap_or(spec);
        let range = Range::parse_with(
            want,
            Options {
                loose: true,
                include_prerelease: false,
            },
        )
        .ok();
        (want.to_owned(), range)
    };
    let all = pack["versions"].take();
    let mut sorted = all
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
        .filter_map(|s| {
            if let Ok(v) = SemVer::parse(s) {
                return Some((v, s));
            }
            if matches!(cfg.get("loglevel"), Some("info" | "verbose" | "silly")) {
                let color = cfg.color_for_tty(std::io::stderr().is_terminal());
                let prefix = modpkg_cli::display::log_prefix("mod", "info", "view", color);
                eprintln!("{prefix} Ignoring invalid version: {}", s.escape_debug());
            }
            None
        })
        .collect::<Vec<_>>();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    pack["versions"] = Value::Array(
        sorted
            .iter()
            .map(|(_, s)| Value::String((*s).clone()))
            .collect(),
    );
    let common = pack
        .as_object_mut()
        .ok_or("EJSONPARSE: expected registry metadata")?;
    let readme = fields.iter().any(|f| f == "readme");
    if !readme {
        common.shift_remove("readme");
    }
    let mut rows = vec![];
    let mut grouped = Map::new();
    let mut projections = std::collections::HashMap::<String, queryable::Expanded>::new();
    let mut matched = false;
    for (key, m) in all.as_object().into_iter().flatten() {
        if !range
            .as_ref()
            .is_some_and(|r| SemVer::parse_with(key, r.options).is_ok_and(|v| r.test(&v)))
        {
            continue;
        }
        matched = true;
        // showFields calls Object.entries only for releases that passed
        // semver.satisfies. A null manifest is not an empty release.
        if m.is_null() {
            return Err("Cannot convert undefined or null to object".into());
        }
        let mut data = common.clone();
        for (k, v) in m.as_object().into_iter().flatten() {
            // #prettyView counts packu.versions, not a field supplied by a release.
            if (k != "readme" || !readme) && (k != "versions" || !pretty) {
                data.insert(k.clone(), v.clone());
            }
        }
        // showFields spreads Object.entries(version) over the packument.
        // Numeric indices are enumerable on arrays and UTF-16 strings.
        if !pretty {
            match m {
                Value::Array(items) => {
                    for (i, value) in items.iter().enumerate() {
                        data.insert(i.to_string(), value.clone());
                    }
                }
                Value::String(text) => {
                    for (i, unit) in text.encode_utf16().enumerate() {
                        data.insert(i.to_string(), String::from_utf16_lossy(&[unit]).into());
                    }
                }
                _ => {}
            }
        }
        let Some((mut result, expanded)) = queryable::view(&Value::Object(data), fields)? else {
            continue;
        };
        if !pretty && let Some(obj) = result.as_object_mut() {
            for item in obj.values_mut() {
                cleanup(item)?;
            }
        }
        super::pkg::normalize_projection(&mut result);
        // showFields keys each result by the manifest version, even
        // when its spelling differs from the packument lookup key.
        let version = interpolated(m.get("version"))?;
        if pretty {
            rows.push((version.into_owned(), result, expanded));
            continue;
        }
        // cleanData merges projections by manifest version. When multiple
        // registry keys share a version, later fields replace earlier ones.
        if let Some(keys) = projections.get_mut(version.as_ref())
            && let Some(next) = result.as_object()
        {
            for name in next.keys() {
                keys.remove(name);
            }
        }
        if !expanded.is_empty() {
            projections
                .entry(version.to_string())
                .or_default()
                .extend(expanded);
        }
        if !fields.is_empty()
            && let Some(Value::Object(previous)) = grouped.get_mut(version.as_ref())
            && let Value::Object(next) = &mut result
        {
            previous.extend(std::mem::take(next));
        } else {
            grouped.insert(version.into_owned(), result);
        }
    }
    if !matched && (invalid_tag || want != "latest") {
        return Err(format!(
            "E404: {}@{want}: No match found for version {want}",
            interpolated(pack.get("_id"))?
        ));
    }
    // cleanData collects by JavaScript property key, including index keys.
    super::pkg::order_properties(&mut grouped);
    for (version, result) in grouped {
        let expanded = projections.remove(&version).unwrap_or_default();
        rows.push((version, result, expanded));
    }
    Ok(rows)
}

fn json_result(rows: Vec<Row>) -> Value {
    let first = rows
        .first()
        .and_then(|(_, r, _)| r.as_object())
        .filter(|m| m.len() == 1)
        .and_then(|m| m.keys().next())
        .cloned();
    let mut result = rows
        .into_iter()
        .map(|(_, mut row, expanded)| {
            if let Some(k) = &first {
                row[k].take()
            } else {
                if let Some(obj) = row.as_object_mut() {
                    for (key, present) in expanded {
                        if !present {
                            obj.shift_remove(&key);
                        }
                    }
                }
                row
            }
        })
        .collect::<Vec<_>>();
    if result.len() == 1 && result[0].is_array() {
        result.remove(0)
    } else {
        Value::Array(result)
    }
}
fn printable(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
fn format_bytes(n: u64) -> String {
    if n < 1000 {
        return format!("{n} B");
    }
    let (divisor, unit) = if n < 999_950 {
        (1_000., "kB")
    } else if n < 999_950_000 {
        (1_000_000., "MB")
    } else {
        (1_000_000_000., "GB")
    };
    let value = n as f64 / divisor;
    // JS toFixed rounds exact ties up. Only .25 and .75 are binary-exact
    // tenths midpoints, and Rust already rounds .75 to .8.
    if value.fract() == 0.25 {
        return format!("{}.3 {unit}", value.trunc());
    }
    format!("{value:.1} {unit}")
}
mod display;
pub fn view(args: &[String], exit: &mut ExitHandler) -> Result<(), String> {
    let package_args = super::workspaces::package_args(args)?;
    let (cfg, mut fields) = super::config::parse_registry_read(&package_args, args, "view")?;
    exit.configure_output(&cfg);
    let json = exit.json;
    super::config::log_discovery(&cfg);
    crate::base_cmd::warn_force(&cfg);
    super::run_script::engines::check_project_developer(&cfg)?;
    let mut pkg = if fields.is_empty() {
        ".".to_owned()
    } else {
        fields.remove(0)
    };
    if pkg == "." || pkg.starts_with(".@") {
        if cfg.get("global") == Some("true") || cfg.get("location") == Some("global") {
            return Err("Cannot use view command in global mode.".into());
        }
        if let Some(selection) = super::workspaces::select_for_package(args, &cfg)? {
            let names = selection
                .targets
                .into_iter()
                .map(|(name, _)| name.ok_or("Missing workspace name"))
                .collect::<Result<Vec<_>, _>>()?;
            let failed = workspace(
                &cfg,
                names,
                &pkg[1..],
                &fields,
                json,
                fetch_packument,
                |diagnostic, s| {
                    if diagnostic {
                        eprintln!("mod {s}");
                    } else {
                        println!("{s}");
                    }
                },
            )?;
            if failed {
                exit.status = 1;
            }
            return Ok(());
        }
        let root = cfg
            .path(modpkg_config::Source::Project)
            .and_then(Path::parent)
            .ok_or("Missing project configuration path")?;
        let data = local_manifest(root)?;
        if data.is_null() {
            return Err("Cannot read properties of null (reading 'name')".into());
        }
        let name = &data["name"];
        if !truthy(name) {
            return Err("Invalid package.json, no \"name\" field".into());
        }
        let name = modpkg_package_json::field_label(name)?;
        pkg = format!("{name}{}", &pkg[1..]);
    } else {
        // View.execWorkspaces bypasses setWorkspaces for an explicit package.
        if super::workspaces::requested(args, &cfg)? {
            super::workspaces::report_ignored_packages(&cfg);
        }
        if let Some(cwd) = crate::utils::cmd_list::invocation_directory() {
            std::env::set_current_dir(cwd).map_err(|e| e.to_string())?;
        }
    }
    if let Some(result) = render(&cfg, &pkg, &fields, json, fetch_packument, |s| {
        println!("{s}")
    })? {
        let text = modpkg_cli::display::pretty_json(&result).unwrap();
        println!("{}", terminal_json(&text));
    }
    Ok(())
}
fn workspace(
    cfg: &modpkg_config::Config,
    names: impl IntoIterator<Item = String>,
    suffix: &str,
    fields: &[String],
    json: bool,
    fetch: impl Fn(&modpkg_config::Config, &PackageSpec) -> Result<Value, String>,
    mut emit: impl FnMut(bool, String),
) -> Result<bool, String> {
    let mut values = Map::new();
    let mut errors = Map::new();
    for name in names {
        let label = format!("{name}{suffix}");
        if !json && !fields.is_empty() {
            emit(false, format!("{}:", terminal_lines(&label)));
        }
        match render(cfg, &label, fields, json, &fetch, |s| emit(false, s)) {
            Ok(Some(result)) => {
                values.insert(label, result);
            }
            Ok(None) => {}
            Err(e) if e.starts_with("E404:") => {
                // Match the single-package E404 formatter. A transport
                // failure without a public package id only reports 404.
                let (summary, detail) = crate::utils::error_message::describe(&e);
                let (summary, detail) = if summary == "registry request failed" {
                    ("404", "")
                } else {
                    (summary, detail.as_str())
                };
                errors.insert(
                    name,
                    serde_json::json!({"code":"E404","summary":summary,"detail":detail.trim()}),
                );
                if !json && cfg.get("loglevel") != Some("silent") {
                    let key = |s: &str| {
                        if cfg.color_for_tty(std::io::stderr().is_terminal()) {
                            format!("\x1b[94m{s}\x1b[39m")
                        } else {
                            s.to_string()
                        }
                    };
                    emit(true, format!("error {} E404", key("code")));
                    let label = key("404");
                    emit(true, format!("error {label} {}", printable(summary)));
                    for line in detail.lines() {
                        let space = if line.is_empty() {
                            ""
                        } else if line.starts_with("The requested resource") {
                            "  "
                        } else {
                            " "
                        };
                        emit(true, format!("error {label}{space}{}", printable(line)));
                    }
                }
            }
            Err(e) => return Err(e),
        }
    }
    let failed = !errors.is_empty();
    if json && (failed || !values.is_empty()) {
        // display.js forms arrays from successive numeric keys separately
        // for results and failures. Only object results accept an error key.
        let mut output = modpkg_cli::display::keyed_json(values.into_iter().collect());
        if failed && let Some(fields) = output.as_object_mut() {
            if fields.get("error").is_some_and(truthy)
                && !matches!(cfg.get("loglevel"), Some("silent" | "error"))
            {
                emit(
                    true,
                    "warn overwriting existing error on json output".into(),
                );
            }
            let error = modpkg_cli::display::keyed_json(errors.into_iter().collect());
            fields.insert("error".into(), error);
        }
        let text = modpkg_cli::display::pretty_json(&output).unwrap();
        emit(false, terminal_json(&text).into_owned());
    }
    Ok(failed)
}
fn fetch_packument(cfg: &modpkg_config::Config, n: &PackageSpec) -> Result<Value, String> {
    use modpkg_pacote::{dir::DirFetcher, fetcher::Fetcher, git::GitFetcher};
    let tag = cfg.get("tag").unwrap_or("latest");
    match Fetcher::get(n) {
        Fetcher::Git(spec) => GitFetcher::new(cfg, spec)?.packument(tag),
        Fetcher::File(spec) => {
            if cfg.get("allow-file") == Some("none") {
                return Err(
                    "EALLOWFILE: Fetching packages of type \"file\" have been disabled".into(),
                );
            }
            modpkg_pacote::file::FileFetcher::open(
                Path::new("."),
                &spec.raw_spec,
                &cfg.cache(),
                false,
            )?
            .packument(tag)
        }
        Fetcher::Directory(spec) => {
            let dir = Path::new(spec.fetch_spec.as_deref().ok_or("Missing directory")?);
            if !dir
                .join("package.json")
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_file())
            {
                return Err("ENOENT: expected a regular package.json".into());
            }
            let from = spec.save_spec.as_deref().unwrap_or(&spec.raw_spec);
            DirFetcher::open(dir, from, Default::default())
                .map_err(|e| e.to_string())?
                .packument(tag)
        }
        Fetcher::Registry(spec) => {
            let name = spec
                .name
                .as_deref()
                .ok_or("EUSAGE: expected package name")?;
            let url = super::ping::endpoint(
                cfg.registry_for(name),
                spec.escaped_name
                    .as_deref()
                    .ok_or("invalid registry name")?,
            )?;
            modpkg_npm_registry_fetch::metadata::latest_packument(url.as_str(), cfg)
        }
        Fetcher::Remote(spec) => {
            modpkg_pacote::remote::RemoteFetcher::new(cfg, spec).packument(tag)
        }
    }
}

fn render(
    cfg: &modpkg_config::Config,
    pkg: &str,
    fields: &[String],
    json: bool,
    fetch: impl FnOnce(&modpkg_config::Config, &PackageSpec) -> Result<Value, String>,
    mut emit: impl FnMut(String),
) -> Result<Option<Value>, String> {
    let spec = npa(pkg, Path::new(".")).map_err(super::install::argument_error)?;
    let n = spec.sub_spec.as_deref().unwrap_or(&spec);
    if n.kind == Kind::Git && !matches!(cfg.get("allow-git"), Some("all" | "root")) {
        return Err(format!(
            "EALLOWGIT: {}: Fetching packages of type \"git\" have been disabled",
            n.save_spec.as_deref().unwrap_or(pkg)
        ));
    }
    if n.kind == Kind::Directory && cfg.get("allow-directory") == Some("none") {
        return Err(
            "EALLOWDIRECTORY: Fetching packages of type \"directory\" have been disabled".into(),
        );
    }
    let pack = fetch(cfg, n)?;
    if !pack.is_object() {
        return Err("EJSONPARSE: expected registry metadata".into());
    }
    let name = n
        .name
        .as_deref()
        .or_else(|| pack["name"].as_str())
        .ok_or("Missing package name")?
        .to_string();
    // pacote fetches an alias target, but view.js #getData selects
    // versions using the original npa request, including its npm: prefix.
    let wanted = if spec.raw_spec == "*" || matches!(spec.kind, Kind::Directory | Kind::Git) {
        cfg.get("tag").unwrap_or("latest")
    } else {
        &spec.raw_spec
    };
    // #packageOutput labels multi-version field results with pckmnt._id.
    let id = if json || fields.is_empty() {
        None
    } else {
        pack.get("_id").cloned()
    };
    let pretty = !json && fields.is_empty();
    let metadata = if pretty {
        serde_json::json!({"keywords":pack["keywords"],"maintainers":pack["maintainers"],"time":pack["time"],"dist-tags":pack["dist-tags"]})
    } else {
        Value::Null
    };
    let rows = select(cfg, pack, wanted, fields, pretty)?;
    if rows.is_empty() {
        return Ok(None);
    }
    if json {
        return Ok(Some(json_result(rows)));
    }
    let color = cfg.color_for_tty(std::io::stdout().is_terminal());
    // npm keeps the field labels enabled once any version has multiple fields.
    let mut include_fields = false;
    for (v, row, expanded) in &rows {
        if fields.is_empty() {
            let title = row["name"].as_str().unwrap_or(&name);
            display::summary(cfg, title, v, row, &metadata, &mut emit)?;
            continue;
        }
        if let Some(obj) = row.as_object() {
            include_fields |= obj.len() > 1;
            let version = if rows.len() > 1 {
                format!("{}@{v} ", interpolated(id.as_ref())?)
            } else {
                String::new()
            };
            for k in obj.keys() {
                let field = if include_fields && !k.is_empty() {
                    format!("{k} = ")
                } else {
                    String::new()
                };
                let field_value = match expanded.get(k) {
                    Some(true) => row.get(k),
                    Some(false) => None,
                    None => queryable::get(row, k),
                };
                let value = match field_value {
                    // Queryable unwraps an empty array to JS undefined only
                    // for text output. Missing fields have no key in row.
                    None => display::paint(color, 90, "undefined"),
                    Some(Value::String(s)) if version.is_empty() && !include_fields => {
                        // #packageOutput trims before format.js handles
                        // controls, including C1 characters such as U+0085.
                        let text = s.trim_matches(|c: char| {
                            (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
                        });
                        if text.is_empty() {
                            continue;
                        }
                        terminal_lines(text).into_owned()
                    }
                    Some(val) => super::pkg::inspect_field(val, color),
                };
                emit(format!(
                    "{}{value}",
                    terminal_lines(&format!("{version}{field}"))
                ));
            }
        }
    }
    Ok(None)
}

// Completion never fetches on shell input. Enumerate fields only when the
// packument is already available in the registry cache.
pub(super) fn completion(raw: &str) -> Option<Vec<String>> {
    let spec = npa(raw, Path::new(".")).ok()?;
    let name = spec.name.as_deref()?;
    let (cfg, _) = super::config::parse_options(&["--offline".into()]).ok()?;
    let url = super::ping::endpoint(cfg.registry_for(name), spec.escaped_name.as_deref()?).ok()?;
    let mut doc = modpkg_pacote::registry::packument(url.as_str(), &cfg).ok()?;
    let version = doc["dist-tags"][cfg.get("tag").unwrap_or("latest")].as_str()?;
    let latest = doc["versions"][version].clone();
    let mut versions = doc["versions"]
        .as_object()?
        .keys()
        .filter_map(|v| SemVer::parse(v).ok())
        .collect::<Vec<_>>();
    versions.sort();
    doc["versions"] = Value::Array(versions.into_iter().map(|v| v.to_string().into()).collect());
    fn fields(data: &Value, base: &str, out: &mut Vec<String>) {
        for (key, v) in data.as_object().into_iter().flatten() {
            if key.starts_with('_') || key.contains('.') {
                continue;
            }
            let name = if base.is_empty() {
                key.clone()
            } else {
                format!("{base}.{key}")
            };
            out.push(name.clone());
            if let Some(items) = v.as_array() {
                for (i, val) in items.iter().enumerate() {
                    if val.is_object() {
                        fields(val, &name, out);
                    } else {
                        out.push(format!("{name}[{i}]"));
                    }
                }
            } else if v.is_object() {
                fields(v, &name, out);
            }
        }
    }
    let mut out = vec![];
    fields(&doc, "", &mut out);
    fields(&latest, "", &mut out);
    Some(out)
}

#[cfg(test)]
mod tests;
