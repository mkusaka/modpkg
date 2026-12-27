//! Advisory review for a trusted, post-install Arborist inventory.
use modpkg_arborist::{
    install_scripts::get_install_scripts,
    unreviewed_scripts::{Options, Pending, collect_with},
};
use serde_json::Value;
use std::path::Path;

/// Strict enforcement belongs to preflight. At reporting time both modes
/// use the same policy and retain linked or attached extraneous packages.
pub fn reported_scripts<'a, 'p>(
    inventory: &'a [Value],
    policy: &Value,
    options: Options,
    package_path: impl Fn(&Value) -> Option<&'p Path>,
) -> Vec<Pending<'a>> {
    let options = Options {
        skip_extraneous: true,
        include_when_ignored: false,
        ..options
    };
    collect_with(Some(inventory), policy, options, |node| {
        get_install_scripts(
            &node["package"],
            node["resolved"].as_str(),
            node["isRegistryDependency"].as_bool(),
            node["hasInstallScript"] == true,
            package_path(node),
        )
    })
}

/// Projected post-install options from npm/cli's check-allow-scripts.js.
/// Strict mode can reject a build before this stage. It must not change the
/// set of scripts reported after an installation that did finish.
pub fn reported_scripts_for_config<'a, 'p>(
    inventory: &'a [Value],
    policy: &Value,
    config: &modpkg_config::Config,
    package_path: impl Fn(&Value) -> Option<&'p Path>,
) -> Vec<Pending<'a>> {
    let options = Options {
        ignore_scripts: config.get("ignore-scripts") == Some("true"),
        allow_all_scripts: config.source("dangerously-allow-all-scripts")
            == Some(modpkg_config::Source::Cli)
            && config.get("dangerously-allow-all-scripts") == Some("true"),
        ..Default::default()
    };
    reported_scripts(inventory, policy, options, package_path)
}
