//! Port of lib/format-diff.js and should-print-patch.js.
use super::{Options, untar::Source};
use similar::{Algorithm, DiffTag, capture_diff_slices, group_diff_ops};
use std::{fmt::Write, path::Path, sync::OnceLock};

pub(super) fn binary(name: &str) -> bool {
    // sindresorhus/binary-extensions v3.1.0. See LICENSE.binary-extensions.
    static EXTENSIONS: OnceLock<Vec<&'static str>> = OnceLock::new();
    let list = EXTENSIONS.get_or_init(|| {
        serde_json::from_str(include_str!("binary-extensions.json")).expect("binary extension list")
    });
    let path = Path::new(name);
    let extension = path
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix('.'))
        .or_else(|| path.extension().and_then(|s| s.to_str()))
        .unwrap_or_default();
    list.contains(&extension)
}

fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

fn line(out: &mut String, marker: char, text: &str) {
    out.push(marker);
    // format-diff.js strips a single tab immediately before each LF in
    // the rendered patch, including LF added for an unterminated line.
    let body = text.strip_suffix('\n').unwrap_or(text);
    out.push_str(body.strip_suffix('\t').unwrap_or(body));
    out.push('\n');
    if !text.ends_with('\n') {
        out.push_str("\\ No newline at end of file\n")
    }
}

fn patch(out: &mut String, left: &[u8], right: &[u8], opts: &Options) {
    let a = String::from_utf8_lossy(left);
    let b = String::from_utf8_lossy(right);
    let old: Vec<_> = a.split_inclusive('\n').collect();
    let new: Vec<_> = b.split_inclusive('\n').collect();
    let ops = if opts.ignore_space {
        let old: Vec<_> = old.iter().map(|s| s.trim_matches(js_space)).collect();
        let new: Vec<_> = new.iter().map(|s| s.trim_matches(js_space)).collect();
        capture_diff_slices(Algorithm::Myers, &old, &new)
    } else {
        capture_diff_slices(Algorithm::Myers, &old, &new)
    };
    for group in group_diff_ops(ops, opts.unified.min(old.len().max(new.len()))) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let a = first.old_range().start..last.old_range().end;
        let b = first.new_range().start..last.new_range().end;
        writeln!(
            out,
            "@@ -{},{} +{},{} @@",
            a.start + usize::from(!a.is_empty()),
            a.len(),
            b.start + usize::from(!b.is_empty()),
            b.len()
        )
        .unwrap();
        for op in group {
            let (tag, a, b) = op.as_tag_tuple();
            if tag == DiffTag::Equal {
                for text in &new[b] {
                    line(out, ' ', text)
                }
            } else {
                for text in &old[a] {
                    line(out, '-', text)
                }
                for text in &new[b] {
                    line(out, '+', text)
                }
            }
        }
    }
}

pub fn format(before: &Source, after: &Source, opts: &Options) -> String {
    let mut out = String::new();
    let tag = if opts.tag_prefix.is_empty() {
        "v"
    } else {
        &opts.tag_prefix
    };
    let added = after
        .files
        .iter()
        .filter(|name| !before.refs.contains_key(*name));
    for name in before.files.iter().chain(added) {
        let left = before.refs.get(name);
        let right = after.refs.get(name);
        if left == right {
            continue;
        }
        if opts.name_only {
            writeln!(out, "{name}").unwrap();
            continue;
        }
        let start = out.len();
        let a = format!("{}{name}", opts.src_prefix);
        let b = format!("{}{name}", opts.dst_prefix);
        writeln!(out, "diff --git {a} {b}").unwrap();
        let (mode, mode_lines) = match (left, right) {
            (Some(l), Some(r)) if l.mode == r.mode => (l.mode.as_str(), 0),
            (Some(l), Some(r)) => {
                writeln!(out, "old mode {}\nnew mode {}", l.mode, r.mode).unwrap();
                ("", 2)
            }
            (Some(l), None) => {
                writeln!(out, "deleted file mode {}", l.mode).unwrap();
                ("", 1)
            }
            (None, Some(r)) => {
                writeln!(out, "new file mode {}", r.mode).unwrap();
                ("", 1)
            }
            _ => unreachable!(),
        };
        writeln!(
            out,
            "index {tag}{}..{tag}{} {mode}",
            before.version, after.version
        )
        .unwrap();
        let print = opts.text || !binary(name);
        if a == b && print {
            writeln!(out, "Index: {a}").unwrap();
        }
        writeln!(out, "--- {a}").unwrap();
        writeln!(out, "+++ {b}").unwrap();
        let old = left.map_or(&[][..], |f| f.data.as_slice());
        let new = right.map_or(&[][..], |f| f.data.as_slice());
        if print {
            patch(&mut out, old, new, opts);
        }
        if opts.color {
            // patch.split(/^/m) counts the four normal headers plus mode
            // lines. An extra Index line or a separator inside a filename
            // can move --- and +++ into the body.
            let text = out.split_off(start);
            let header_end = text
                .split_inclusive(['\n', '\r', '\u{2028}', '\u{2029}'])
                .take(4 + mode_lines)
                .map(str::len)
                .sum();
            let (header, body) = text.split_at(header_end);
            color_lines(&mut out, header, true);
            color_lines(&mut out, body, false);
        }
    }
    out.trim_matches(js_space).into()
}

fn color_lines(out: &mut String, text: &str, header: bool) {
    // Header coloring excludes CR and LF. The patch uses JavaScript
    // multiline regexes, whose anchors and dots also stop at LS and PS.
    let boundary = |c| matches!(c, '\n' | '\r') || !header && matches!(c, '\u{2028}' | '\u{2029}');
    for part in text.split_inclusive(boundary) {
        let mut line = part.trim_end_matches(boundary);
        let code = if header {
            34
        } else if line.starts_with("@@")
            && let Some(last) = line.rfind("@@").filter(|&i| i > 2)
        {
            // /^@@.+@@/gm leaves any text after the final pair uncolored.
            line = &line[..last + 2];
            36
        } else if line.starts_with('-') {
            31
        } else if line.starts_with('+') {
            32
        } else {
            0
        };
        if code > 0 && !line.is_empty() {
            write!(out, "\x1b[{code}m{line}\x1b[39m{}", &part[line.len()..]).unwrap();
        } else {
            out.push_str(part);
        }
    }
}
