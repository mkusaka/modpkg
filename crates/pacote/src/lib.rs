//! Frozen tarball fetch and extraction subset of pacote/lib/fetcher.js.
pub mod bin;
pub mod cache_dir;
pub mod dir;
pub mod extracted;
pub mod fetcher;
pub mod file;
pub mod git;
mod inflight;
pub mod npm;
pub mod registry;
pub mod remote;
mod replace;
pub mod signatures;
pub mod zstd;

pub use dir::DirFetcher;
pub use fetcher::Fetcher;
pub use file::FileFetcher;
pub use git::GitFetcher;
pub use registry::RegistryFetcher;
pub use remote::RemoteFetcher;

// &[u8] already implements BufRead. Decode verified tarballs directly
// without allocating another input buffer and copying the compressed bytes.
mod gzip_header;
use modpkg_ssri::Integrity;
use std::{
    collections::HashSet,
    fs,
    io::{self, Error, ErrorKind},
    path::{Component, Path, PathBuf},
};

/// Open an in-project tarball by npm spec. Resolution, metadata and output
/// methods on the returned fetcher all refer to the same validated bytes.
/// Remote and directory requests require their own explicit source policy.
pub fn open_file(root: &Path, spec: &str, cache: &Path) -> Result<FileFetcher, String> {
    let parsed = modpkg_npm_package_arg::npa(spec, root).map_err(|e| e.to_string())?;
    let Fetcher::File(file) = Fetcher::get(&parsed) else {
        return Err("ENOTSUP: expected a local tarball".into());
    };
    FileFetcher::open(root, &file.raw_spec, cache, false)
}

pub fn tarball(url: &str, sri: &str, cache: &Path, offline: bool) -> io::Result<Vec<u8>> {
    cached_tarball(sri, cache, offline, || modpkg_npm_registry_fetch::get(url))
}
pub fn tarball_with_config(url: &str, sri: &str, c: &modpkg_config::Config) -> io::Result<Vec<u8>> {
    cached_tarball(sri, &c.cache(), c.offline(), || {
        modpkg_npm_registry_fetch::get_with_config(url, c)
    })
}
fn truthy(value: &serde_json::Value) -> bool {
    use serde_json::Value;
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn cached_tarball(
    sri: &str,
    cache: &Path,
    offline: bool,
    fetch: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    let key = Integrity::parse(sri)?;
    let (data, _) = cached_by_digest(key, cache, offline, false, |_| fetch(), |_| {})?;
    Ok(data)
}

fn cached_by_digest(
    mut key: Integrity,
    cache: &Path,
    offline: bool,
    include_sha512: bool,
    fetch: impl FnOnce(ErrorKind) -> io::Result<Vec<u8>>,
    on_mismatch: impl FnOnce(&[u8]),
) -> io::Result<(Vec<u8>, Integrity)> {
    match modpkg_cacache::read(cache, &key) {
        Ok(data) => return Ok((data, key)),
        Err(e) if e.kind() == ErrorKind::NotFound && offline => {
            return Err(Error::new(ErrorKind::NotFound, "ENOTCACHED"));
        }
        Err(e) if !offline && matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => {}
        Err(e) => return Err(e),
    }
    let download = inflight::Download::new(cache, &key);
    let _guard = download.lock.lock().unwrap_or_else(|e| e.into_inner());
    // The owner may have completed between the initial miss and lookup.
    let reason = match modpkg_cacache::read(cache, &key) {
        Ok(data) => return Ok((data, key)),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => e.kind(),
        Err(e) => return Err(e),
    };
    let data = fetch(reason)?;
    // FileFetcher verifies the requested digest before adding the digest
    // calculated by pacote's source stream. A cache hit has no such stream.
    if include_sha512 && key.preferred().algorithm != "sha512" {
        if let Err(error) = key.check_data(&data) {
            on_mismatch(&data);
            return Err(error);
        }
        let digest = modpkg_ssri::from_data(&data, "sha512")?;
        key.merge(&Integrity::parse(&digest.to_string())?)?;
    }
    if let Err(error) = modpkg_cacache::write(cache, &key, &data) {
        if error.kind() == ErrorKind::InvalidData {
            on_mismatch(&data);
        }
        return Err(error);
    }
    Ok((data, key))
}
// Bound reservations from extended tar headers. This is only a hint,
// so longer paths still go through the same validation and can grow.
fn path_buffer(relative: &Path) -> PathBuf {
    PathBuf::with_capacity(relative.as_os_str().len().min(256))
}

// node-tar dist/commonjs/winchars.js shifts reserved characters into
// the private-use area. Colons remain forbidden by our path policy.
#[cfg(any(windows, test))]
fn windows_member(name: &str) -> std::borrow::Cow<'_, str> {
    const RESERVED: [char; 4] = ['|', '<', '>', '?'];
    if !name.contains(RESERVED) {
        return name.into();
    }
    name.chars()
        .map(|c| {
            if RESERVED.contains(&c) {
                char::from_u32(0xf000 + u32::from(c)).expect("reserved ASCII character")
            } else {
                c
            }
        })
        .collect::<String>()
        .into()
}

fn stripped(path: &Path) -> io::Result<PathBuf> {
    let mut parts = path.components();
    let bad = || Error::new(ErrorKind::InvalidData, "invalid tarball path");
    if !matches!(parts.next(), Some(Component::Normal(_) | Component::CurDir)) {
        return Err(bad());
    }
    let mut out = path_buffer(parts.as_path());
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(bad());
        };
        if name.to_string_lossy().contains(['\\', ':']) {
            return Err(bad());
        }
        #[cfg(windows)]
        if name.to_string_lossy().ends_with([' ', '.']) {
            return Err(bad());
        }
        #[cfg(windows)]
        out.push(windows_member(name.to_str().ok_or_else(bad)?).as_ref());
        #[cfg(not(windows))]
        out.push(name);
    }
    Ok(out)
}
// Match Path::join while reusing the destination storage. Always reset
// to the complete base before appending a validated relative path.
fn destination<'a>(dest: &Path, relative: &Path, buffer: &'a mut PathBuf) -> &'a Path {
    dest.clone_into(buffer);
    buffer.push(relative);
    buffer.as_path()
}

// Create only ordinary directories. create_dir_all would follow an existing
// symbolic link in a destination supplied by a caller.
fn ensure_dirs(
    dest: &Path,
    relative: &Path,
    dirs: &mut HashSet<PathBuf>,
    buffer: &mut PathBuf,
) -> io::Result<()> {
    if relative.as_os_str().is_empty() || dirs.contains(relative) {
        return Ok(());
    }
    let mut current = path_buffer(relative);
    for part in relative.components() {
        current.push(part);
        if !dirs.contains(&current) {
            let path = destination(dest, &current, buffer);
            match fs::create_dir(path) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == ErrorKind::AlreadyExists
                        && path.symlink_metadata()?.is_dir() => {}
                Err(e) => return Err(e),
            }
            dirs.insert(current.clone());
        }
    }
    Ok(())
}

/// A recoverable entry warning after stripping and ignore renaming.
/// All paths are relative to the package root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ArchiveConflict {
    /// The named file prevented creation of a parent directory (mkdir).
    FileBlocksDirectory(PathBuf),
    /// The named nonempty directory prevented writing a file (rmdir).
    DirectoryBlocksFile(PathBuf),
    /// node-tar reports excessive depth without printing the member name.
    ExcessiveDepth,
}

#[derive(Debug)]
struct ArchiveContents {
    files: HashSet<PathBuf>,
    conflicts: Vec<ArchiveConflict>,
}

/// Destination must be a freshly created staging directory. Follow pacote's
/// tar filter and strip exactly one package prefix.
pub fn extract(data: &[u8], dest: &Path) -> io::Result<()> {
    extract_with_conflicts(data, dest).map(drop)
}

/// Return diagnostics in archive order only after successful extraction.
pub fn extract_with_conflicts(data: &[u8], dest: &Path) -> io::Result<Vec<ArchiveConflict>> {
    Ok(extract_with_mode(data, dest, ArchiveMode::Extract)?.conflicts)
}

fn extract_with_mode(data: &[u8], dest: &Path, mode: ArchiveMode) -> io::Result<ArchiveContents> {
    if !dest.symlink_metadata()?.is_dir() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "invalid extraction directory",
        ));
    }
    unpack(data, dest, mode)
}

/// Decoding and tar parsing share an I/O stack. Preserve the original
/// decoder failure kind even when the tar reader wraps it.
#[derive(Debug)]
struct CodecError(io::Error, ErrorKind);

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for CodecError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

