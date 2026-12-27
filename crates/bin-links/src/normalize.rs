//! npm-normalize-package-bin v6.0.0. ISC, Copyright (c) npm, Inc.
use crate::Platform;
use serde_json::Value;
use std::path::PathBuf;

pub fn bins(pkg: &Value) -> Vec<(String, PathBuf)> {
    bins_for(pkg, Platform::native())
}

pub(crate) fn bins_for(pkg: &Value, platform: Platform) -> Vec<(String, PathBuf)> {
    let mut bins = Vec::<(String, PathBuf)>::new();
    let mut insert = |key: &str, value: &str| {
        let name = key
            .trim_end_matches(['/', '\\', ':'])
            .rsplit(['/', '\\', ':'])
            .next()
            .unwrap_or_default();
        if matches!(name, "" | "." | "..") {
            return;
        }
        let mut path = PathBuf::new();
        for part in value.split(['/', '\\']) {
            match part {
                "." | "" => (),
                ".." => {
                    path.pop();
                }
                _ if part.contains(':') && platform.is_windows() => return,
                _ => path.push(part),
            }
        }
        if path.as_os_str().is_empty() {
            return;
        }
        if let Some((_, target)) = bins.iter_mut().find(|(k, _)| k == name) {
            *target = path;
        } else {
            bins.push((name.to_owned(), path));
        }
    };
    match &pkg["bin"] {
        Value::String(v) => {
            if let Some(key) = pkg["name"].as_str() {
                insert(key, v);
            }
        }
        Value::Object(o) => {
            for (k, v) in o {
                if let Some(v) = v.as_str() {
                    insert(k, v);
                }
            }
        }
        Value::Array(a) => {
            for v in a.iter().filter_map(Value::as_str) {
                insert(v, v);
            }
        }
        _ => (),
    }
    bins
}
