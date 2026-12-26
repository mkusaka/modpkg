//! Content verification subset of npm/cli lib/commands/cache.js.
use serde_json::json;

pub fn cache(args: &[String], json: bool) -> Result<(), String> {
    let (cfg, rest) = super::config::parse_options(args)?;
    if rest != ["verify"] {
        return Err("EUSAGE: mod cache verify".into());
    }
    let path = cfg.cache();
    let stats = modpkg_cacache::verify(&path).map_err(|e| e.to_string())?;
    if json {
        println!(
            "{}",
            json!({"verifiedContent":stats.verified_content,"keptSize":stats.kept_size,"badContentCount":stats.bad_content_count,"reclaimedCount":stats.bad_content_count,"reclaimedSize":stats.reclaimed_size})
        );
    } else {
        println!("Cache verified ({})", path.display());
        println!(
            "Content verified: {} ({} bytes)",
            stats.verified_content, stats.kept_size
        );
        if stats.bad_content_count != 0 {
            println!("Corrupted content removed: {}", stats.bad_content_count);
            println!(
                "Content garbage-collected: {} ({} bytes)",
                stats.bad_content_count, stats.reclaimed_size
            );
        }
    }
    Ok(())
}