pub fn archive_error_code(error: &io::Error) -> &'static str {
    let decoder = error.get_ref().and_then(|e| e.downcast_ref::<CodecError>());
    match decoder.map(|e| e.1) {
        Some(ErrorKind::UnexpectedEof) => "Z_BUF_ERROR",
        Some(ErrorKind::InvalidData | ErrorKind::InvalidInput) => "Z_DATA_ERROR",
        _ => "ETAR",
    }
}

/// Read the tar payload for inspection using the same format checks as
/// package extraction. Bound decoded bytes and read to EOF to check every
/// compressed frame. This reader does not interpret or extract archive paths.
pub fn tar_reader(data: &[u8]) -> io::Result<Box<dyn io::Read + '_>> {
    if data.len() >= 4 && data.starts_with(&[0x1f, 0x8b]) {
        Ok(Box::new(gzip_reader(data)?))
    } else if data.starts_with(&zstd::MAGIC) {
        Ok(Box::new(zstd::reader(data)?))
    } else if plain_tar(data, false) {
        Ok(Box::new(data))
    } else {
        Err(Error::new(ErrorKind::InvalidData, TarFailure::Unrecognized))
    }
}

/// Decode a gzip stream of consecutive members for read-only tar consumers.
/// Callers enforce the aggregate byte limit and drain through the trailer.
pub fn gzip_reader(reader: impl io::BufRead) -> io::Result<impl io::Read> {
    ArchiveDecoder::new(reader).map(InspectionDecoder)
}

// Extraction maps errors after visiting all entries. A read-only consumer
// can also encounter a gzip error while draining the trailer or opening
// the next member, after tar_reader has returned successfully.
struct InspectionDecoder<R>(ArchiveDecoder<R>);

impl<R: io::BufRead> io::Read for InspectionDecoder<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf).map_err(|error| {
            let kind = self.0.failure.unwrap_or_else(|| error.kind());
            Error::new(kind, CodecError(error, kind))
        })
    }
}

struct ArchiveDecoder<R> {
    gzip: Option<gzip_header::Member<R>>,
    failure: Option<ErrorKind>,
}

impl<R: io::BufRead> ArchiveDecoder<R> {
    fn new(reader: R) -> io::Result<Self> {
        let first = gzip_header::member(reader).map_err(|e| {
            let kind = e.kind();
            Error::new(kind, CodecError(e, kind))
        })?;
        Ok(Self {
            gzip: Some(first),
            failure: None,
        })
    }
}

impl<R: io::BufRead> io::Read for ArchiveDecoder<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // Node gunzip treats consecutive members as one byte stream. Keep the
        // same tar reader and unpacked-size limit even across header splits.
        while let Some(member) = self.gzip.as_mut() {
            let count = member.read(buf).inspect_err(|error| {
                self.failure = Some(error.kind());
            })?;
            if count != 0 {
                return Ok(count);
            }
            let mut reader = gzip_header::finish(self.gzip.take().unwrap())
                .inspect_err(|e| self.failure = Some(e.kind()))?;
            // A zero after the last member starts gzip padding.
            if !matches!(reader.fill_buf()?.first(), None | Some(0)) {
                self.gzip = Some(
                    gzip_header::member(reader).inspect_err(|e| self.failure = Some(e.kind()))?,
                );
            }
        }
        Ok(0)
    }
}

// V7 stops after the link name. A blank tail alone also matches arbitrary
// text padded with NULs or spaces, so require a valid first checksum too.
// The tar reader independently validates every entry during extraction.
fn plain_tar(prefix: &[u8], checkout: bool) -> bool {
    if prefix.get(257..262) == Some(b"ustar") {
        return true;
    }
    let Some(block) = prefix.get(..512) else {
        return false;
    };
    // An unnamed first header can still establish the format. Leave
    // member validity to visit_entries, as for a gzip-wrapped V7 archive.
    if checkout || block[257..].iter().any(|&b| !matches!(b, 0 | b' ')) {
        return false;
    }
    let sum = block[..148]
        .iter()
        .chain(&block[156..])
        .fold(8 * 32, |sum, &byte| sum + u32::from(byte));
    tar::Header::from_byte_slice(block).cksum().ok() == Some(sum)
}

// Windows archive readers can produce many small writes even for a
// single large member. Bound the buffer independently of the tar header.
fn copy_buffered_member(
    input: &mut impl io::Read,
    output: &mut impl io::Write,
    size: u64,
) -> io::Result<u64> {
    use std::io::Write;

    let capacity = size.min(64 * 1024) as usize;
    let mut writer = io::BufWriter::with_capacity(capacity, output);
    let written = io::copy(input, &mut writer)?;
    writer.flush()?;
    Ok(written)
}

fn unpack(
    mut reader: impl io::BufRead,
    dest: &Path,
    mode: ArchiveMode,
) -> io::Result<ArchiveContents> {
    // A short fill_buf is not EOF. node-tar parse.js accumulates enough
    // bytes to recognize gzip or a tar header even across source chunks.
    // Keep contiguous archives on the original borrowed-input path.
    let prefix = reader.fill_buf()?;
    if prefix.len() < 4 || prefix.len() < 512 && !prefix.starts_with(&[0x1f, 0x8b]) {
        let mut bytes = Vec::with_capacity(512);
        io::Read::read_to_end(&mut io::Read::take(&mut reader, 512), &mut bytes)?;
        return unpack_stream(io::Read::chain(bytes.as_slice(), reader), dest, mode);
    }
    unpack_stream(reader, dest, mode)
}

fn unpack_stream(
    mut reader: impl io::BufRead,
    dest: &Path,
    mode: ArchiveMode,
) -> io::Result<ArchiveContents> {
    let prefix = reader.fill_buf()?;
    let checkout = mode.is_checkout();
    let mut saw_entry = false;
    // node-tar waits for ZIP_HEADER_LEN bytes before selecting gunzip.
    let result = if prefix.len() >= 4 && prefix.starts_with(&[0x1f, 0x8b]) {
        let mut decoder = ArchiveDecoder::new(reader)?;
        let result = visit_entries(&mut decoder, dest, mode, &mut saw_entry);
        // Preserve decoder diagnostics even before the first tar header.
        if let Some(kind) = decoder.failure {
            return result.map_err(|e| Error::new(e.kind(), CodecError(e, kind)));
        }
        // node-tar reports an invalid gzip trailer before declaring a small
        // payload unrecognizable. tar-rs can stop at the first bad header.
        // Bound the extra diagnostic read for an already rejected archive.
        if !checkout && !saw_entry && result.is_err() {
            let mut tail = io::Read::take(&mut decoder, 16 * 1024);
            if let Err(error) = io::copy(&mut tail, &mut io::sink())
                && let Some(kind) = decoder.failure
            {
                return Err(Error::new(kind, CodecError(error, kind)));
            }
        }
        result
    } else if prefix.starts_with(&zstd::MAGIC) {
        let mut decoder = zstd::extraction_reader(reader)?;
        let result = visit_entries(&mut decoder, dest, mode, &mut saw_entry);
        // A tar padding shortfall or a wrapped entry read error can
        // obscure the original failure of a following Zstandard frame.
        if let Some(error) = decoder.truncation() {
            return Err(error);
        }
        // As for gzip, a nearby truncated frame can precede the
        // unrecognized-tar diagnostic. Keep the same 16 KiB limit.
        if !checkout
            && !saw_entry
            && let Err(error) = &result
            && archive_error_code(error) == "ETAR"
        {
            let mut tail = io::Read::take(&mut decoder, 16 * 1024);
            io::copy(&mut tail, &mut io::sink())?;
        }
        result
    } else if plain_tar(prefix, checkout) {
        visit_entries(reader, dest, mode, &mut saw_entry)
    } else {
        return Err(Error::new(ErrorKind::InvalidData, TarFailure::Unrecognized));
    };
    // node-tar parse.js reports TAR_BAD_ARCHIVE when no usable header
    // was seen. Preserve later errors and checkout diagnostics.
    if !checkout && !saw_entry {
        if let Err(e) = &result
            && (archive_error_code(e) != "ETAR"
                || !matches!(
                    e.kind(),
                    ErrorKind::Other | ErrorKind::InvalidData | ErrorKind::UnexpectedEof
                ))
        {
            return result;
        }
        return Err(Error::new(ErrorKind::InvalidData, TarFailure::Unrecognized));
    }
    result
}

enum ArchiveMode {
    Extract,
    KeepGitIgnore,
    #[cfg(unix)]
    Manifest(bool, HashSet<String>),
    Cache {
        bytes_left: u64,
        max_files: usize,
    },
    Compare(bool),
    Checkout,
    HostedCheckout,
}

