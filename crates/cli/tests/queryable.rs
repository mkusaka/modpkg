//! npm/cli test/lib/utils/queryable.js (ISC). The JSON fixture contains
//! upstream setter operations and expected states, with sparse slots as null.
#[path = "../src/utils/queryable.rs"]
mod queryable;
use queryable::{get, query, setter};
use serde_json::{Value, json};

fn project(data: &Value, keys: &[&str]) -> Value {
    query(
        data,
        &keys.iter().copied().map(String::from).collect::<Vec<_>>(),
    )
    .unwrap()
}

#[test]
fn getters() {
    let data = json!({
        "o":"o","single":["item"],"w":["a","b","c"],
        "list":[{"name":"first"},{"name":"second"}],"foo":{"bar":"bar","baz":"baz"},
        "lorem":{"ipsum":"ipsum","dolor":["a","b","c",{"sit":["amet"]}]},
        "a":[[[{"b":[[{"c":"d"}]]}]]]
    });
    assert_eq!(
        project(&data, &["foo.baz", "lorem.dolor[0]"]),
        json!({"foo.baz":"baz","lorem.dolor[0]":"a"})
    );
    for (key, expected) in [
        ("foo.bar", "bar"),
        ("lorem.dolor[3].sit[0]", "amet"),
        ("a[0][0][0].b[0][0].c", "d"),
        ("o", "o"),
        ("single", "item"),
    ] {
        let projection = project(&data, &[key]);
        assert_eq!(get(&projection, key), Some(&json!(expected)));
    }
    assert_eq!(
        project(&data, &["list.name"]),
        json!({"list[0].name":"first","list[1].name":"second"})
    );
    assert_eq!(project(&data, &["w"]), json!({"w":["a","b","c"]}));
    for key in ["missing", "missing[bar]", "foo.missing"] {
        let projection = project(&data, &[key]);
        assert!(get(&projection, key).is_none());
    }
    for key in ["lorem.dolor[]", "lorem.dolor[].sit[0]"] {
        assert!(
            query(&data, &[key.into()])
                .unwrap_err()
                .starts_with("EINVALIDSYNTAX")
        );
    }
    assert_eq!(project(&data, &[""]), json!({"":data}));
    assert_eq!(project(&data, &["single"]), json!({"single":["item"]}));
}

#[test]
fn no_data_object() {
    for data in [Value::Null, json!(1)] {
        assert!(
            query(&data, &[])
                .unwrap_err()
                .starts_with("ENOQUERYABLEOBJ")
        );
    }
}

fn fixture(name: &str, total: usize, mut targets: Value) {
    let cases: Value = serde_json::from_str(include_str!("fixtures/queryable.json")).unwrap();
    let steps = cases[name].as_array().unwrap();
    assert_eq!(steps.len(), total);
    for step in steps {
        let target = &mut targets[step["target"].as_str().unwrap()];
        let key = step["key"].as_str().unwrap();
        let result = setter(
            target,
            key,
            Some(step["value"].clone()),
            step["force"] == true,
        );
        if let Some(error) = step["error"].as_str() {
            assert!(result.unwrap_err().starts_with(error), "{key}");
        } else {
            result.unwrap();
            let actual = step["property"].as_str().map_or(&*target, |k| &target[k]);
            assert_eq!(actual, &step["expected"], "{key}");
        }
    }
}

#[test]
fn properties() {
    fixture("properties", 13, json!({"q":{"foo":{"bar":"bar"}},"qq":{}}));
}

#[test]
fn arrays() {
    fixture(
        "arrays",
        27,
        json!({"q":{},"qq":{},"qqq":{"arr":["a","b"]},"qqqq":{"arr":["a","b"]},"qqqqq":{"arr":[null]}}),
    );
}

#[test]
fn delete() {
    let mut data = json!({"foo":{"bar":{"lorem":"lorem"}}});
    setter(&mut data, "foo.bar.lorem", None, false).unwrap();
    assert_eq!(data, json!({"foo":{"bar":{}}}));
    setter(&mut data, "foo", None, false).unwrap();
    assert_eq!(data, json!({}));
    for (input, remove, expected) in [
        ("foo.a.b.c[0]", "foo.a.b.c[0]", json!([])),
        (
            "foo.a.b.c[1][0].foo.bar[0][0]",
            "foo.a.b.c[1]",
            json!([null]),
        ),
    ] {
        setter(&mut data, input, Some(json!("value")), false).unwrap();
        setter(&mut data, remove, None, false).unwrap();
        assert_eq!(data, json!({"foo":{"a":{"b":{"c":expected}}}}));
    }
}
#[test]
fn inspect() {
    let mut data = json!({});
    setter(&mut data, "foo.bar[0].baz", Some(json!("baz")), false).unwrap();
    assert_eq!(
        format!("{data:?}"),
        format!("{:?}", json!({"foo":{"bar":[{"baz":"baz"}]}}))
    );
}

#[test]
fn brackets() {
    let mut data = json!({});
    setter(
        &mut data,
        "[iLoveBrackets]",
        Some(json!("seriously?")),
        false,
    )
    .unwrap();
    assert_eq!(data, json!({"[iLoveBrackets]":"seriously?"}));
    assert_eq!(
        get(&project(&data, &["[iLoveBrackets]"]), "[iLoveBrackets]"),
        Some(&json!("seriously?"))
    );
    setter(&mut data, "[0]", Some(json!("-.-")), false).unwrap();
    assert_eq!(data, json!({"[iLoveBrackets]":"seriously?","[0]":"-.-"}));
}

#[test]
fn forbidden_keys() {
    for key in [
        "__proto__.scripts.postinstall",
        "constructor.scripts.postinstall",
        "prototype.scripts.postinstall",
        "a.__proto__.scripts.postinstall",
        "foo[__proto__].scripts.postinstall",
        "__proto__.scripts",
    ] {
        for value in [Some(json!("cmd")), None] {
            let original = json!({"name":"demo","scripts":{"postinstall":"x"}});
            let mut data = original.clone();
            assert!(
                setter(&mut data, key, value, false)
                    .unwrap_err()
                    .starts_with("EFORBIDDENKEY")
            );
            assert_eq!(data, original);
        }
    }
}

#[test]
fn missing_paths_stop_before_append_and_unpaired_brackets_are_literal() {
    let mut data = json!({"name":"demo","list":[{"name":"one"}]});
    assert_eq!(
        project(&data, &["missing[]", "list[4].value[]", "name"]),
        json!({"name":"demo"})
    );
    assert!(query(&data, &["list[]".into()]).is_err());
    let key = "scripts.test[unit";
    setter(&mut data, key, Some(json!("node test")), false).unwrap();
    assert_eq!(data["scripts"]["test[unit"], "node test");
    assert_eq!(project(&data, &[key]), json!({(key):"node test"}));
    setter(&mut data, key, None, false).unwrap();
    assert_eq!(data["scripts"], json!({}));
}

#[test]
fn view_distinguishes_an_absent_field_from_an_empty_array() {
    let data = json!({"items":[]});
    let missing = queryable::view(&data, &["missing".into()]).unwrap();
    assert!(missing.is_none());
    let (result, _) = queryable::view(&data, &["items".into()]).unwrap().unwrap();
    assert_eq!(result, data);
}
