//! Translation of @npmcli/git test/lines-to-revs.js.
use modpkg_git::{lines_to_revs, valid_sha};
const FIRST: &str = "be3270e5fdf0bcc8b0e93bac3f5543703367d9aa\tHEAD\nbe3270e5fdf0bcc8b0e93bac3f5543703367d9aa\trefs/heads/master\n682a9b7a7a452752f50f6adc998a702a88039ab6\trefs/tags/69.42.0\nbe3270e5fdf0bcc8b0e93bac3f5543703367d9aa\trefs/tags/69.42.0^{}\n993448b904674e9869b0e401ba20000ba181b9da\trefs/tags/699007199254740992.0.0\neb559271fa1147bd0a523e38545f0bda824b2380\trefs/tags/699007199254740992.0.0^{}\ndc6aac383c4ebcfbf10cc2368d5f3931ebed81f1\trefs/tags/asdf\n587741df0e273eedf2d492cc775388bb9cb3305e\trefs/tags/asdf^{}\n1195f7beeff67aa73dff96f1e1421a03fed461d3\trefs/tags/quux\nb98736b8f65c4c82684622dc5e07848245fedc8e\trefs/tags/quux^{}\na2bf227ee5209e927617863954c208fa52979d14\trefs/tags/version-1.2.3\neb559271fa1147bd0a523e38545f0bda824b2380\trefs/tags/version-1.2.3^{}";
const SECOND: &str = "90add9eed16ee6bff5869c006b7245946d881fea\tHEAD\n8e3a9b3579ab330238c06b761e7f1b5dc5b4ac6e5a96da4dd2fb3b7411009df8\trefs/heads/latest\n90add9eed16ee6bff5869c006b7245946d881fea\trefs/heads/master\n1111111111111111111111111111111111111111\trefs/pull/1/head\n2222222222222222222222222222222222222222\trefs/pull/1/merge\n9999999999999999999999999999999999999999\trefs/witaf/is/this^{}\n90add9eed16ee6bff5869c006b7245946d881fea\trefs/heads/master\nfc6d0a2c3aaccf4cba5aebe38c963b934942b34f\trefs/tags/69.42.0\n90add9eed16ee6bff5869c006b7245946d881fea\trefs/tags/69.42.0^{}\nb9ad1935ceee7c9bdfc4851743fd7994cf6838a6\trefs/tags/699007199254740992.0.0\n8e3a9b3579ab330238c06b761e7f1b5dc5b4ac6e5a96da4dd2fb3b7411009df8\trefs/tags/699007199254740992.0.0^{}\n4f0de9d26f02f67d77227bf4fcf10ec1549756b0\trefs/tags/asdf\n0000000000000000000000000000000000000000\t\nfc13b8fcdb7b036bdcdf76c8926033e2f1592362\trefs/tags/asdf^{}\n6a8378f1a56a1bb73e6f505194b2611b657efc69\trefs/tags/quux\n8c04f438e8f34620f056c7ef4f667ae4b14e55d4\trefs/tags/quux^{}\n574ed18efe056281a48bb97d4994d6ca2a00b9fb\trefs/tags/version-1.2.3\n8e3a9b3579ab330238c06b761e7f1b5dc5b4ac6e5a96da4dd2fb3b7411009df8\trefs/tags/version-1.2.3^{}";
#[test]
fn point_latest_at_head() {
    let r = lines_to_revs(FIRST);
    assert_eq!(r.dist_tags.len(), 2);
    assert_eq!(r.dist_tags["HEAD"], "69.42.0");
    assert_eq!(r.dist_tags["latest"], "69.42.0");
}

// npm/git v8.0.0 test/lines-to-revs.js "check the revs", extending
// the shaList consistency checks to numeric branch and tag aliases.
#[test]
fn numeric_aliases_precede_other_refs_in_each_revision_list() {
    let sha = "a".repeat(40);
    let lines = [
        "HEAD",
        "refs/tags/10",
        "refs/tags/2",
        "refs/heads/1",
        "refs/heads/01",
        "refs/heads/4294967295",
    ]
    .map(|name| format!("{sha}\t{name}"))
    .join("\n");
    let revs = lines_to_revs(&lines);
    let expected = [
        "1",
        "2",
        "10",
        "HEAD",
        "refs/tags/10",
        "refs/tags/2",
        "refs/heads/1",
        "01",
        "refs/heads/01",
        "4294967295",
        "refs/heads/4294967295",
    ];
    let keys: Vec<_> = revs.refs.keys().map(String::as_str).collect();
    assert_eq!(keys, expected);
    assert_eq!(revs.shas[sha.as_str()], expected);
}