impl ArchiveMode {
    fn extraction(allow_git_ignore: bool) -> Self {
        if allow_git_ignore {
            Self::KeepGitIgnore
        } else {
            Self::Extract
        }
    }

    fn with_manifest(allow_git_ignore: bool, package: &serde_json::Value) -> Self {
        #[cfg(unix)]
        if let Some(bins) = package["bin"].as_object() {
            let names = bins
                .values()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect();
            return Self::Manifest(allow_git_ignore, names);
        }
        #[cfg(not(unix))]
        let _ = package;
        Self::extraction(allow_git_ignore)
    }

    fn preserve_git_ignore(&self) -> bool {
        match self {
            Self::KeepGitIgnore | Self::Checkout | Self::HostedCheckout => true,
            #[cfg(unix)]
            Self::Manifest(allow, _) => *allow,
            _ => false,
        }
    }

    fn is_checkout(&self) -> bool {
        matches!(self, Self::Checkout | Self::HostedCheckout)
    }
}

// Git callers have already selected a decoder and need the original
// checkout error even if the first entry could not be read.
fn visit_archive(reader: impl io::Read, dest: &Path, mode: ArchiveMode) -> io::Result<()> {
    let mut saw_entry = false;
    visit_entries(reader, dest, mode, &mut saw_entry).map(drop)
}

fn ordinary_tar_flag(flag: u8) -> bool {
    matches!(flag, 0 | b'0'..=b'7')
}

/// node-tar ignores unknown type flags, including nonprintable bytes.
/// Keep long names, sparse files and extended headers on their own paths.
pub fn vendor_tar_flag(flag: u8) -> bool {
    !ordinary_tar_flag(flag) && !matches!(flag, b'K' | b'L' | b'N' | b'S' | b'X' | b'g' | b'x')
}

// npm/cli 7acc3775 node-tar pax.js: OldExtendedHeader uses byte lengths,
// permits '=' inside values and merges successive records in order.
// tar-rs handles ordinary PAX headers but leaves the old 'X' flag to us.
/// Old GNU and PAX metadata not folded into the next entry by tar-rs.
/// Consumers must still validate the resulting name before using it.
#[derive(Default)]
pub struct LegacyTarMetadata {
    path: Option<String>,
    size: Option<u64>,
}

impl LegacyTarMetadata {
    /// Consume one bounded N or X body. An empty marker leaves prior
    /// metadata in effect until the next file system entry.
    pub fn read_header<R: io::Read>(&mut self, entry: &mut tar::Entry<'_, R>) -> io::Result<()> {
        let flag = entry.header().entry_type().as_byte();
        if !matches!(flag, b'N' | b'X') {
            return Err(Error::new(ErrorKind::InvalidData, "unexpected tar metadata"));
        }
        let size = entry.size();
        if size == 0 {
            return Ok(());
        }
        if size > 1024 * 1024 {
            return Err(Error::new(ErrorKind::InvalidData, "oversized tar metadata"));
        }
        let mut bytes = Vec::with_capacity(size as usize + 1);
        let read = io::Read::read_to_end(entry, &mut bytes)?;
        if read as u64 != size {
            return Err(truncated_member(size, read as u64));
        }
        if flag == b'X' {
            return old_pax_records(&bytes, self);
        }
        if let Some(end) = bytes.iter().position(|b| *b == 0) {
            bytes.truncate(end);
        }
        // Transfer the metadata buffer directly for valid UTF-8.
        let path = String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        self.path = Some(path);
        Ok(())
    }

    fn check_size(&self, size: u64) -> io::Result<()> {
        if self.size.is_some_and(|expected| expected != size) {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "conflicting old PAX size",
            ));
        }
        Ok(())
    }

    /// A metadata size cannot change the physical member boundary.
    /// An explicitly empty name rejects the member and stays pending
    /// until another metadata record supplies a usable name.
    pub fn take_path(&mut self, size: u64) -> io::Result<Option<String>> {
        self.check_size(size)?;
        if self.path.as_deref() == Some("") {
            return Ok(Some(String::new()));
        }
        self.size = None;
        Ok(self.path.take())
    }
}

// node-tar pax.js converts a size with unary +. Accept integral forms
// only, and still require agreement with the physical header below.
fn old_pax_size(value: &str) -> Option<u64> {
    let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
    let text = value.trim_matches(space);
    if text.is_empty() {
        return Some(0);
    }
    if let Some((prefix, digits)) = text.split_at_checked(2) {
        let radix = match prefix {
            "0x" | "0X" => Some(16),
            "0o" | "0O" => Some(8),
            "0b" | "0B" => Some(2),
            _ => None,
        };
        if let Some(radix) = radix {
            if digits.starts_with('+') {
                return None;
            }
            return u64::from_str_radix(digits, radix).ok();
        }
    }
    let size = text.parse::<f64>().ok()?;
    if (0.0..=9_007_199_254_740_991.0).contains(&size) && size.fract() == 0.0 {
        Some(size as u64)
    } else {
        None
    }
}

