//! Scoped publishing with an application-supplied OIDC transport.
use super::{Config, Options, Report, authorize, check_manifest, destination, publish_package};
use modpkg_config::oidc::{self, Exchange, Identity, SharedConfig, publish::Publisher};
use std::path::{Path, PathBuf};

/// The caller binds the exchange to one named package and registry.
/// Never derive the exchange transport from the package manifest.
pub struct PackageIdentity<'a, P: ?Sized> {
    pub name: &'a str,
    pub identity: Identity<'a>,
    pub sigstore_available: bool,
    pub publisher: &'a P,
}

/// A failed exchange may use the original scoped identity. Each call owns
/// temporary options, so a workspace cannot inherit another member's token.
pub fn publish_with_identity<P: Publisher + ?Sized>(
    root: &Path,
    opts: &Options,
    workspaces: &[PathBuf],
    registry: (&str, &Config),
    package: PackageIdentity<'_, P>,
) -> Result<Report, String> {
    let (active, target) = prepare(root, opts, registry, package)?;
    publish_package(
        root,
        opts,
        workspaces,
        Some((registry.0, &active)),
        Some(&target),
    )
}

fn prepare<P: Publisher + ?Sized>(
    root: &Path,
    opts: &Options,
    registry: (&str, &Config),
    package: PackageIdentity<'_, P>,
) -> Result<(Config, url::Url), String> {
    let (raw, config) = registry;
    let (manifest, _, _) = check_manifest(root, opts)?;
    if manifest["name"] != package.name {
        return Err("EMANIFESTMISMATCH: unexpected package for identity exchange".into());
    }
    let (base, target) = destination(raw, config, &manifest, opts)?;
    if base.scheme() != "https" {
        return Err("EREGISTRY: identity exchange requires HTTPS".into());
    }
    if (opts.provenance && !opts.signs())
        || (opts.provenance_file.is_some() && !opts.verifies_file())
    {
        return Err("ENOTSUP: provenance publishing is unavailable".into());
    }
    let (active, inferred) = exchange_options(base.as_str(), config, opts.verifies_file(), package);
    if inferred {
        return Err("ENOTSUP: automatic provenance signing is unavailable".into());
    }
    authorize(&active, &target, opts.stage, false)?;
    Ok((active, target))
}

// Keep provenance inference and the exchange credential local to one package.
// The upload path independently checks the signing or verification policy.
fn exchange_options<P: Publisher + ?Sized>(
    registry: &str,
    config: &Config,
    has_file: bool,
    package: PackageIdentity<'_, P>,
) -> (Config, bool) {
    let shared = SharedConfig::new(config.clone().into());
    let temporary = oidc::Options::default();
    if has_file {
        // Keep the path private. Exchange only needs to know a file was supplied.
        temporary
            .borrow_mut()
            .insert("provenanceFile".into(), "supplied".into());
    }
    let mut exchange = Exchange::default();
    exchange.publish(
        &shared,
        &temporary,
        registry,
        package.identity,
        package.sigstore_available,
        package.publisher,
    );
    let inferred = temporary
        .borrow()
        .get("provenance")
        .and_then(|v| v.as_bool());
    let active = shared.borrow().clone();
    drop(exchange);
    (active, inferred == Some(true))
}

#[cfg(all(test, feature = "sigstore-tuf"))]
mod supplied;

#[cfg(test)]
mod upstream;
