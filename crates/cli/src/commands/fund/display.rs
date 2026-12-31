//! Group packages by the first funding URL while preserving depth-first order.
use super::{printable, sources};
use serde_json::Value;
use std::{collections::HashMap, fmt::Write};

struct Item {
    label: String,
    children: Vec<usize>,
}
#[derive(Default)]
struct Layout {
    urls: HashMap<String, usize>,
    items: Vec<Item>,
    unicode: bool,
    color: bool,
}
impl Layout {
    fn branch(&self, last: bool) -> &'static str {
        match (self.unicode, last) {
            (true, true) => "└── ",
            (true, false) => "├── ",
            (false, true) => "`-- ",
            (false, false) => "+-- ",
        }
    }
    fn pipe(&self) -> &'static str {
        if self.unicode { "│ " } else { "| " }
    }
    fn collect(&mut self, name: &str, pkg: &Value) -> Result<Option<usize>, String> {
        let title = printable(name, pkg)?;
        let url = sources(&pkg["funding"])
            .first()
            .and_then(|s| s["url"].as_str());
        let current = self.items.len();
        let duplicate = url.and_then(|url| self.urls.get(url)).copied();
        if let Some(index) = duplicate {
            let comma = if self.color { "\x1b[2m,\x1b[22m" } else { "," };
            write!(self.items[index].label, "{comma} {title}").unwrap();
        } else {
            let label = if let Some(url) = url {
                self.urls.insert(url.to_owned(), current);
                let link = if self.color {
                    format!("\x1b[34m{url}\x1b[39m")
                } else {
                    url.to_owned()
                };
                format!("{link}\n{}{title}", self.branch(true))
            } else {
                title
            };
            self.items.push(Item {
                label,
                children: vec![],
            });
        }
        let mut children = Vec::new();
        for (name, child) in pkg["dependencies"].as_object().into_iter().flatten() {
            if let Some(index) = self.collect(name, child)? {
                children.push(index);
            }
        }
        if duplicate.is_some() {
            return Ok(None);
        }
        self.items[current].children = children;
        Ok(Some(current))
    }
    fn render(&self, i: usize, prefix: &str, out: &mut String) {
        let item = &self.items[i];
        let mut lines = item.label.lines();
        writeln!(out, "{}", lines.next().unwrap_or_default()).unwrap();
        for line in lines {
            writeln!(
                out,
                "{prefix}{}{line}",
                if item.children.is_empty() {
                    "  "
                } else {
                    self.pipe()
                }
            )
            .unwrap();
        }
        for (idx, &child) in item.children.iter().enumerate() {
            let last = idx + 1 == item.children.len();
            write!(out, "{prefix}{}", self.branch(last)).unwrap();
            self.render(
                child,
                &format!("{prefix}{}", if last { "  " } else { self.pipe() }),
                out,
            );
        }
    }
}
pub(super) fn human(info: &Value, unicode: bool, color: bool) -> Result<String, String> {
    let mut tree = Layout {
        unicode,
        color,
        ..Default::default()
    };
    let name = modpkg_package_json::field_label(&info["name"])?;
    let mut output = String::new();
    if let Some(root) = tree.collect(&name, info)? {
        tree.render(root, "", &mut output);
    }
    Ok(output)
}
