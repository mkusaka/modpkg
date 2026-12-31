//! npm/cli lib/utils/sbom-spdx.js.
use super::*;
const NONE: &str = "NOASSERTION";

fn package(item: &Item) -> Value {
    let pkg = &item.node.package;
    let mut result = json!({"name":item.node.package_name(),"SPDXID":item.spdx_id(),"versionInfo":item.node.version,
        "packageFileName":item.location,"downloadLocation":item.resolved.as_deref().unwrap_or(NONE),
        "filesAnalyzed":false,"homepage":pkg["homepage"].as_str().and_then(public_url).as_deref().unwrap_or(NONE),
        "licenseDeclared":item.license.as_deref().unwrap_or(NONE),"externalRefs":[{"referenceCategory":"PACKAGE-MANAGER","referenceType":"purl","referenceLocator":item.purl}]});
    if let Some(desc) = pkg["description"].as_str() {
        result["description"] = desc.into()
    }
    if let Some((alg, digest)) = &item.hash {
        result["checksums"] = json!([{"algorithm":alg,"checksumValue":digest}]);
    }
    result
}

pub(super) fn output(report: &Report) -> Value {
    let root = &report.items[0];
    let id = root.spdx_id();
    let namespace = format!(
        "http://spdx.org/spdxdocs/{}-{}-{}",
        root.node.package_name().replace('/', "%2f"),
        root.node.version.as_deref().unwrap_or_default(),
        report.uuid
    );
    let mut packages: Vec<_> = report.items.iter().map(package).collect();
    if !report.package_type.is_empty() {
        packages[0]["primaryPackagePurpose"] = report.package_type.to_ascii_uppercase().into();
    }
    let mut relationships = vec![
        json!({"spdxElementId":"SPDXRef-DOCUMENT","relatedSpdxElement":id,"relationshipType":"DESCRIBES"}),
    ];
    // npm deduplicates package descriptions by ID, but relationships by
    // physical source node. Aliases within one node still collapse below.
    for source in &report.sources {
        let item = &report.items[source.item];
        let edges = source
            .duplicate
            .as_ref()
            .map_or(&report.edges[source.item], |d| &d.0);
        let mut seen = HashSet::new();
        // npm's Node loads workspaces before ordinary dependencies.
        // SPDX emits relationships in that order, retaining each group's order.
        let workspaces = edges
            .iter()
            .filter(|(_, kind)| *kind == EdgeType::Workspace);
        let dependencies = edges
            .iter()
            .filter(|(_, kind)| *kind != EdgeType::Workspace);
        for &(index, edge) in workspaces.chain(dependencies) {
            let kind = match edge {
                EdgeType::Peer => "PREREQUISITE_FOR",
                EdgeType::Optional => "OPTIONAL_DEPENDENCY_OF",
                EdgeType::Dev => "DEV_DEPENDENCY_OF",
                _ => "DEPENDENCY_OF",
            };
            if seen.insert((index, kind)) {
                relationships.push(json!({"spdxElementId":report.items[index].spdx_id(),"relatedSpdxElement":item.spdx_id(),"relationshipType":kind}));
            }
        }
    }
    for source in &report.sources {
        let item = &report.items[source.item];
        if !source
            .duplicate
            .as_ref()
            .map_or(item.flags.extraneous, |d| d.1)
        {
            continue;
        }
        relationships.push(json!({"spdxElementId":item.spdx_id(),"relatedSpdxElement":id,"relationshipType":"OPTIONAL_DEPENDENCY_OF"}));
    }
    json!({"spdxVersion":"SPDX-2.3","dataLicense":"CC0-1.0","SPDXID":"SPDXRef-DOCUMENT","name":root.id,
        "documentNamespace":namespace,"creationInfo":{"created":report.timestamp,"creators":[format!("Tool: modpkg/cli-{}",env!("CARGO_PKG_VERSION"))]},
        "documentDescribes":[id],"packages":packages,"relationships":relationships})
}
