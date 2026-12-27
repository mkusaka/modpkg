//! npm/cli workspaces/arborist/test/index.js.
use modpkg_arborist::{self as api, Arborist, Edge, Link, Node, Shrinkwrap};
use std::any::TypeId;

#[test]
fn exports() {
    fn same<A: 'static, B: 'static>() {
        assert_eq!(TypeId::of::<A>(), TypeId::of::<B>());
    }
    same::<Arborist, api::arborist::Arborist>();
    same::<Node, api::node::Node>();
    same::<Link<'static>, api::link::Link<'static>>();
    same::<Edge, api::edge::Edge>();
    same::<Shrinkwrap, api::shrinkwrap::Shrinkwrap>();
}
