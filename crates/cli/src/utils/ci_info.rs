//! CI detection from ci-info 4.4.0 in npm 12.2.3. See ci_info.LICENSE.
pub(crate) use modpkg_config::ci_info::{Ci, detect};
use std::sync::OnceLock;

pub(crate) fn current() -> &'static Ci {
    static INFO: OnceLock<Ci> = OnceLock::new();
    INFO.get_or_init(|| detect(|key| std::env::var(key).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn from(values: &[(&str, &str)]) -> Ci {
        detect(|key| {
            values
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn vendor_conditions_preserve_precedence_and_disable_switch() {
        assert!(!from(&[("CI", "false"), ("GITHUB_ACTIONS", "true")]).active);
        assert!(!from(&[("JENKINS_URL", "url")]).active);
        assert!(from(&[("BUILD_ID", "1")]).active);
        assert_eq!(
            from(&[("BUILD_ID", "1"), ("JENKINS_URL", "url")]).name,
            Some("Jenkins")
        );
        assert_eq!(from(&[("CI_NAME", "sourcehut")]).name, Some("Sourcehut"));
        assert_eq!(
            from(&[("NODE", "/app/.heroku/node/bin/node")]).name,
            Some("Heroku")
        );
        assert_eq!(from(&[("NOW_BUILDER", "1")]).name, Some("Vercel"));
        assert_eq!(
            from(&[("GITHUB_ACTIONS", "1"), ("GITLAB_CI", "1")]).name,
            Some("GitLab CI")
        );
    }

    // The bundled table can gain vendors independently of the CLI command list.
    // Exercise its original detector with one clean environment per provider.
    #[test]
    fn bundled_ci_info_reports_the_same_provider_for_every_vendor() {
        let Some(oracle) = std::env::var_os("MODPKG_NPM_ORACLE") else {
            return;
        };
        let output=std::process::Command::new("node")
        .args(["-e",r#"
const { createRequire } = require('node:module')
const req = createRequire(require('node:path').resolve(process.argv[1]))
const file = req.resolve('ci-info')
const vendors = require(require('node:path').join(require('node:path').dirname(file),'vendors.json'))
function env(rule) {
  if (typeof rule === 'string') return { [rule]: '1' }
  if (Array.isArray(rule)) return Object.assign({}, ...rule.map(env))
  if (rule.any) return env(rule.any[0])
  if (rule.includes) return { [rule.env]: rule.includes }
  return rule
}
const rows = vendors.map(v => {
  process.env = env(v.env)
  delete require.cache[file]
  const info = require(file)
  return [process.env, info.name, info.isCI]
})
console.log(JSON.stringify(rows))
"#]).arg(oracle).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        type Row = (std::collections::BTreeMap<String, String>, String, bool);
        let rows: Vec<Row> = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(rows.len(), 53);
        for (env, name, active) in rows {
            let ci = detect(|key| env.get(key).cloned());
            assert_eq!(ci.name, Some(name.as_str()), "{env:?}");
            assert_eq!(ci.active, active, "{env:?}");
        }
    }
}
