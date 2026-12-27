//! Approve the selected script identities using the shared policy writer.
use super::*;
pub(super) fn approve(
    policy: &mut Value,
    nodes: &[&InstallScripts],
    pin: bool,
    root: &Path,
) -> Vec<Value> {
    let subjects = nodes
        .iter()
        .map(|node| writer::Subject::from_node(node, root))
        .collect::<Vec<_>>();
    let result = writer::write(policy.as_object_mut().unwrap(), &subjects, true, pin);
    if let Some(warning) = result.warning {
        eprintln!("mod warn approve-scripts {warning}");
    }
    result.changes
}
