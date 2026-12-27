//! Stream complete, integrity-bound snapshots for package extraction.
use modpkg_cacache::{VerifiedContent, read_verified};
use modpkg_ssri::{Integrity, from_data};
use std::io::{self, Read};

#[test]
fn supports_every_algorithm_and_rejects_downgrades() {
    let data = b"archive payload";
    let temp = tempfile::tempdir().unwrap();
    for algorithm in ["sha1", "sha256", "sha384", "sha512"] {
        let hash = from_data(data, algorithm).unwrap();
        let sri = Integrity::parse(&hash.to_string()).unwrap();
        let mut snapshot =
            VerifiedContent::from_reader(&data[..], &sri, Some(data.len() as u64)).unwrap();
        assert_eq!(snapshot.digest(), &hash);
        assert_eq!(snapshot.as_slice().unwrap(), data);
        snapshot.publish(temp.path()).unwrap();
        assert_eq!(
            read_verified(temp.path(), &sri)
                .unwrap()
                .as_slice()
                .unwrap(),
            data
        );
    }
    let weak = from_data(data, "sha1").unwrap();
    let wrong = from_data(b"incorrect", "sha512").unwrap();
    let sri = Integrity::parse(&format!("{weak} {wrong}")).unwrap();
    assert!(VerifiedContent::from_reader(&data[..], &sri, None).is_err());
    assert!(read_verified(temp.path(), &sri).is_err());
    let actual = from_data(data, "sha512").unwrap();
    let multi = Integrity::parse(&format!("{wrong} {actual}")).unwrap();
    assert_eq!(
        VerifiedContent::from_reader(&data[..], &multi, None)
            .unwrap()
            .digest(),
        &actual
    );
    assert_eq!(
        read_verified(temp.path(), &multi).unwrap().digest(),
        &actual
    );
}

#[test]
fn a_partial_stream_cannot_be_exposed() {
    let input = b"archive";
    let pin = Integrity::parse(&from_data(input, "sha512").unwrap().to_string()).unwrap();
    struct FailOnRead;
    impl Read for FailOnRead {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("late read error"))
        }
    }
    let err = VerifiedContent::from_reader(input.as_slice().chain(FailOnRead), &pin, None)
        .err()
        .unwrap();
    assert_eq!(err.to_string(), "late read error");
    let err = VerifiedContent::from_reader(input.as_slice(), &pin, Some(8))
        .err()
        .unwrap();
    assert!(err.to_string().starts_with("EBADSIZE"));
    let err = VerifiedContent::from_reader(&input[..6], &pin, None)
        .err()
        .unwrap();
    assert!(err.to_string().starts_with("EINTEGRITY"));
}

#[test]
fn unknown_size_spills_and_url_pin_must_match_manifest() {
    let bytes = vec![7; 4 * 1024 * 1024 + 1];
    let pin = |data: &[u8], algorithm| {
        Integrity::parse(&from_data(data, algorithm).unwrap().to_string()).unwrap()
    };
    let index = pin(&bytes, "sha1");
    let mut snapshot = VerifiedContent::from_reader(&bytes[..], &index, None).unwrap();
    assert!(snapshot.as_slice().is_none());
    let different = pin(b"wrong bytes", "sha256");
    assert!(snapshot.check_pin(&different).is_err());
    snapshot.check_pin(&pin(&bytes, "sha256")).unwrap();
    let mut prefix = [0; 8];
    snapshot.read_exact(&mut prefix).unwrap();
    assert_eq!(prefix, [7; 8]);
    assert_eq!(snapshot.into_bytes().unwrap(), bytes);
}