fn old_pax_records(bytes: &[u8], pending: &mut LegacyTarMetadata) -> io::Result<()> {
    for line in String::from_utf8_lossy(bytes).split('\n') {
        // parseKVLine slices past the canonical decimal byte count and
        // one separator, not the first space in the line. A leading zero
        // or sign must not turn an unknown field into a path override.
        let expected = line.len() + 1;
        let digits = expected.ilog10() as usize + 1;
        let Some((length, rest)) = line.split_at_checked(digits) else {
            continue;
        };
        if length.parse::<usize>().ok() != Some(expected) {
            continue;
        }
        let mut chars = rest.chars();
        // JS slice skips one UTF-16 code unit after the decimal count.
        // An astral separator leaves its low surrogate in the field name,
        // so it cannot introduce a recognized key.
        let Some(separator) = chars.next() else {
            continue;
        };
        if separator.is_ascii_digit() || separator.len_utf16() != 1 {
            continue;
        }
        let fields = chars.as_str();
        // node-tar pax.js splits and joins the remaining fields. A bare
        // key has an empty value, including path and size overrides.
        let (key, value) = fields.split_once('=').unwrap_or((fields, ""));
        let value = value.split('\0').next().unwrap_or_default();
        match key {
            "path" => pending.path = Some(value.to_owned()),
            "size" => {
                let size = old_pax_size(value)
                    .ok_or_else(|| Error::new(ErrorKind::InvalidData, "invalid old PAX size"))?;
                pending.size = Some(size);
            }
            // node-tar pax.js parses type and mode but its constructor
            // does not copy them. Keep the physical header for both.
            // An empty PAX linkpath has no target to override. Nonempty
            // overrides still fall outside the supported package subset.
            "linkpath" if !value.is_empty() => {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "unsupported old PAX member override",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

#[derive(Debug)]
enum TarFailure {
    Unrecognized,
    Truncated { needed: u64, buffered: u64 },
}

impl std::fmt::Display for TarFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unrecognized => f.write_str("unrecognized archive"),
            Self::Truncated { needed, buffered } => write!(
                f,
                "Truncated input (needed {needed} more bytes, only {buffered} available)"
            ),
        }
    }
}

impl std::error::Error for TarFailure {}

impl TarFailure {
    fn diagnostic(&self) -> String {
        match self {
            Self::Unrecognized => "TAR_BAD_ARCHIVE: Unrecognized archive format".into(),
            Self::Truncated { .. } => format!("TAR_BAD_ARCHIVE: {self}"),
        }
    }
}

// node-tar parse.js MAYBEEND counts padding. CONSUMEBODY buffers
// fewer than 512 bytes before its first write.
fn truncated_member(expected: u64, available: u64) -> Error {
    let buffered = if available < 512 { available } else { 0 };
    let needed = expected.next_multiple_of(512) - (available - buffered);
    let short = TarFailure::Truncated { needed, buffered };
    Error::new(ErrorKind::UnexpectedEof, short)
}

// A filtered body costs the same amount of decoder output as an installed file.
fn charge_member(remaining: &mut u64, size: u64) -> io::Result<()> {
    *remaining = remaining
        .checked_sub(size)
        .ok_or_else(|| Error::other("unpacked size limit exceeded"))?;
    Ok(())
}

// Filtering changes what reaches disk, not node-tar's block accounting.
fn drain_filtered(mut reader: impl io::Read, size: u64) -> io::Result<()> {
    let read = io::copy(&mut reader, &mut io::sink())?;
    if read != size {
        return Err(truncated_member(size, read));
    }
    Ok(())
}

// Extraction and strict retained-install checks must apply the same
// default when an entry has no explicit mode.
#[cfg(unix)]
fn package_mode(header: &tar::Header) -> io::Result<u32> {
    Ok(tar_mode(header)?.unwrap_or_default())
}

/// Read the optional mode for package listings and extraction. node-tar
/// header.js leaves a field with no initial octal digits undefined and
/// read-entry.js masks file type bits. Keep malformed numerals as errors.
pub fn tar_mode(header: &tar::Header) -> io::Result<Option<u32>> {
    let field = &header.as_bytes()[100..108];
    if matches!(field[0], b'0'..=b'7') {
        return header.mode().map(|mode| Some(mode & 0o7777));
    }
    if field[0] == 0x80 {
        // node-tar large-numbers.js accepts seven positive payload
        // bytes within Number.MAX_SAFE_INTEGER. ReadEntry then keeps
        // only the low twelve bits, including for modes wider than u32.
        if field[1] >= 0x20 {
            return Err(Error::new(ErrorKind::InvalidData, "oversized tar mode"));
        }
        let low = u16::from_be_bytes([field[6], field[7]]);
        return Ok(Some(u32::from(low & 0o7777)));
    }
    // Ignore padding after NUL. Only ASCII fields with no possible octal
    // prefix can fall back to the package default. parseInt accepts one
    // sign with no space before the first digit, and JS trims vertical tab.
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    let field = &field[..end];
    let mut bytes = field
        .iter()
        .copied()
        .skip_while(|b| b.is_ascii_whitespace() || *b == 11);
    let first = match bytes.next() {
        Some(b'+' | b'-') => bytes.next(),
        byte => byte,
    };
    if field.is_ascii() && !matches!(first, Some(b'0'..=b'7')) {
        return Ok(None);
    }
    header.mode().map(|mode| Some(mode & 0o7777))
}

// Comparison uses the same name normalization, entry policy and decode limits
// as extraction. Never create, remove or repair files while comparing.
fn visit_entries(
    reader: impl io::Read,
    dest: &Path,
    mut mode: ArchiveMode,
    saw_entry: &mut bool,
) -> io::Result<ArchiveContents> {
    // tar-rs skips padding when advancing to the next header. Count
    // decoded bytes so a short skip after a complete file can be reported.
    let mut archive = tar::Archive::new(io::Read::take(reader, u64::MAX));
    let mut padding = None;
    let mut next_error = None;
    let mut remaining = 1024_u64 * 1024 * 1024;
    let mut dirs = HashSet::new();
    let mut files = HashSet::new();
    let mut conflicts = Vec::new();
    let mut ignores = HashSet::new();
    let mut buffer = PathBuf::new();
    let mut pending = LegacyTarMetadata::default();
    let mut skipped_special = false;
    for entry in archive.entries()? {
        let mut entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                next_error = Some(error);
                break;
            }
        };
        // tar-rs skips padding even for members filtered out before writing.
        // Limit the arithmetic to the same bounded sizes as regular files.
        let size = entry.size();
        padding = if !mode.is_checkout() && size <= remaining && !size.is_multiple_of(512) {
            Some((entry.raw_file_position(), size))
        } else {
            None
        };
        let kind = entry.header().entry_type();
        let flag = kind.as_byte();
        let ordinary = ordinary_tar_flag(flag);
        let vendor = vendor_tar_flag(flag);
        // node-tar types.js normalFsTypes includes GNU dump directories
        // but excludes other vendor records and intermediary metadata.
        let normal_fs = ordinary || flag == b'D';
        // node-tar parse.js warns about an empty path and continues. Drain
        // the declared body rather than looking for headers inside the data.
        let empty_name = entry.header().as_bytes()[0] == 0 && entry.path_bytes().is_empty();
        if empty_name && !mode.is_checkout() {
            // The same check precedes type dispatch for links, devices,
            // directories and legacy metadata. Keep sparse records and
            // oversized metadata subject to their normal rejection paths.
            let meta = matches!(flag, b'N' | b'X' | b'g') && size <= 1024 * 1024;
            let unnamed = !normal_fs || pending.path.is_none();
            if unnamed && (ordinary || vendor || meta) {
                charge_member(&mut remaining, size)?;
                drain_filtered(entry, size)?;
                continue;
            }
            if !*saw_entry {
                return Err(Error::new(ErrorKind::InvalidData, TarFailure::Unrecognized));
            }
        }
        // node-tar parse.js permits a physical linkname only on links and
        // x/g extended headers. Never follow the target to validate a header.
        let link = kind.is_hard_link() || kind.is_symlink();
        let has_target = entry.header().as_bytes()[157] != 0;
        let extended = matches!(kind.as_byte(), b'x' | b'g');
        let forbidden_link = !mode.is_checkout() && !link && !extended && has_target;
        let missing_link = !mode.is_checkout() && link && !has_target;
        *saw_entry |= !forbidden_link && !missing_link;
        // npm/cli 7acc3775, node-tar parse.js: OldGnuLongPath ('N')
        // supplies the next member's path. tar-rs only folds 'L' itself.
        if matches!(kind.as_byte(), b'N' | b'X') && !mode.is_checkout() {
            // node-tar only processes nonempty metadata payloads. An empty
            // marker must not clear an earlier pending long name.
            if size == 0 {
                continue;
            }
            if size > 1024 * 1024 {
                return Err(Error::new(ErrorKind::InvalidData, "oversized tar metadata"));
            }
            charge_member(&mut remaining, size)?;
            if forbidden_link {
                drain_filtered(entry, size)?;
                continue;
            }
            pending.read_header(&mut entry)?;
            continue;
        }
        if kind.is_pax_global_extensions() {
            // Global PAX data cannot rename a member. Still charge its body
            // to the decode budget and distinguish a short body from padding.
            if !mode.is_checkout() {
                charge_member(&mut remaining, size)?;
                drain_filtered(entry, size)?;
            }
            continue;
        }
        // tar-rs has already delimited the physical body. Accept a repeated
        // size only when it agrees, before any bytes reach the destination.
        if normal_fs {
            pending.check_size(entry.size())?;
        }
        // node-tar rejects an explicitly empty extended path before
        // clearing EX. Drain each physical body until metadata replaces it.
        if normal_fs && pending.path.as_deref() == Some("") {
            charge_member(&mut remaining, size)?;
            drain_filtered(entry, size)?;
            continue;
        }
        // node-tar parse.js clears EX only after constructing a valid
        // entry. A rejected link header does not consume the pending name.
        let long_path = if forbidden_link || missing_link {
            None
        } else {
            pending.size = None;
            pending.path.take().filter(|_| normal_fs)
        };
        // Pacote filters links, devices and pipes regardless of their size.
        // Drain any body under the same byte limit as files, without ever
        // resolving the link target or creating a special filesystem entry.
        let special = matches!(
            kind,
            tar::EntryType::Fifo | tar::EntryType::Char | tar::EntryType::Block
        );
        if link || special && !mode.is_checkout() {
            skipped_special |= special;
            if size > 0 && !mode.is_checkout() {
                charge_member(&mut remaining, size)?;
                drain_filtered(entry, size)?;
            }
            continue;
        }
        // npm/cli 7acc3775 node-tar read-entry.js ignores unknown vendor
        // records. Pacote also filters GNU dump directories. Keep long
        // names, sparse files and extended headers on their own paths.
        let metadata = vendor && !mode.is_checkout();
        let directory = kind.is_dir() || metadata;
        if !directory && !kind.is_file() && !kind.is_contiguous() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "unsupported archive entry",
            ));
        }
        // Windows treats a backslash as a separator before Path::components.
        let raw_path = match &long_path {
            Some(name) => std::borrow::Cow::Borrowed(name.as_bytes()),
            None => entry.path_bytes(),
        };
        if raw_path.contains(&b'\\') {
            return Err(Error::new(ErrorKind::InvalidData, "invalid tarball path"));
        }
        // node-tar header.js decodes names as UTF-8 before pacote's filter.
        // Use that same spelling for ignore precedence and path validation.
        // Direct Git checkouts still use tar-rs's native paths.
        let decoded = (!mode.is_checkout()).then(|| String::from_utf8_lossy(&raw_path));
        let mut rel = match decoded.as_deref() {
            Some(name) => stripped(Path::new(name))?,
            None => stripped(&entry.path()?)?,
        };
        let raw_path = decoded.as_deref().map_or(raw_path.as_ref(), str::as_bytes);
        // node-tar header.js recognizes legacy directory headers by the
        // trailing slash even when the type flag says regular file.
        let legacy_dir =
            kind.is_file() && raw_path.ends_with(b"/") && (size == 0 || !mode.is_checkout());
        // npm/cli 7acc3775 node-tar unpack.js rejects replacing cwd.
        // A top-level file loses its entire name under pacote's strip: 1.
        // Drain it like GNU metadata so the next member is still readable.
        let targets_root = rel.as_os_str().is_empty() && !directory && !mode.is_checkout();
        if metadata || targets_root || forbidden_link {
            // Filtered members alone supply no installable package.
            skipped_special = true;
            charge_member(&mut remaining, size)?;
            drain_filtered(entry, size)?;
            continue;
        }
        if directory || legacy_dir {
            // npm's filter admits files and creates their parents on demand.
            // Never install a directory body as a file. Drain the physical
            // payload under the same byte limit as all filtered members.
            if size > 0 && !mode.is_checkout() {
                charge_member(&mut remaining, size)?;
                drain_filtered(entry, size)?;
            }
            continue;
        }
        if rel.as_os_str().is_empty() {
            return Err(Error::other("missing file name"));
        }
        charge_member(&mut remaining, size)?;
        if rel.file_name().is_some_and(|n| n == ".npmignore") {
            // pacote's filter runs before node-tar strips the package root
            // and normalizes paths. Track the exact archive directory, even
            // when different spellings write the same output file.
            if let Some(parent) = raw_path.strip_suffix(b".npmignore") {
                ignores.insert(parent.to_vec());
            }
        } else if !mode.preserve_git_ignore()
            && rel.file_name().is_some_and(|n| n == ".gitignore")
            && let Some(parent) = raw_path.strip_suffix(b".gitignore")
        {
            // pacote checks basename before normalization. A final "/."
            // is a different basename even if it resolves to the same file.
            rel.set_file_name(".npmignore");
            if ignores.contains(parent) {
                drain_filtered(entry, size)?;
                continue;
            }
        }
        // node-tar unpack.js counts raw path components after strip: 1,
        // before resolving empty or "." components. Pacote's ignore filter
        // has already run. Keep validating paths and charging the body above.
        const MAX_DEPTH: usize = 1024;
        if !mode.is_checkout()
            && raw_path.len() > MAX_DEPTH
            && raw_path.iter().filter(|&&b| b == b'/').count() > MAX_DEPTH
        {
            skipped_special = true;
            if !matches!(mode, ArchiveMode::Compare(_)) {
                conflicts.push(ArchiveConflict::ExcessiveDepth);
            }
            drain_filtered(entry, size)?;
            continue;
        }
        // npm/cli 7acc3775, node-tar unpack.js: mkdir over a file and
        // rmdir on a nonempty parent warn and skip that member. Only
        // skip conflicts established by this archive, never arbitrary
        // filesystem errors. Apply the rule after pacote's ignore rename.
        let parent = rel.parent().unwrap();
        let conflict = if mode.is_checkout() {
            None
        } else if dirs.contains(&rel) {
            Some(ArchiveConflict::DirectoryBlocksFile(rel.clone()))
        } else {
            parent
                .ancestors()
                .take_while(|p| !p.as_os_str().is_empty() && !dirs.contains(*p))
                .find(|p| files.contains(*p))
                .map(|p| ArchiveConflict::FileBlocksDirectory(p.to_owned()))
        };
        if let Some(conflict) = conflict {
            if !matches!(mode, ArchiveMode::Compare(_)) {
                conflicts.push(conflict);
            }
            drain_filtered(entry, size)?;
            continue;
        }
        if let ArchiveMode::Compare(strict) = mode {
            extracted::compare_file(dest, &rel, &mut entry, strict, &mut buffer)?;
            for dir in parent.ancestors() {
                if dir.as_os_str().is_empty() || dirs.contains(dir) {
                    break;
                }
                dirs.insert(dir.to_owned());
            }
            if !files.insert(rel) {
                return Err(Error::other("duplicate archive entry"));
            }
            continue;
        }
        if let ArchiveMode::Cache {
            bytes_left,
            max_files,
        } = &mut mode
        {
            // Bound temporary writes as well as retained contents. Charge
            // every replacement to the byte budget, but count a normalized
            // path only once. The caller falls back to ordinary extraction.
            if files.len() >= *max_files && !files.contains(&rel) {
                return Err(Error::other("extraction cache file limit exceeded"));
            }
            *bytes_left = bytes_left
                .checked_sub(entry.size())
                .ok_or_else(|| Error::other("extraction cache size limit exceeded"))?;
        }
        ensure_dirs(dest, parent, &mut dirs, &mut buffer)?;
        let path = destination(dest, &rel, &mut buffer);
        let duplicate = !files.insert(rel);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            // node-tar truncates a previously extracted, singly linked file
            // for a regular entry, retaining its mode. Reproduce that mode
            // while still replacing the file with create_new below.
            let mut bits = if mode.is_checkout() {
                entry.header().mode()?
            } else {
                package_mode(entry.header())?
            };
            // pacote/lib/fetcher.js #entryMode uses the already loaded
            // package manifest. Match the original tar name before any
            // ignore-file rewrite. Only the file being created is affected.
            if let ArchiveMode::Manifest(_, bins) = &mode
                && let Some((_, name)) = decoded.as_deref().and_then(|s| s.split_once('/'))
                && bins.contains(name)
            {
                bits |= 0o111;
            }
            // Hosted snapshots use RemoteFetcher even for Git. Only
            // direct git archive output bypasses node-tar's reuse rules.
            if duplicate && kind.is_file() && !matches!(mode, ArchiveMode::Checkout) {
                let previous = path.symlink_metadata()?;
                if previous.is_file() && previous.nlink() == 1 {
                    bits = previous.mode();
                }
            }
            options.mode(0o666 | (bits & 0o111));
        }
        if duplicate {
            fs::remove_file(path)?;
        }
        let mut file = options.open(path)?;
        let expected = entry.size();
        let written = if cfg!(windows) && expected > 8192 {
            copy_buffered_member(&mut entry, &mut file, expected)?
        } else {
            io::copy(&mut entry, &mut file)?
        };
        if written != expected {
            if mode.is_checkout() {
                return Err(Error::new(
                    ErrorKind::UnexpectedEof,
                    "truncated archive entry",
                ));
            }
            return Err(truncated_member(expected, written));
        }
    }
    let reader = archive.into_inner();
    if let Some((start, size)) = padding {
        let available = (u64::MAX - reader.limit()).saturating_sub(start);
        if available < size.next_multiple_of(512)
            && next_error
                .as_ref()
                .is_none_or(|e| matches!(e.kind(), ErrorKind::Other | ErrorKind::UnexpectedEof))
        {
            return Err(truncated_member(size, available));
        }
    }
    if let Some(error) = next_error {
        return Err(error);
    }
    if skipped_special && files.is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "archive contains no package files",
        ));
    }
    // tar stops at its end marker. Read the gzip trailer as well, so a
    // missing trailer or failed CRC cannot pass as a successful extraction.
    let mut trailer = std::io::Read::take(reader, remaining + 1);
    if io::copy(&mut trailer, &mut io::sink())? > remaining {
        return Err(Error::other("unpacked size limit exceeded"));
    }
    Ok(ArchiveContents { files, conflicts })
}
#[cfg(test)]
mod tests {
    use super::*;

