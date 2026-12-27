//! Ports of npm/cli workspaces/arborist/test/node.js, "shouldOmit method".
use modpkg_arborist::Flags;

#[test]
fn dev_optional_and_peer_match_their_own_omit_flags() {
    let dev = Flags {
        dev: true,
        ..Flags::default()
    };
    let optional = Flags {
        optional: true,
        ..Flags::default()
    };
    let peer = Flags {
        peer: true,
        ..Flags::default()
    };
    for node in [dev, optional, peer] {
        for omit in [dev, optional, peer] {
            assert_eq!(
                node.should_omit(omit),
                node == omit,
                "{node:?} with {omit:?}"
            );
        }
    }
}

#[test]
fn shared_dev_optional_requires_both_flags() {
    let node = Flags {
        dev_optional: true,
        ..Flags::default()
    };
    for dev in [false, true] {
        for optional in [false, true] {
            let omit = Flags {
                dev,
                optional,
                ..Flags::default()
            };
            assert_eq!(node.should_omit(omit), dev && optional, "{omit:?}");
        }
    }
}

#[test]
fn regular_dependencies_and_empty_omit() {
    let all = Flags {
        dev: true,
        optional: true,
        peer: true,
        ..Flags::default()
    };
    assert!(!Flags::default().should_omit(all));
    assert!(!Flags {
        dev: true,
        ..Flags::default()
    }
    .should_omit(Flags::default()));
}
