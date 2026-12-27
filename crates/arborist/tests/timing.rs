use modpkg_arborist::{timing::listen, Arborist, Error};
use serde_json::json;

#[test]
fn failed_resolution_finishes_all_active_phases() {
    let (tx, rx) = std::sync::mpsc::channel();
    let guard = listen(move |name, _| tx.send(name.to_owned()).unwrap());
    let result = Arborist::build_ideal_tree(json!({"dependencies":{"a":"1"}}), |_| {
        Err(Error::new("ENOTFOUND", "a"))
    });
    assert!(result.is_err());
    drop(guard);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [
            "idealTree:init",
            "idealTree:#root",
            "idealTree:buildDeps",
            "idealTree"
        ]
    );
}
