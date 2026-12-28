//! npm/cli workspaces/arborist/lib/dep-valid.js, case 'tag'.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::json;

#[test]
fn registry_tags_require_a_remote_resolution() {
    for (resolved, valid) in [
        ("https://registry.example.test/foo/-/foo-1.2.3.tgz", true),
        ("http://registry.example.test/foo/-/foo-1.2.3.tgz", true),
        ("https://github.com/example/fixture.git", false),
        ("git+https://github.com/example/fixture.git", false),
        ("file:foo-1.2.3.tgz", false),
        ("https://", false),
    ] {
        let lock = Shrinkwrap::from_json(json!({
            "lockfileVersion":3,
            "packages":{
                "":{"name":"root","dependencies":{"foo":"latest","alias":"npm:foo@next"}},
                "node_modules/foo":{"version":"1.2.3","resolved":resolved},
                "node_modules/alias":{"name":"foo","version":"1.2.3","resolved":resolved}
            }
        }))
        .unwrap();
        let tree = Arborist::load_from_shrinkwrap(lock, None).unwrap();
        for name in ["foo", "alias"] {
            let edge = &tree.root().unwrap().edges_out[name];
            assert_eq!(
                tree.edge_valid(edge),
                valid,
                "{name} resolved to {resolved}"
            );
            assert_eq!(tree.edge_error(edge), (!valid).then_some("INVALID"));
        }
    }
}
