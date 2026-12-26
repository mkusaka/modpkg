use url::{ParseError, Position, Url};
/// Return a credential namespace stripped of user info, query and fragment.
pub fn nerf_dart(uri: &str) -> Result<String, ParseError> {
    let directory = Url::parse(uri)?.join(".")?;
    Ok(format!(
        "//{}",
        &directory[Position::BeforeHost..Position::AfterPath]
    ))
}
