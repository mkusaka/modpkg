//! Local rebuild command. Script decisions belong to Arborist.
use modpkg_arborist::Arborist;
pub fn rebuild(args: &[String], json: bool) -> Result<(), String> {
    let (flags, names): (Vec<_>, Vec<_>) = args.iter().cloned().partition(|s| s.starts_with('-'));
    let cfg = super::ci::config(&flags)?;
    let options = super::ci::options(&cfg, false);
    let report = Arborist::new(".")
        .rebuild(options, &names)
        .map_err(|e| e.to_string())?;
    if json {
        println!(
            "{}",
            serde_json::json!({"scripts":report.scripts_run,"linked":report.linked,"unreviewed":report.unreviewed})
        )
    } else {
        for name in report.unreviewed {
            eprintln!("mod warn unreviewed install script: {name}")
        }
        println!("rebuilt dependencies successfully");
    }
    Ok(())
}
