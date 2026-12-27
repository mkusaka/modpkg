//! npm/cli workspaces/arborist/test/shrinkwrap.js, "construct metadata from
//! node and package data". Expected JSON is the corresponding tap-snapshots
//! entry "data calculated from nodes themselves" at 7acc37758c66bd6c.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};

#[test]
fn construct_metadata_from_nodes_and_package_data() {
    let expected: Value =
        serde_json::from_str(include_str!("fixtures/shrinkwrap-metadata.json")).unwrap();
    let target_git =
        "git+ssh://git@github.com/isaacs/foobarbaz.git#aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let mut packages = json!({
        "":{
            "name":"root",
            "dependencies":{"a":"","link":"","link2":"","link3":""},
            "devDependencies":{"d":"","e":"https://foo.com/e.tgz","devit":""},
            "optionalDependencies":{"optin":""},
            "peerDependencies":{"peer":""},
            "scripts":{"install":"true"}
        },
        "node_modules/a":{"name":"a","version":"1.2.3","resolved":"https://example.com/a.tgz","integrity":"sha512-helloyesthisisdog"},
        "node_modules/peer":{"name":"peer","version":"1.2.3","dependencies":{"peerdep":""},"resolved":"https://peer.com/peer.tgz","integrity":"sha512-peerpeerpeer"},
        "node_modules/peer/node_modules/peerdep":{"version":"1.2.3","resolved":"https://peer.com/peerdep.tgz","integrity":"sha512-peerdeppeerdep"},
        "node_modules/e":{
            "version":"1.2.3","resolved":"https://foo.com/e.tgz",
            "dependencies":{"tgz":"","tgz-pkg-resolved":""},
            "license":{"type":"blurb","url":"http://example.com/"}
        },
        "node_modules/tgz":{
            "version":"1.2.3","funding":{"url":"https://example.com/"},"engines":{"node":">=10"},
            "os":["any","!win32"],"cpu":["x64"],"libc":["glibc"],"resolved":"file:archives/tarball.tgz"
        },
        "node_modules/tgz-pkg-resolved":{
            "version":"1.2.3","funding":{"url":"https://example.com/"},
            "resolved":"file:archives/tarball-pkg-resolved.tgz","_integrity":"sha512-tarball/package/resolved/integrity"
        },
        "node_modules/link":{"link":true,"resolved":"target"},
        "target":{"name":"link","version":"1.2.3","funding":"https://example.com/payme","resolved":target_git},
        "node_modules/link3":{"link":true,"resolved":"realPkg"},
        "realPkg":{"name":"link3","version":"1.2.3","funding":"https://example.com/payme","resolved":target_git},
        "node_modules/optin":{"version":"1.2.3","dependencies":{"devo":""}},
        "node_modules/devit":{"version":"1.2.3","dependencies":{"devo":""}},
        "node_modules/devo":{"version":"1.2.3"},
        "node_modules/d":{
            "version":"1.2.3","bundleDependencies":["bundled"],
            "dependencies":{"e":"1.2.3","bundled":"npm:not-bundled-tho@*","git-dep":"github:foo/bar"}
        },
        "node_modules/d/node_modules/bundled":{"name":"not-bundled-tho","version":"1.2.3","inBundle":true},
        "node_modules/d/node_modules/git-dep":{"version":"1.2.3","resolved":"git+ssh://git@github.com/foo/bar.git#0000000000000000000000000000000000000000"},
        "node_modules/nopkg":{}
    });
    for version in [None, Some("1.2.3")] {
        if let Some(version) = version {
            packages[""]["version"] = version.into();
        }
        // The input represents live package data, so old lock metadata must
        // not be used to retain fields unrelated to the manifest.
        let tree = Arborist::load_from_shrinkwrap(
            Shrinkwrap::from_json(json!({"lockfileVersion":3,"packages":packages})).unwrap(),
            None,
        )
        .unwrap();
        let actual = tree.lockfile_v3().unwrap();
        if version.is_none() {
            let mut root = expected["packages"][""].clone();
            root.as_object_mut().unwrap().shift_remove("version");
            assert_eq!(actual["packages"][""], root);
        } else {
            for (location, meta) in expected["packages"].as_object().unwrap() {
                assert_eq!(&actual["packages"][location], meta, "{location}");
            }
            assert_eq!(actual, expected);
        }
    }
}
