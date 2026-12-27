//! Deny the selected script identities using the shared policy writer.
use super::*;
pub(super) fn deny(policy: &mut Value, nodes: &[&InstallScripts], root: &Path) -> Vec<Value> {
    let subjects = nodes
        .iter()
        .map(|node| writer::Subject::from_node(node, root))
        .collect::<Vec<_>>();
    let result = writer::write(policy.as_object_mut().unwrap(), &subjects, false, false);
    if let Some(warning) = result.warning {
        eprintln!("mod warn deny-scripts {warning}");
    }
    result.changes
}
