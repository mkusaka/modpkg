//! Human and parseable labels from npm/cli lib/commands/ls.js.
use super::{Item, Node};
use serde_json::Value;

#[derive(Clone, Copy, Default)]
pub(super) struct Display {
    pub color: bool,
    pub ascii: bool,
    pub long: bool,
}

impl Display {
    pub fn paint(self, style: u8, text: &str) -> String {
        if self.color {
            let reset = if style == 2 { 22 } else { 39 };
            // A matched workspace is already blue. Chalk reopens the
            // outer highlight after every nested foreground reset.
            if text.contains('\x1b') {
                let open = format!("\x1b[{style}m");
                let close = format!("\x1b[{reset}m");
                let nested = text.replace(&close, &format!("{close}{open}"));
                return format!("{open}{nested}{close}");
            }
            format!("\x1b[{style}m{text}\x1b[{reset}m")
        } else {
            text.to_owned()
        }
    }
    pub fn line(self, text: &str) {
        if self.color {
            println!("\x1b[0m{text}\x1b[0m");
        } else {
            println!("{text}");
        }
    }

    pub fn human(self, items: &[Item<'_>], index: usize, prefix: &str) {
        let kids: Vec<_> = items[index]
            .children
            .iter()
            .copied()
            .filter(|&i| items[i].include)
            .collect();
        let bar = if self.ascii { "|" } else { "│" };
        if index == 0 && kids.is_empty() {
            self.line(if self.ascii {
                "`-- (empty)"
            } else {
                "└── (empty)"
            });
        }
        for (i, &child) in kids.iter().enumerate() {
            let last = i + 1 == kids.len();
            let item = &items[child];
            let more = item.children.iter().any(|&i| items[i].include);
            let branch = match (self.ascii, last, more) {
                (true, true, _) => "`--",
                (true, false, _) => "+--",
                (false, true, true) => "└─┬",
                (false, true, false) => "└──",
                (false, false, true) => "├─┬",
                (false, false, false) => "├──",
            };
            self.line(&format!("{prefix}{branch} {}", item.label));
            let prefix = format!("{prefix}{} ", if last { " " } else { bar });
            if self.long {
                let pad = if more { bar } else { " " };
                for line in item.description.split('\n') {
                    self.line(&format!("{prefix}{pad} {line}"));
                }
            }
            self.human(items, child, &prefix);
        }
    }
}

pub(super) fn extension(value: &Value) -> String {
    let mut parts = Vec::new();
    for field in [
        "dependencies",
        "optionalDependencies",
        "peerDependencies",
        "peerDependenciesMeta",
    ] {
        for name in value[field]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            parts.push(format!("{field}.{name}"));
        }
    }
    parts.join(", ")
}

pub(super) fn id(node: &Node) -> String {
    let name = if node.package_name() != node.name {
        format!("{}@npm:{}", node.name, node.package_name())
    } else {
        node.name.clone()
    };
    format!("{name}@{}", node.version.as_deref().unwrap_or_default())
}