    fn extract_files(data: &[u8], dest: &Path) -> io::Result<HashSet<PathBuf>> {
        Ok(extract_with_mode(data, dest, ArchiveMode::Extract)?.files)
    }

    #[test]
    fn buffered_member_combines_short_reads_and_reports_final_write_errors() {
        struct Chunks<'a>(&'a [u8]);
        impl io::Read for Chunks<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                let len = out.len().min(4096);
                io::Read::read(&mut self.0, &mut out[..len])
            }
        }

        #[derive(Default)]
        struct Output {
            data: Vec<u8>,
            writes: usize,
            fail_after: Option<usize>,
        }
        impl io::Write for Output {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                if self.fail_after == Some(self.writes) {
                    return Err(Error::other("final write"));
                }
                self.writes += 1;
                self.data.extend_from_slice(data);
                Ok(data.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let body = (0..131_073).map(|i| i as u8).collect::<Vec<_>>();
        let size = body.len() as u64;
        let mut direct = Output::default();
        assert_eq!(io::copy(&mut Chunks(&body), &mut direct).unwrap(), size);
        let mut buffered = Output::default();
        let n = copy_buffered_member(&mut Chunks(&body), &mut buffered, size).unwrap();
        assert_eq!(n, size);
        assert_eq!(buffered.data, body);
        assert_eq!(direct.data, body);
        assert!(buffered.writes < direct.writes);
        assert_eq!(buffered.writes, 3);
        eprintln!("member writes: {} -> {}", direct.writes, buffered.writes);

        let mut failing = Output {
            fail_after: Some(2),
            ..Output::default()
        };
        let err = copy_buffered_member(&mut Chunks(&body), &mut failing, size).unwrap_err();
        assert_eq!(err.to_string(), "final write");

        // The caller needs the actual count for its truncated tar diagnostic.
        let mut short = Chunks(&body[..8193]);
        let n = copy_buffered_member(&mut short, &mut io::sink(), size).unwrap();
        assert_eq!(n, 8193);
    }

    #[test]
    fn windows_reserved_member_characters_match_node_tar() {
        assert_eq!(
            windows_member("guide|<>?é"),
            "guide\u{f07c}\u{f03c}\u{f03e}\u{f03f}é"
        );
        assert_eq!(windows_member("plain.js"), "plain.js");
        assert!(stripped(Path::new("package/docs/a:b")).is_err());
        #[cfg(windows)]
        assert_eq!(
            stripped(Path::new("package/docs|api/name?.txt")).unwrap(),
            Path::new("docs\u{f07c}api/name\u{f03f}.txt")
        );
    }

    // npm/cli 7acc3775 node-tar parse.js reports the bytes remaining
    // in the padded member, excluding bytes already passed to the writer.
    #[test]
    fn truncated_tar_body_reports_block_counts() {
        let mut header = tar::Header::new_ustar();
        header.set_path("package/package.json").unwrap();
        header.set_mode(0o644);
        for (size, have, needed, buffered) in [
            (1025, 0, 1536, 0),
            (1025, 16, 1536, 16),
            (1025, 513, 1023, 0),
            (1025, 1025, 511, 0),
            (4, 5, 512, 5),
            (4, 511, 512, 511),
        ] {
            header.set_size(size);
            header.set_cksum();
            let dir = tempfile::tempdir().unwrap();
            let mut bytes = header.as_bytes().to_vec();
            bytes.resize(512 + have, 0);
            let error = extract(&bytes, dir.path()).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::UnexpectedEof);
            assert_eq!(archive_error_code(&error), "ETAR");
            let expected =
                format!("Truncated input (needed {needed} more bytes, only {buffered} available)");
            assert_eq!(error.to_string(), expected);
        }
    }

    // npm/cli 7acc3775 node-tar parse.js MAYBEEND reports a truncated
    // padded block even when pacote never writes the final entry.
    #[test]
    fn filtered_members_report_body_and_padding_shortfalls() {
        let mut first = tar::Header::new_ustar();
        first.set_path("package/.npmignore").unwrap();
        first.set_mode(0o644);
        first.set_size(0);
        first.set_cksum();
        for (name, flag) in [
            ("package/volume", b'V'),
            ("package/name", b'N'),
            ("package/pax", b'X'),
            ("package/global", b'g'),
            ("package/.gitignore", b'0'),
            ("package/.npmignore/child", b'0'),
            ("top-level", b'0'),
        ] {
            let mut last = tar::Header::new_ustar();
            last.set_path(name).unwrap();
            last.set_entry_type(tar::EntryType::new(flag));
            last.set_mode(0o644);
            last.set_size(1025);
            last.set_cksum();
            for (have, needed, buffered) in [(16, 1536, 16), (513, 1023, 0), (1025, 511, 0)] {
                let dir = tempfile::tempdir().unwrap();
                let mut bytes = first.as_bytes().to_vec();
                bytes.extend_from_slice(last.as_bytes());
                bytes.resize(1024 + have, 0);
                let error = extract(&bytes, dir.path()).unwrap_err();
                assert_eq!(error.kind(), ErrorKind::UnexpectedEof, "{name}");
                let expected = format!(
                    "Truncated input (needed {needed} more bytes, only {buffered} available)"
                );
                assert_eq!(error.to_string(), expected, "{name}");
            }
        }
    }

    // Keep the native unpacked size limit even when npm/cli 7acc3775
    // node-tar header.js treats a trailing slash as a directory.
    #[test]
    fn filtered_payloads_cannot_exceed_the_decode_budget() {
        for (name, flag) in [
            ("package/dir/", b'0'),
            ("package/dir", b'5'),
            ("package/unknown", 255),
            ("package/volume", b'V'),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_path(name).unwrap();
            header.set_entry_type(tar::EntryType::new(flag));
            header.set_size(1024 * 1024 * 1024 + 1);
            header.set_mode(0o644);
            header.set_cksum();
            let root = tempfile::tempdir().unwrap();
            let error = extract(header.as_bytes(), root.path()).unwrap_err();
            assert_eq!(error.to_string(), "unpacked size limit exceeded");
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        }
    }

    // npm/cli 7acc3775 node-tar parse.js "path is required" skips
    // unnamed headers even when the raw stream starts with an old V7 entry.
    #[test]
    fn unnamed_v7_prefix_still_requires_a_valid_checksum_and_named_entry() {
        let mut tar = tar::Builder::new(Vec::new());
        let mut blank = tar::Header::new_old();
        blank.set_size(513);
        blank.set_mode(0o644);
        blank.set_cksum();
        tar.append(&blank, &[0; 513][..]).unwrap();
        let mut header = tar::Header::new_old();
        header.set_size(4);
        header.set_mode(0o644);
        tar.append_data(&mut header, "package/file", &b"keep"[..])
            .unwrap();
        let mut bytes = tar.into_inner().unwrap();
        let root = tempfile::tempdir().unwrap();
        let err = extract(&bytes[..1536], root.path()).unwrap_err();
        assert_eq!(err.to_string(), "unrecognized archive");
        extract(&bytes, root.path()).unwrap();
        assert_eq!(fs::read(root.path().join("file")).unwrap(), b"keep");
        bytes[101] ^= 1;
        let clean = tempfile::tempdir().unwrap();
        let err = extract(&bytes, clean.path()).unwrap_err();
        assert_eq!(err.to_string(), "unrecognized archive");
        assert_eq!(fs::read_dir(clean.path()).unwrap().count(), 0);
    }

    #[test]
    fn v7_tar_checks_headers_and_reuses_the_same_reader_for_comparison() {
        use extracted::{VerifiedContent, matches_verified};

        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_old();
        let body = br#"{"name":"demo","version":"1.0.0"}"#;
        header.set_size(body.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, "package/package.json", &body[..])
            .unwrap();
        let mut bytes = tar.into_inner().unwrap();
        assert_eq!(&bytes[257..512], &[0; 255]);
        let dir = tempfile::tempdir().unwrap();
        extract(&bytes, dir.path()).unwrap();
        let file = dir.path().join("package.json");
        assert_eq!(fs::read(&file).unwrap(), body);
        let hash = modpkg_ssri::from_data(&bytes, "sha512").unwrap();
        let pin = Integrity::parse(&hash.to_string()).unwrap();
        let snapshot = || VerifiedContent::from_reader(&bytes[..], &pin, None).unwrap();
        assert!(matches_verified(snapshot(), dir.path()).unwrap());
        fs::write(file, "changed").unwrap();
        assert!(matches_verified(snapshot(), dir.path()).is_err());

        bytes[0] ^= 1;
        let clean = tempfile::tempdir().unwrap();
        let error = extract(&bytes, clean.path()).unwrap_err();
        assert_eq!(archive_error_code(&error), "ETAR");
        assert_eq!(fs::read_dir(clean.path()).unwrap().count(), 0);
    }

    // npm/cli 7acc3775 node-tar header.js ignores unused V7 padding
    // when there is no USTAR signature. Its checksum covers all 512 bytes.
    #[test]
    fn v7_space_padding_still_requires_a_valid_checksum() {
        for width in [1, 6, 255] {
            let mut tar = tar::Builder::new(Vec::new());
            let mut header = tar::Header::new_old();
            header.as_mut_bytes()[257..257 + width].fill(b' ');
            header.set_size(4);
            header.set_mode(0o644);
            tar.append_data(&mut header, "package/index.js", &b"keep"[..])
                .unwrap();
            let mut bytes = tar.into_inner().unwrap();
            let dir = tempfile::tempdir().unwrap();
            extract(&bytes, dir.path()).unwrap();
            assert_eq!(fs::read(dir.path().join("index.js")).unwrap(), b"keep");

            bytes[257] = 0;
            let clean = tempfile::tempdir().unwrap();
            let error = extract(&bytes, clean.path()).unwrap_err();
            assert_eq!(archive_error_code(&error), "ETAR");
            assert_eq!(fs::read_dir(clean.path()).unwrap().count(), 0);
        }
    }

    // npm/cli 7acc3775 node-tar parse.js detects the input format even
    // if a write splits the gzip magic or the first tar header.
    #[test]
    fn short_initial_chunks_replay_the_complete_archive_prefix() {
        use flate2::{Compression, write::GzEncoder};
        use ruzstd::encoding::{CompressionLevel, compress_to_vec};
        use std::io::{BufReader, Write};

        for mut header in [tar::Header::new_old(), tar::Header::new_ustar()] {
            let mut tar = tar::Builder::new(Vec::new());
            header.set_size(5);
            header.set_mode(0o644);
            tar.append_data(&mut header, "package/item", &b"hello"[..])
                .unwrap();
            let plain = tar.into_inner().unwrap();
            let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(&plain).unwrap();
            let gzip = encoder.finish().unwrap();
            // npm/cli 7acc3775 node-tar parse.js detects Zstandard by
            // its four magic bytes, independent of the package suffix.
            let zstd = compress_to_vec(plain.as_slice(), CompressionLevel::Fastest);
            for bytes in [&plain, &gzip, &zstd] {
                for capacity in [1, 2, 261, 511, 512] {
                    let reader = BufReader::with_capacity(capacity, bytes.as_slice());
                    let dir = tempfile::tempdir().unwrap();
                    unpack(reader, dir.path(), ArchiveMode::Extract).unwrap();
                    assert_eq!(fs::read(dir.path().join("item")).unwrap(), b"hello");
                }
            }
        }
    }

    // npm/cli 7acc3775 node-tar parse.js write() checks for both gzip
    // and zstd signatures. Fewer than four bytes never reach gunzip.
    #[test]
    fn incomplete_compression_signature_is_an_unrecognized_archive() {
        use std::io::BufReader;

        let root = tempfile::tempdir().unwrap();
        let magic = [31, 139, 8, 0];
        for capacity in [1, 2, 3, 4, 512] {
            for (bytes, code) in [
                (&magic[..1], "ETAR"),
                (&magic[..2], "ETAR"),
                (&magic[..3], "ETAR"),
                (&[31, 139, 9][..], "ETAR"),
                (&magic[..], "Z_BUF_ERROR"),
                (&[31, 139, 9, 0][..], "Z_DATA_ERROR"),
                (&[31, 139, 8, 255][..], "Z_DATA_ERROR"),
            ] {
                let reader = BufReader::with_capacity(capacity, bytes);
                let err = unpack(reader, root.path(), ArchiveMode::Extract).unwrap_err();
                assert_eq!(archive_error_code(&err), code, "{capacity} {bytes:?}");
            }
        }
    }

    #[test]
    fn gzip_trailer_errors_are_distinct_from_tar_errors() {
        use flate2::{Compression, write::GzEncoder};
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        let compress = |bytes: &[u8]| {
            let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
            gzip.write_all(bytes).unwrap();
            gzip.finish().unwrap()
        };
        let classify = |bytes: &[u8]| {
            let error = extract(bytes, dir.path()).unwrap_err();
            archive_error_code(&error)
        };
        // npm/cli 7acc3775, offline ci with a local file dependency.
        assert_eq!(classify(&compress(&[])), "ETAR");
        assert_eq!(classify(&compress(&[0; 1024])), "ETAR");
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        header.set_size(5);
        header.set_mode(0o644);
        tar.append_data(&mut header, "package/item", &b"hello"[..])
            .unwrap();
        let mut plain = tar.into_inner().unwrap();
        let data = compress(&plain);
        plain[0] ^= 1;
        for broken in [&plain[..300], &plain[..512]] {
            let gzip = compress(broken);
            for bytes in [broken, gzip.as_slice()] {
                let error = extract(bytes, dir.path()).unwrap_err();
                assert_eq!(error.to_string(), "unrecognized archive");
                assert_eq!(archive_error_code(&error), "ETAR");
                assert!(!dir.path().join("item").exists());
            }
        }
        extract(&data, dir.path()).unwrap();
        assert_eq!(std::fs::read(dir.path().join("item")).unwrap(), b"hello");
        let mut data = compress(&[0; 1024]);
        let size = data.len();
        assert_eq!(classify(&data[..size - 4]), "Z_BUF_ERROR");
        data[size - 8] ^= 1;
        assert_eq!(classify(&data), "Z_DATA_ERROR");
        assert_eq!(classify(&compress(&[1; 1024])), "ETAR");
    }

    // npm/cli 7acc3775 node-tar parse.js and minizlib: gzip integrity
    // errors precede TAR_BAD_ARCHIVE for a malformed first tar header.
    #[test]
    fn trailer_diagnostics_survive_an_unrecognized_first_tar_header() {
        use flate2::{Compression, write::GzEncoder};
        use std::io::Write;

        let dir = tempfile::tempdir().unwrap();
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(&b"malformed header".repeat(80)).unwrap();
        let gzip = encoder.finish().unwrap();
        let size = gzip.len();
        let error = |data: &[u8]| extract(data, dir.path()).unwrap_err();
        assert_eq!(archive_error_code(&error(&gzip)), "ETAR");
        assert_eq!(archive_error_code(&error(&gzip[..size - 5])), "Z_BUF_ERROR");
        for (offset, reason) in [(8, "incorrect data check"), (4, "incorrect length check")] {
            let mut broken = gzip.clone();
            broken[size - offset] ^= 1;
            let err = error(&broken);
            assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
            assert_eq!(err.to_string(), reason);
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn concatenated_members_share_a_tar_stream_and_validate_each_trailer() {
        use flate2::{Compression, write::GzEncoder};
        use std::io::Write;

        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_ustar();
        header.set_size(5);
        header.set_mode(0o644);
        tar.append_data(&mut header, "package/item", &b"hello"[..])
            .unwrap();
        let raw = tar.into_inner().unwrap();
        let mut data = Vec::new();
        for part in [&raw[..200], &[], &raw[200..514], &raw[514..]] {
            let mut member = GzEncoder::new(&mut data, Compression::fast());
            member.write_all(part).unwrap();
            member.finish().unwrap();
        }
        let size = data.len();
        data.extend([0; 8]);
        let dir = tempfile::tempdir().unwrap();
        extract(&data, dir.path()).unwrap();
        assert_eq!(fs::read(dir.path().join("item")).unwrap(), b"hello");
        data[size - 8] ^= 1;
        let other = tempfile::tempdir().unwrap();
        let err = extract(&data, other.path()).unwrap_err();
        assert_eq!(archive_error_code(&err), "Z_DATA_ERROR");
    }

    #[test]
    fn ignore_rename_keeps_the_first_file_or_implicit_directory() {
        let mut archive = tar::Builder::new(Vec::new());
        for (name, payload) in [
            ("package/package.json", r#"{"name":"sample"}"#),
            ("package/a/.gitignore", "first"),
            ("package/a/.npmignore/deep/file", "skip"),
            ("package/b/.npmignore/child", "child"),
            ("package/b/.gitignore", "skip"),
            ("package/next", "next"),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_size(payload.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, name, payload.as_bytes())
                .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive.into_inner().unwrap();
        let expected = vec![
            ArchiveConflict::FileBlocksDirectory("a/.npmignore".into()),
            ArchiveConflict::DirectoryBlocksFile("b/.npmignore".into()),
        ];
        let result = file::extract_with_conflicts(&bytes, dir.path()).unwrap();
        assert_eq!(result, expected);
        for (name, expected) in [
            ("a/.npmignore", "first"),
            ("b/.npmignore/child", "child"),
            ("next", "next"),
        ] {
            assert_eq!(fs::read_to_string(dir.path().join(name)).unwrap(), expected);
        }
        let compared = extract_with_mode(&bytes, dir.path(), ArchiveMode::Compare(false)).unwrap();
        assert_eq!(compared.files.len(), 4);
        assert!(compared.conflicts.is_empty());

        use extracted::{ExtractionCache, extract_verified_with_conflicts};
        let cache = ExtractionCache::default();
        let hash = modpkg_ssri::from_data(&bytes, "sha512").unwrap();
        let hint = hash.to_string();
        let pin = Integrity::parse(&hint).unwrap();
        for _ in 0..2 {
            let alias = tempfile::tempdir().unwrap();
            let content = extracted::VerifiedContent::from_reader(&bytes[..], &pin, None).unwrap();
            let path = alias.path();
            let result = extract_verified_with_conflicts(content, &hint, path, Some(&cache));
            assert_eq!(result.unwrap(), expected);
            assert_eq!(fs::read(alias.path().join("next")).unwrap(), b"next");
        }
    }

    #[test]
    fn old_gnu_path_requires_complete_bounded_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::new(b'N'));
        header.set_path("package/meta").unwrap();
        header.set_mode(0o644);
        for (size, expected) in [
            (7, ErrorKind::UnexpectedEof),
            (1_048_577, ErrorKind::InvalidData),
        ] {
            header.set_size(size);
            header.set_cksum();
            let error = extract_files(header.as_bytes(), dir.path()).unwrap_err();
            assert_eq!(error.kind(), expected);
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn old_pax_records_require_byte_lengths_and_preserve_the_last_path() {
        let mut pending = LegacyTarMetadata::default();
        old_pax_records(b"15 path=before\n1 path=bad\n", &mut pending).unwrap();
        assert_eq!(pending.path.as_deref(), Some("before"));
        old_pax_records("17 path=a=é.txt\n".as_bytes(), &mut pending).unwrap();
        assert_eq!(pending.path.as_deref(), Some("a=é.txt"));
        old_pax_records(b"10 size=1\n10 size=9\n", &mut pending).unwrap();
        assert_eq!(pending.size, Some(9));
        old_pax_records(b"7 size\n", &mut pending).unwrap();
        assert_eq!(pending.size, Some(0));
        assert!(old_pax_records(b"11 size=-1\n", &mut pending).is_err());
    }

    // npm/cli 7acc3775 node-tar pax.js parseKVLine size conversion.
    #[test]
    fn old_pax_size_accepts_equivalent_integer_spellings_only() {
        for text in ["3.0", "3e0", " 3 ", "0x3", "0b11", "0o3", "+3"] {
            let mut pending = LegacyTarMetadata::default();
            let length = 9 + text.len();
            let line = format!("{length} size={text}\n");
            old_pax_records(line.as_bytes(), &mut pending).unwrap();
            assert_eq!(pending.size, Some(3), "{text}");
        }
        for text in ["-1", "3.5", "NaN", "Infinity", "0x+3", "0o8"] {
            assert_eq!(old_pax_size(text), None, "{text}");
        }
    }

    // npm/cli 7acc3775 node-tar pax.js parseKVLine slices by the decimal
    // length of the parsed count, even when the separator is not a space.
    #[test]
    fn old_pax_length_spelling_cannot_shift_the_field_name() {
        let mut pending = LegacyTarMetadata::default();
        old_pax_records(b"22 path=package/first\n", &mut pending).unwrap();
        for record in [
            "023 path=package/alias\n",
            "+23 path=package/alias\n",
            "23  path=package/alias\n",
            "220path=package/alias\n",
            "25😀path=package/alias\n",
        ] {
            old_pax_records(record.as_bytes(), &mut pending).unwrap();
            assert_eq!(pending.path.as_deref(), Some("package/first"));
        }
        old_pax_records("24：path=package/other\n".as_bytes(), &mut pending).unwrap();
        assert_eq!(pending.path.as_deref(), Some("package/other"));
        old_pax_records(b"22:path=package/alias\n", &mut pending).unwrap();
        assert_eq!(pending.path.as_deref(), Some("package/alias"));
    }

    #[test]
    fn old_pax_records_reject_conflicting_sizes_before_writing() {
        let mut archive = tar::Builder::new(Vec::new());
        for (flag, data) in [(b'X', "10 size=4\n"), (b'0', "abc")] {
            let mut header = tar::Header::new_ustar();
            header.set_entry_type(tar::EntryType::new(flag));
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, "package/entry", data.as_bytes())
                .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive.into_inner().unwrap();
        let error = extract_files(&bytes, dir.path()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn old_gnu_path_names_one_member_and_uses_normal_ignore_rules() {
        let mut archive = tar::Builder::new(Vec::new());
        for (name, flag, payload) in [
            ("package/pax", b'X', "10 size=9\n"),
            ("package/attrs", b'X', "18 type=Directory\n12 mode=493\n"),
            ("package/path", b'X', "35 path=package/old=pax/.gitignore\n"),
            ("package/pax-fallback", b'0', "old rules"),
            ("package/meta", b'N', "package/docs/.gitignore\0"),
            ("package/fallback", b'0', "rules"),
            ("package/next", b'0', "next"),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::new(flag));
            header.set_size(payload.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, name, payload.as_bytes())
                .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive.into_inner().unwrap();
        let files = extract_files(&bytes, dir.path()).unwrap();
        assert_eq!(files.len(), 3);
        let old = dir.path().join("old=pax/.npmignore");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(old.metadata().unwrap().permissions().mode() & 0o111, 0);
        }
        assert_eq!(fs::read(old).unwrap(), b"old rules");
        let ignore = dir.path().join("docs/.npmignore");
        assert_eq!(fs::read(ignore).unwrap(), b"rules");
        assert_eq!(fs::read(dir.path().join("next")).unwrap(), b"next");
    }

    #[test]
    fn gnu_metadata_does_not_replace_files_or_hide_the_next_header() {
        let mut archive = tar::Builder::new(Vec::new());
        for (name, flag, payload) in [
            ("package/volume", b'V', ""),
            ("package/doc/old", b'0', "old"),
            ("package/acl", b'A', "attributes"),
            ("package/inode", b'I', "inode"),
            ("package/unknown", b'Z', "ignored"),
            ("package/doc/old", b'Q', "replacement"),
            ("package/doc/old", b'M', "continuation"),
            ("package/doc", b'D', "Ynew\0\0"),
            ("package/doc/new", b'0', "new"),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::new(flag));
            header.set_size(payload.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, name, payload.as_bytes())
                .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let bytes = archive.into_inner().unwrap();
        let files = extract_files(&bytes, dir.path()).unwrap();
        assert_eq!(files.len(), 2);
        for name in ["volume", "acl", "inode", "unknown"] {
            assert!(!dir.path().join(name).exists());
        }
        for name in ["old", "new"] {
            let path = dir.path().join("doc").join(name);
            assert_eq!(fs::read_to_string(path).unwrap(), name);
        }
    }

    #[test]
    fn gnu_metadata_requires_complete_bounded_payloads() {
        let dir = tempfile::tempdir().unwrap();
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::new(b'D'));
        header.set_path("package/doc").unwrap();
        header.set_mode(0o644);
        for (size, expected) in [
            (7, ErrorKind::UnexpectedEof),
            (1_073_741_825, ErrorKind::Other),
        ] {
            header.set_size(size);
            header.set_cksum();
            let error = extract_files(header.as_bytes(), dir.path()).unwrap_err();
            assert_eq!(error.kind(), expected);
        }
        assert!(!dir.path().join("doc").exists());
    }

    #[test]
    fn archive_destinations_reset_between_parents_and_replacements() {
        let mut archive = tar::Builder::new(Vec::new());
        for (name, payload) in [
            ("package/a/long/path/to/data", "first"),
            ("package/b/x", "second"),
            ("package/x", "third"),
            ("package/b/x", "last"),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_size(payload.len() as u64);
            header.set_mode(0o644);
            archive
                .append_data(&mut header, name, payload.as_bytes())
                .unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        let files = extract_files(&archive.into_inner().unwrap(), dir.path()).unwrap();
        assert_eq!(files.len(), 3);
        for (name, expected) in [
            ("a/long/path/to/data", "first"),
            ("b/x", "last"),
            ("x", "third"),
        ] {
            assert_eq!(fs::read_to_string(dir.path().join(name)).unwrap(), expected);
        }
    }

    #[test]
    fn nested_paths_still_normalize_and_validate_beyond_the_capacity_hint() {
        let deep = "directory/".repeat(32);
        let expected = PathBuf::from(format!("{deep}entry.js"));
        let archive = format!("package/{deep}././entry.js");
        assert_eq!(stripped(Path::new(&archive)).unwrap(), expected);
        assert_eq!(stripped(Path::new("package/")).unwrap(), Path::new(""));
        for tail in ["../file", "drive:part", "../.."] {
            let path = format!("package/{deep}{tail}");
            assert_eq!(
                stripped(Path::new(&path)).unwrap_err().kind(),
                ErrorKind::InvalidData
            );
        }
    }

    #[test]
    fn paths() {
        assert_eq!(
            stripped(Path::new("package/lib/test.js")).unwrap(),
            Path::new("lib/test.js")
        );
        for s in ["../a", "/a", "package/../../x", "package/c:/x"] {
            assert!(stripped(Path::new(s)).is_err())
        }
    }
}
