//! Release lock timing without a counting allocator. No registry or scripts.
use modpkg_arborist::{Arborist, Shrinkwrap};
use serde_json::{json, Value};
use std::{fs, time::Instant};

const COUNT: usize = 1_000;
const ROUNDS: usize = 9;

fn encode(lock: &Value) -> Vec<u8> {
    format!("\u{feff}{lock:#}\n")
        .replace('\n', "\r\n")
        .into_bytes()
}

fn main() {
    let version = std::env::args().nth(1).unwrap().parse::<u64>().unwrap();
    assert!(matches!(version, 2 | 3));
    let installed = std::env::args()
        .nth(2)
        .map_or(COUNT, |count| count.parse::<usize>().unwrap());
    assert!((2..=COUNT).contains(&installed));
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let path = root.join("package-lock.json");
    let mut lock = json!({
        "name":"root", "version":"1.0.0", "lockfileVersion":version,
        "packages":{"":{"name":"root","version":"1.0.0","dependencies":{}}}
    });
    let digest = |data: &[u8]| modpkg_ssri::from_data(data, "sha512").unwrap().to_string();
    let integrity = digest(b"original");
    for i in 0..COUNT {
        let name = format!("pkg-{i:04}");
        let location = format!("node_modules/{name}");
        if i < installed {
            let dir = root.join(&location);
            fs::create_dir_all(&dir).unwrap();
            let manifest = json!({"name":name,"version":"1.0.0"});
            fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        }
        let record = json!({
            "version":"1.0.0", "resolved":format!("https://example.invalid/{name}.tgz"),
            "integrity":integrity
        });
        lock["packages"][""]["dependencies"][&name] = json!("1.0.0");
        if version == 2 {
            lock["dependencies"][&name] = record.clone();
        }
        lock["packages"][location] = record;
    }
    fs::write(root.join("package.json"), lock["packages"][""].to_string()).unwrap();
    let bytes = encode(&lock);
    let payload = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap();
    let mut edited = lock.clone();
    let changed = &mut edited["packages"]["node_modules/pkg-0001"];
    changed["integrity"] = json!(digest(b"modified"));
    changed["resolved"] = json!("https://example.invalid/pkg-xxxx.tgz");
    if version == 2 {
        let record = changed.clone();
        edited["dependencies"]["pkg-0001"] = record;
    }
    let stale = encode(&edited);
    assert_eq!(bytes.len(), stale.len());
    assert_ne!(bytes, stale);

    let arb = Arborist::new(root);
    let (_, reference) = arb.load_install_snapshot(&bytes).unwrap();
    let mut parse_ns = Vec::with_capacity(ROUNDS);
    let mut load_ns = [const { Vec::new() }; 3];
    for round in 0..=ROUNDS {
        let start = Instant::now();
        let parsed: Value = serde_json::from_slice(payload).unwrap();
        let elapsed = start.elapsed().as_nanos();
        if round > 0 {
            parse_ns.push(elapsed);
        }
        assert_eq!(encode(&parsed), bytes);
        let parsed = Shrinkwrap::from_json(parsed).unwrap();
        assert_eq!(parsed.packages.len(), COUNT + 1);

        // Each mode runs first, second and third equally often. The stale
        // reference points to bytes of equal length with different metadata.
        for offset in 0..3 {
            let mode = (round + offset) % 3;
            let (input, expected) = if mode == 2 {
                (&stale, &edited)
            } else {
                (&bytes, &lock)
            };
            fs::write(&path, input).unwrap();
            let snapshot = (mode != 0).then_some(&reference);
            let start = Instant::now();
            let tree = arb.load_actual_with_reference(snapshot).unwrap();
            let elapsed = start.elapsed().as_nanos();
            if round > 0 {
                load_ns[mode].push(elapsed);
            }
            assert_eq!(tree.inventory.iter().len(), installed + 1);
            for i in 0..installed {
                let location = format!("node_modules/pkg-{i:04}");
                let package = &tree.inventory.get(&location).unwrap().package;
                for field in ["version", "resolved", "integrity"] {
                    assert_eq!(package[field], expected["packages"][&location][field]);
                }
            }
            assert_eq!(fs::read(&path).unwrap(), *input);
            assert!(!root.join("node_modules/.package-lock.json").exists());
        }
    }
    let [fresh, reused, invalidated] = load_ns;
    let report = json!({
        "version":version, "bytes":bytes.len(), "records":COUNT + 1, "installed":installed,
        "parse_ns":parse_ns, "fresh_ns":fresh, "reuse_ns":reused, "stale_ns":invalidated
    });
    println!("{report}");
}