// npm/git v8.0.0 test/lines-to-revs.js "check the revs" and
// lib/lines-to-revs.js linesToRevsReducer: the first match is validated once.
#[test]
fn version_tags_require_a_complete_suffix_before_loose_parsing() {
    let sha = "a".repeat(40);
    let long = "x".repeat(300);
    for (tag, expected) in [
        ("release-v1.2.3-".to_owned(), None),
        ("release-v1.2.3+".to_owned(), None),
        ("release-v1.2.3--".to_owned(), Some("1.2.3--")),
        ("1.2.3.4".to_owned(), Some("2.3.4")),
        (format!("v1.2.3-{long}-2.0.0"), None),
        (format!("v1.2.3+{long}.2.0.0"), None),
        (format!("{long}-v2.1.1"), Some("2.1.1")),
    ] {
        let revs = lines_to_revs(&format!("{sha}\trefs/tags/{tag}"));
        assert!(revs.refs.contains_key(&tag));
        let version = revs.versions.keys().next().map(String::as_str);
        assert_eq!(version, expected, "{tag}");
    }
}

// npm/git v8.0.0 lib/lines-to-revs.js peelTags and shaList, extending
// test/lines-to-revs.js "check the revs" with partial and reordered lists.
#[test]
fn only_remove_peeled_tag_records_when_their_base_exists() {
    let commit = "a".repeat(40);
    let object = "b".repeat(40);
    let peel = format!("{commit}\trefs/tags/v2.0.0^{{}}");
    let r = lines_to_revs(&format!("{peel}\n{commit}\tHEAD"));
    assert!(r.versions.is_empty());
    assert!(r.dist_tags.is_empty());
    assert_eq!(
        r.shas[commit.as_str()],
        ["v2.0.0^{}", "refs/tags/v2.0.0^{}", "HEAD"]
    );

    let r = lines_to_revs(&format!("{peel}\n{object}\trefs/tags/v2.0.0"));
    assert_eq!(r.versions["2.0.0"].sha, commit);
    assert_eq!(r.shas.len(), 1);
    assert_eq!(r.shas[commit.as_str()], ["v2.0.0", "refs/tags/v2.0.0"]);
}

// npm/git v8.0.0 lib/lines-to-revs.js linesToRevsReducer and distTags,
// extending test/lines-to-revs.js "check the revs" to colliding aliases.
#[test]
fn later_branch_alias_does_not_replace_a_version_tag_document() {
    let tag = "a".repeat(40);
    let branch = "b".repeat(40);
    let alias = "refs/heads/refs/tags/v1.2.3";
    let lines = format!("{tag}\tHEAD\n{tag}\trefs/tags/v1.2.3\n{branch}\t{alias}");
    let revs = lines_to_revs(&lines);
    assert_eq!(revs.refs["refs/tags/v1.2.3"].kind, "branch");
    assert_eq!(revs.refs["refs/tags/v1.2.3"].sha, branch);
    assert_eq!(revs.versions["1.2.3"].kind, "tag");
    assert_eq!(revs.versions["1.2.3"].sha, tag);
    assert_eq!(revs.dist_tags["HEAD"], "1.2.3");
    assert_eq!(revs.dist_tags["latest"], "1.2.3");
}

// npm/git v8.0.0 lib/lines-to-revs.js peelTags, extending the
// "check the revs" custom namespace fixture with a matching base.
#[test]
fn custom_refs_peel_without_becoming_package_versions() {
    let name = "refs/releases/v1.0.0";
    let object = format!("{}\t{name}", "a".repeat(40));
    let commit = "b".repeat(40);
    let peel = format!("{commit}\t{name}^{{}}");
    for lines in [format!("{object}\n{peel}"), format!("{peel}\n{object}")] {
        let revs = lines_to_revs(&lines);
        assert!(revs.versions.is_empty());
        assert!(revs.dist_tags.is_empty());
        assert_eq!(revs.refs.len(), 1);
        assert_eq!(revs.refs[name].kind, "other");
        assert_eq!(revs.refs[name].sha, commit);
        assert_eq!(revs.shas[commit.as_str()], [name]);
    }
}

#[test]
fn check_revs() {
    let r = lines_to_revs(SECOND);
    assert_eq!(r.dist_tags["HEAD"], "69.42.0");
    assert_eq!(r.dist_tags["latest"], "1.2.3");
    let version = &r.versions["1.2.3"];
    assert_eq!(version.reference, "version-1.2.3");
    assert_eq!(version.kind, "tag");
    assert_eq!(version.sha, r.refs["latest"].sha);
    assert!(!r.versions.contains_key("699007199254740992.0.0"));
    assert_eq!(r.refs["pull/1"].raw_ref, "refs/pull/1/head");
    assert_eq!(r.refs["pull/1/merge"].raw_ref, "refs/pull/1/merge");
    for name in [
        "latest",
        "master",
        "699007199254740992.0.0",
        "asdf",
        "quux",
        "version-1.2.3",
    ] {
        let doc = &r.refs[name];
        assert!(valid_sha(&doc.sha));
        assert_eq!(doc.reference, name);
        assert_eq!(
            doc.kind,
            if matches!(name, "latest" | "master") {
                "branch"
            } else {
                "tag"
            }
        );
    }
    for (sha, refs) in &r.shas {
        for name in refs {
            assert_eq!(&r.refs[name].sha, sha);
        }
    }
}
