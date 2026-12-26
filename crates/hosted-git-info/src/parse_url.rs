use url::Url;

pub fn parse_url(input: &str) -> Option<Url> {
    let base = input.split('#').next()?;
    let mut corrected = input.to_owned();
    if !base.contains("://") && base.contains('@') && !base.starts_with("file:") {
        corrected.insert_str(0, "git+ssh://");
    }
    if let Ok(url) = Url::parse(&corrected) {
        return Some(url);
    }
    // Correct scp-style syntax, leaving auth and ref delimiters intact.
    let base = corrected.split('#').next()?;
    let colon = base.rfind(':')?;
    if base.rfind('@').is_none_or(|at| colon > at) {
        corrected.replace_range(colon..=colon, "/");
    }
    Url::parse(&corrected).ok()
}
