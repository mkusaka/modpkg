//! npm/cli lib/utils/sbom-cyclonedx.js.
use super::*;

fn component(item: &Item, kind: &str) -> Value {
    let pkg = &item.node.package;
    let mut properties = vec![];
    for (name, active) in [
        ("development", item.flags.dev),
        ("private", pkg["private"] == true),
        ("extraneous", item.flags.extraneous),
        ("bundled", pkg["inBundle"] == true),
    ] {
        if active {
            properties.push(json!({"name":format!("cdx:npm:package:{name}"),"value":"true"}))
        }
    }
    let mut references = vec![];
    if let Some(url) = &item.resolved {
        references.push(json!({"type":"distribution","url":url}));
    }
    for (kind, value) in [
        ("vcs", &pkg["repository"]["url"]),
        ("website", &pkg["homepage"]),
        ("issue-tracker", &pkg["bugs"]["url"]),
    ] {
        if let Some(url) = value.as_str().and_then(public_url) {
            references.push(json!({"type":kind,"url":url}))
        }
    }
    let scope = if item.flags.optional || item.flags.dev_optional {
        "optional"
    } else {
        "required"
    };
    let mut component = json!({"bom-ref":item.id,"type":kind,"name":item.node.package_name(),"version":item.node.version,
        "scope":scope,"purl":item.purl,"properties":properties,"externalReferences":references});
    if let Some(author) = pkg["author"]["name"]
        .as_str()
        .or_else(|| pkg["author"].as_str())
    {
        component["author"] = author.into()
    }
    if let Some(desc) = pkg["description"].as_str() {
        component["description"] = desc.into()
    }
    if let Some((alg, digest)) = &item.hash {
        component["hashes"] = json!([{"alg":alg.replace("SHA","SHA-"),"content":digest}]);
    }
    if let Some(license) = &item.license {
        if ::spdx::license_id(license).is_some() {
            component["licenses"] = json!([{"license":{"id":license}}])
        } else if ::spdx::Expression::parse(license).is_ok() {
            component["licenses"] = json!([{"expression":license}])
        }
    }
    component
}

pub(super) fn output(report: &Report) -> Value {
    let components: Vec<_> = report
        .items
        .iter()
        .skip(1)
        .map(|item| component(item, "library"))
        .collect();
    let dependencies: Vec<_> = report
        .items
        .iter()
        .zip(&report.edges)
        .map(|(item, edges)| {
            let mut seen = HashSet::new();
            let depends: Vec<_> = edges
                .iter()
                .filter_map(|&(i, _)| seen.insert(i).then_some(&report.items[i].id))
                .collect();
            json!({"ref":item.id,"dependsOn":depends})
        })
        .collect();
    let phase = if report.frozen { "pre-build" } else { "build" };
    json!({"$schema":"http://cyclonedx.org/schema/bom-1.5.schema.json","bomFormat":"CycloneDX","specVersion":"1.5",
        "serialNumber":format!("urn:uuid:{}",report.uuid),"version":1,"metadata":{"timestamp":report.timestamp,"lifecycles":[{"phase":phase}],
        "tools":[{"vendor":"modpkg","name":"cli","version":env!("CARGO_PKG_VERSION")}],"component":component(&report.items[0],&report.package_type)},
        "components":components,"dependencies":dependencies})
}
