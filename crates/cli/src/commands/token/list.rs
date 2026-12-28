//! Output for already projected token rows. The caller owns secret filtering.
use serde_json::Value;
use std::fmt::Write;

pub(super) fn render(rows: &[Value], json: bool, parseable: bool) -> String {
    if json {
        return format!("{}\n", serde_json::to_string_pretty(rows).unwrap());
    }
    let mut out = String::new();
    if parseable {
        out.push_str("key\ttoken\tid\tname\tcreated\treadonly\tCIDR whitelist\n");
    }
    for row in rows {
        let field = |key: &str| row[key].as_str().unwrap_or_default();
        let id = field("id");
        let name = field("name");
        let created = field("created");
        let token = field("token");
        let ranges = row["cidr_whitelist"].as_array().map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",")
        });
        if parseable {
            writeln!(
                out,
                "{}\t{token}\t{id}\t{name}\t{created}\t{}\t{}",
                field("key"),
                row["readonly"] == true,
                ranges.as_deref().unwrap_or_default()
            )
            .unwrap();
        } else {
            writeln!(
                out,
                "Token {token}… with id {id} name {name} created {}",
                created.chars().take(10).collect::<String>()
            )
            .unwrap();
            if let Some(ranges) = ranges {
                writeln!(out, "with IP whitelist: {ranges}").unwrap();
            }
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Synthetic rows from npm/cli test/lib/commands/token.js. The CLI
    // redaction policy is independently exercised in registry_accounts.
    fn rows() -> Vec<Value> {
        let now = "2026-01-02T03:04:05.000Z";
        let keys = ["abcd1234abcd1234", "abcd1256"];
        vec![
            json!({"key":keys[0],"token":"efgh5678efgh5678","name":"abcd001",
                "id":super::super::public_id(keys[0], &keys),"readonly":false,
                "created":now,"updated":now,"cidr_whitelist":null}),
            json!({"key":keys[1],"token":"hgfe8765","name":"abcd002",
                "id":super::super::public_id(keys[1], &keys),"readonly":true,
                "created":now,"updated":now,"cidr_whitelist":["192.168.1.1/32"]}),
        ]
    }

    #[test]
    fn list() {
        assert_eq!(
            render(&rows(), false, false),
            concat!(
                "Token efgh5678efgh5678… with id abcd123 name abcd001 created 2026-01-02\n\n",
                "Token hgfe8765… with id abcd125 name abcd002 created 2026-01-02\n",
                "with IP whitelist: 192.168.1.1/32\n\n",
            )
        );
    }

    #[test]
    fn list_json() {
        let rows = rows();
        let actual: Vec<Value> = serde_json::from_str(&render(&rows, true, false)).unwrap();
        assert_eq!(actual, rows);
        assert_eq!(actual[1]["id"], "abcd125");
    }

    #[test]
    fn list_parseable() {
        assert_eq!(
            render(&rows(), false, true),
            concat!(
                "key\ttoken\tid\tname\tcreated\treadonly\tCIDR whitelist\n",
                "abcd1234abcd1234\tefgh5678efgh5678\tabcd123\tabcd001\t2026-01-02T03:04:05.000Z\tfalse\t\n",
                "abcd1256\thgfe8765\tabcd125\tabcd002\t2026-01-02T03:04:05.000Z\ttrue\t192.168.1.1/32\n",
            )
        );
    }
}
