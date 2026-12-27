//! Graph assertions from npm/cli workspaces/arborist/test/isolated-mode.js.
//! Each fixture preserves the upstream rule selection and expected resolution graph.
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

fn write_package(dir: &Path, pkg: &Value) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    fs::write(dir.join("index.js"), "").unwrap();
    fs::write(
        dir.join("bin.js"),
        "#!/usr/bin/env node\nconsole.log('bin')",
    )
    .unwrap();
}

// Equivalent of fixtures/isolated-nock.js, serving only the fixture's packuments and tarballs.
struct Registry {
    url: String,
    address: std::net::SocketAddr,
    task: Option<thread::JoinHandle<()>>,
}
impl Drop for Registry {
    fn drop(&mut self) {
        let _ = TcpStream::connect(self.address);
        self.task.take().unwrap().join().unwrap();
    }
}
impl Registry {
    fn start(graph: &Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let url = format!("http://{address}");
        let mut packuments = HashMap::new();
        let mut routes = HashMap::new();
        for mut pkg in graph["registry"].as_array().unwrap().iter().cloned() {
            let dir = tempfile::tempdir().unwrap();
            if let Some(bundled) = pkg.as_object_mut().unwrap().remove("bundledDeps") {
                for dep in bundled.as_array().unwrap() {
                    write_package(
                        &dir.path()
                            .join("node_modules")
                            .join(dep["name"].as_str().unwrap()),
                        dep,
                    );
                }
            }
            write_package(dir.path(), &pkg);
            let archive = Package::load(dir.path())
                .unwrap()
                .archive(
                    &Options {
                        destination: dir.path().to_owned(),
                        dry_run: true,
                        ignore_scripts: true,
                        foreground: false,
                        workspace_prefix: None,
                        global_ignore_file: None,
                    },
                    &[],
                )
                .unwrap();
            let name = pkg["name"].as_str().unwrap().to_owned();
            let version = pkg["version"].as_str().unwrap().to_owned();
            let path = format!(
                "/{name}/-/{}-{version}.tgz",
                name.rsplit('/').next().unwrap()
            );
            pkg["dist"] =
                json!({"tarball":format!("{url}{path}"),"integrity":archive.contents["integrity"]});
            pkg["bin"] = json!("./bin.js");
            routes.insert(path, archive.data);
            let doc = packuments.entry(format!("/{name}")).or_insert_with(
                || json!({"name":name,"dist-tags":{"latest":version},"versions":{}}),
            );
            doc["versions"][version] = pkg;
        }
        for (name, doc) in packuments {
            routes.insert(name, doc.to_string().into_bytes());
        }
        let task = thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut r = BufReader::new(&stream);
                let mut head = String::new();
                if r.read_line(&mut head).unwrap() == 0 {
                    break;
                }
                for line in r.lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    assert!(!line.to_ascii_lowercase().starts_with("authorization:"));
                }
                let path = head
                    .strip_prefix("GET ")
                    .unwrap()
                    .split([' ', '?'])
                    .next()
                    .unwrap()
                    .replace("%2F", "/")
                    .replace("%2f", "/");
                let (status, body) = match routes.get(&path) {
                    Some(v) => ("200 OK", v.as_slice()),
                    None => ("404 Not Found", b"{}".as_slice()),
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .unwrap();
                stream.write_all(body).unwrap();
            }
        });
        Self {
            url,
            address,
            task: Some(task),
        }
    }
}
fn prepare(dir: &Path, graph: &Value) {
    let mut root = graph["root"].clone();
    if let Some(ws) = graph["workspaces"].as_array() {
        root["workspaces"] = json!(["packages/*"]);
        for pkg in ws {
            let name = pkg["name"].as_str().unwrap();
            if name.starts_with('@') {
                root["workspaces"] = json!(["packages/*", "packages/@*/*"]);
            }
            write_package(&dir.join("packages").join(name), pkg);
        }
    }
    write_package(dir, &root);
}
fn resolve(root: &Path, dir: &Path, name: &str) -> Option<PathBuf> {
    for parent in dir.ancestors().take_while(|p| p.starts_with(root)) {
        if let Ok(path) = parent.join("node_modules").join(name).canonicalize() {
            assert!(path.starts_with(root));
            return Some(path);
        }
    }
    None
}
fn identity(key: &str) -> (&str, &str) {
    key.split_whitespace()
        .next()
        .unwrap()
        .rsplit_once('@')
        .unwrap()
}
fn names<'a>(deps: &'a Value, names_set: &mut HashSet<&'a str>) {
    if let Some(map) = deps.as_object() {
        for (key, d) in map {
            if !key.ends_with("(root)") {
                names_set.insert(identity(key).0);
            }
            names(d, names_set);
        }
    }
}
struct Rules<'a> {
    root: &'a Path,
    enabled: &'a [Value],
    all: HashSet<&'a str>,
    direct: HashSet<&'a str>,
    locations: HashMap<(String, Vec<String>), PathBuf>,
}
impl Rules<'_> {
    fn has(&self, n: u8) -> bool {
        self.enabled.iter().any(|x| x == n)
    }
    // A require chain starts at the physical directory reached by the preceding link.
    fn required(&self, dir: &Path, name: &str) -> PathBuf {
        resolve(self.root, dir, name)
            .unwrap_or_else(|| panic!("Missing {name} from {}", dir.display()))
    }
    fn walk<'a>(
        &mut self,
        key: &'a str,
        deps: &'a Value,
        path: PathBuf,
        chain: &mut Vec<(&'a str, PathBuf)>,
    ) {
        let (name, version) = identity(key);
        if self.has(1) && !chain.is_empty() && !key.ends_with("(workspace)") {
            self.required(&path, name);
        }
        if self.has(3) {
            for direct in &self.direct {
                self.required(&path, direct);
            }
        }
        if self.has(5) && key.ends_with("(peer)") {
            let previous = &chain[chain.len().saturating_sub(2)].1;
            assert_eq!(
                path,
                self.required(previous, name),
                "peer {name} differs from parent's instance"
            );
        }
        let mut visible = HashSet::new();
        let mut peers = Vec::new();
        chain.push((name, path.clone()));
        if let Some(token) = deps.as_str() {
            let back: usize = token
                .strip_prefix("(back ")
                .unwrap()
                .strip_suffix(')')
                .unwrap()
                .parse()
                .unwrap();
            let (target, location) = &chain[chain.len() - 1 - back];
            visible.insert(*target);
            let actual = self.required(&path, target);
            if self.has(7) {
                assert_eq!(&actual, location, "dependency loop {target}");
            }
        } else {
            for (key, d) in deps.as_object().unwrap() {
                let (child, v) = identity(key);
                visible.insert(child);
                if key.ends_with("(peer)") {
                    peers.push(format!("{child}@{v}"));
                }
                let dir = self.required(&path, child);
                if self.has(7) {
                    let manifest: Value =
                        serde_json::from_slice(&fs::read(dir.join("package.json")).unwrap())
                            .unwrap();
                    assert_eq!(manifest["version"], v, "version of {child} from {name}");
                }
                self.walk(key, d, dir, chain);
            }
        }
        if self.has(4) {
            for candidate in self.all.difference(&self.direct) {
                if *candidate != name && !visible.contains(candidate) {
                    assert!(
                        resolve(self.root, &path, candidate).is_none(),
                        "{name} can access undeclared {candidate} from {}",
                        path.display()
                    );
                }
            }
        }
        if self.has(6) {
            peers.sort();
            let first = self
                .locations
                .entry((format!("{name}@{version}"), peers))
                .or_insert_with(|| path.clone());
            assert_eq!(&path, first, "duplicate {name}@{version}");
        }
        chain.pop();
    }
}
fn install(dir: &Path, registry: &Registry, strategy: &str, args: &[&str]) {
    run(dir, registry, strategy, "install", args);
}
fn run(dir: &Path, registry: &Registry, strategy: &str, action: &str, args: &[&str]) -> Vec<u8> {
    let cache = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mod"));
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy().to_ascii_lowercase();
        if name.starts_with("npm_") || name.ends_with("_proxy") {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .current_dir(dir)
        .env("HOME", cache.path())
        .env("USERPROFILE", cache.path())
        .env("npm_config_update_notifier", "false")
        .env("NO_PROXY", "*")
        .args([
            action,
            "--ignore-scripts",
            "--no-audit",
            "--no-fund",
            "--fetch-retries=0",
            "--registry",
            &registry.url,
            "--cache",
        ])
        .arg(cache.path())
        .arg(format!("--install-strategy={strategy}"))
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    out.stdout
}
fn case(line: &str) {
    let fixtures: Value =
        serde_json::from_str(include_str!("fixtures/isolated-mode.json")).unwrap();
    let f = &fixtures[line];
    let graph = &f["graph"];
    let registry = Registry::start(graph);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    prepare(&dir, graph);
    let mut all = HashSet::new();
    names(&f["resolved"], &mut all);
    let resolved = f["resolved"].as_object().unwrap();
    let (_, deps) = resolved
        .iter()
        .find(|(key, _)| key.ends_with("(root)"))
        .unwrap();
    for strategy in if line == "557" {
        &["linked", "hoisted"][..]
    } else {
        &["linked"][..]
    } {
        install(
            &dir,
            &registry,
            strategy,
            if line == "313" {
                &["--legacy-peer-deps"]
            } else {
                &[]
            },
        );
        if line == "979" {
            install(&dir, &registry, strategy, &["bar@^2.0.0"]);
        }
        let mut rules = Rules {
            root: &dir,
            enabled: f["rules"].as_array().unwrap(),
            all: all.clone(),
            direct: deps
                .as_object()
                .unwrap()
                .keys()
                .map(|k| identity(k).0)
                .collect(),
            locations: HashMap::new(),
        };
        for (key, children) in resolved {
            let start = if key.ends_with("(root)") {
                dir.clone()
            } else if key.ends_with("(workspace)") {
                dir.join("packages").join(identity(key).0)
            } else {
                continue;
            };
            rules.walk(key, children, start, &mut vec![]);
        }
    }
    let real: &[&str] = match line {
        "772" | "819" => &["node_modules/isexe"],
        "871" => &["node_modules/isexe", "node_modules/which"],
        "922" => &[
            "packages/bar/node_modules/isexe",
            "packages/bar/node_modules/which",
        ],
        _ => &[],
    };
    for rel in real {
        let path = dir.join(rel);
        assert_eq!(
            path,
            path.canonicalize().unwrap(),
            "bundled dependency should be a real directory"
        );
    }
    if line == "1269" {
        assert!(!dir.join("node_modules/custom-prettier").exists());
    }
}

#[test]
fn simple_dependency() {
    case("214");
}

#[test]
fn peer_dependency() {
    case("260");
}

#[test]
fn legacy_peer_deps() {
    case("313");
}

#[test]
fn workspaces() {
    case("481");
}

#[test]
fn linked_and_hoisted_versions() {
    case("557");
}

#[test]
fn peer_chain() {
    case("639");
}

#[test]
fn external_bundle() {
    case("729");
}

#[test]
fn internal_bundle() {
    case("772");
}

#[test]
fn nested_internal_bundle() {
    case("819");
}

#[test]
fn workspace_bundle() {
    case("871");
}

#[test]
fn conflicting_workspace_bundle() {
    case("922");
}

#[test]
fn add_dependency() {
    case("979");
}

#[test]
fn circular_dependencies() {
    case("1057");
}

#[test]
fn circular_peers() {
    case("1097");
}

#[test]
fn peer_on_parent() {
    case("1138");
}

#[test]
fn scoped_package() {
    case("1176");
}

#[test]
fn scoped_workspace() {
    case("1220");
}

#[test]
fn workspace_alias() {
    case("1269");
}

#[test]
fn virtual_packages() {
    case("1401");
}
fn fixture(line: &str, args: &[&str], check: impl FnOnce(&Path, &Registry)) {
    let fixtures: Value =
        serde_json::from_str(include_str!("fixtures/isolated-mode.json")).unwrap();
    let graph = &fixtures[line]["graph"];
    let registry = Registry::start(graph);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    prepare(&dir, graph);
    install(&dir, &registry, "linked", args);
    check(&dir, &registry);
}

fn store_has(root: &Path, name: &str) -> bool {
    let prefix = format!("{name}@");
    fs::read_dir(root.join("node_modules/.store"))
        .unwrap()
        .any(|f| {
            f.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(&prefix)
        })
}

#[test]
fn lock_strategy_parity() {
    fixture("453", &[], |dir, reg| {
        let other = tempfile::tempdir().unwrap();
        fs::copy(dir.join("package.json"), other.path().join("package.json")).unwrap();
        install(other.path(), reg, "hoisted", &[]);
        assert_eq!(
            fs::read_to_string(dir.join("package-lock.json")).unwrap(),
            fs::read_to_string(other.path().join("package-lock.json")).unwrap()
        );
    });
}
#[test]
fn skipped_optional() {
    fixture("682", &[], |dir, _| {
        assert!(!dir.join("node_modules/which").exists());
        assert!(!dir.join("node_modules/.bin/which").exists());
    });
}
#[test]
fn installed_optional() {
    fixture("705", &[], |dir, _| {
        assert!(dir.join("node_modules/which").exists());
        assert!(dir.join("node_modules/.bin/which").exists());
    });
}
#[test]
fn failed_optional_peer() {
    fixture("1327", &[], |dir, _| {
        if let Some(bar) = resolve(dir, dir, "bar") {
            assert!(resolve(dir, &bar, "which").is_none());
        }
    });
}
fn optional_meta(line: &str, expected: bool) {
    fixture(line, &[], |dir, _| {
        let bar = resolve(dir, &dir.join("packages/app"), "bar").unwrap();
        assert_eq!(resolve(dir, &bar, "which").is_some(), expected);
    });
}
#[test]
fn meta_peer_provided() {
    optional_meta("1349", true);
}
#[test]
fn meta_peer_absent() {
    optional_meta("1376", false);
}
#[test]
fn bins() {
    fixture("1568", &[], |dir, _| {
        assert!(dir.join("node_modules/.bin/which").exists());
        assert!(dir.join("packages/bar/node_modules/.bin/which").exists());
    });
}
#[test]
fn undeclared_workspaces() {
    fixture("2621", &[], |dir, _| {
        let ws = dir.join("node_modules/ws-a");
        assert!(ws.exists() && ws.is_symlink());
        assert!(!dir.join("node_modules/ws-b").exists());
        assert!(!dir.join("node_modules/ws-c").exists());
        assert!(dir.join("packages/ws-a/node_modules/ws-b").exists());
        assert!(!dir.join("packages/ws-c/node_modules/ws-b").exists());
    });
}
#[test]
fn omit_dev() {
    fixture("2713", &["--omit=dev"], |dir, _| {
        assert!(store_has(dir, "which"));
        assert!(store_has(dir, "isexe"));
        assert!(!store_has(dir, "eslint"));
    });
}
#[test]
fn omit_workspace_dev() {
    fixture("2755", &["--omit=dev"], |dir, _| {
        assert!(store_has(dir, "typescript"));
        assert!(store_has(dir, "which"));
        let nm = dir.join("node_modules");
        assert!(nm.join("which").exists());
        assert!(nm.join("mylib").exists());
        assert!(!nm.join("typescript").is_symlink());
        assert!(!nm.join("typescript").exists());
        assert!(!nm.join("devtool").is_symlink());
        assert!(!nm.join("devtool").exists());
        assert!(dir.join("packages/mylib/node_modules/typescript").exists());
    });
}
#[test]
fn omit_optional() {
    fixture("2814", &["--omit=optional"], |dir, _| {
        assert!(dir.join("node_modules/which").exists());
        assert!(!dir.join("node_modules/fsevents").exists());
        assert!(!dir.join("node_modules/fsevents").is_symlink());
    });
}
#[test]
fn omit_peer() {
    fixture("2851", &["--omit=peer"], |dir, _| {
        assert!(dir.join("node_modules/which").exists());
        assert!(!dir.join("node_modules/react").exists());
        assert!(!dir.join("node_modules/react").is_symlink());
    });
}
#[test]
fn legacy_workspace_peer_cycle() {
    let members:Vec<_>=(0..20).map(|i|json!({"name":format!("ws-{i}"),"version":"1.0.0","dependencies":{"abbrev":"1.0.0"},"peerDependencies":{(format!("ws-{}",(i+1)%20)):"*"}})).collect();
    let graph = json!({"root":{"name":"myroot","version":"1.0.0"},"registry":[{"name":"abbrev","version":"1.0.0"}],"workspaces":members});
    let registry = Registry::start(&graph);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    prepare(dir, &graph);
    for _ in 0..2 {
        install(dir, &registry, "linked", &["--legacy-peer-deps"]);
    }
    for i in 0..20 {
        assert!(
            dir.join(format!("packages/ws-{i}/node_modules/ws-{}", (i + 1) % 20))
                .is_symlink()
        );
    }
}
fn change(dir: &Path, f: impl FnOnce(&mut Value)) {
    let path = dir.join("package.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    f(&mut doc);
    fs::write(path, doc.to_string()).unwrap();
}
fn clear(dir: &Path) {
    change(dir, |v| {
        v.as_object_mut().unwrap().remove("dependencies");
    });
}
fn absent(path: &Path) {
    assert!(
        fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        "expected {} to be absent",
        path.display()
    );
}
fn update_store(line: &str, scope: &str) {
    fixture(line, &[], |dir, reg| {
        let entries = dir.join("node_modules/.store").join(scope);
        let contains = |prefix: &str| {
            fs::read_dir(&entries)
                .unwrap()
                .any(|e| e.unwrap().file_name().to_string_lossy().starts_with(prefix))
        };
        assert!(contains("which@1.0.0-"));
        change(dir, |v| {
            v["dependencies"][format!("{scope}which")] = json!("2.0.0")
        });
        install(dir, reg, "linked", &[]);
        assert!(contains("which@2.0.0-"));
        assert!(!contains("which@1.0.0-"));
    });
}
#[test]
fn orphan_after_update() {
    update_store("1902", "");
}
#[test]
fn orphan_after_scoped_update() {
    update_store("1944", "@scope/");
}
#[test]
fn orphan_empty_scope() {
    fixture("1988", &[], |dir, reg| {
        let scope = dir.join("node_modules/.store/@scope");
        assert!(scope.exists());
        clear(dir);
        install(dir, reg, "linked", &[]);
        absent(&scope);
    });
}
#[test]
fn orphan_store_remove() {
    fixture("2023", &[], |dir, reg| {
        let store = dir.join("node_modules/.store");
        assert!(fs::read_dir(&store).unwrap().next().is_some());
        clear(dir);
        install(dir, reg, "linked", &[]);
        if store.exists() {
            assert!(fs::read_dir(store).unwrap().next().is_none());
        }
        absent(&dir.join("node_modules/which"));
    });
}
fn workspace_orphan(line: &str) {
    fixture(line, &[], |dir, reg| {
        let member = dir.join("packages/a");
        let link = member.join("node_modules/abbrev");
        assert!(link.exists() && link.is_symlink());
        clear(&member);
        install(dir, reg, "linked", &[]);
        absent(&link);
    });
}
#[test]
fn orphan_workspace() {
    workspace_orphan("2064");
}
#[test]
fn orphan_declared_workspace() {
    workspace_orphan("2100");
}
#[test]
fn orphan_no_write() {
    fixture("2137", &[], |dir, reg| {
        let link = dir.join("node_modules/abbrev");
        assert!(link.is_symlink());
        clear(dir);
        for arg in ["--dry-run", "--package-lock-only"] {
            install(dir, reg, "linked", &[arg]);
            assert!(link.is_symlink());
        }
        install(dir, reg, "linked", &[]);
        absent(&link);
    });
}
#[test]
fn orphan_root_with_filter() {
    fixture("2248", &[], |dir, reg| {
        let link = dir.join("node_modules/which");
        assert!(link.is_symlink());
        clear(dir);
        install(
            dir,
            reg,
            "linked",
            &["--workspace=ws-a", "--include-workspace-root"],
        );
        absent(&link);
    });
}
#[test]
fn orphan_removed_workspace() {
    fixture("2333", &[], |dir, reg| {
        let a = dir.join("node_modules/a");
        let b = dir.join("node_modules/b");
        assert!(a.is_symlink() && b.is_symlink());
        change(dir, |pkg| {
            pkg["workspaces"] = json!(["packages/b"]);
            pkg["dependencies"] = json!({"b":"*"});
        });
        install(dir, reg, "linked", &[]);
        absent(&a);
        assert!(b.is_symlink());
    });
}
#[test]
fn orphan_scoped_sibling() {
    fixture("2415", &[], |dir, reg| {
        let a = dir.join("node_modules/@scope/a");
        let b = dir.join("node_modules/@scope/b");
        assert!(a.exists() && b.exists());
        change(dir, |pkg| {
            pkg["dependencies"]
                .as_object_mut()
                .unwrap()
                .remove("@scope/a");
        });
        install(dir, reg, "linked", &[]);
        absent(&a);
        assert!(b.exists());
    });
}
#[test]
fn changed_store_hash() {
    fixture("2451", &[], |dir, reg| {
        let link = dir.join("node_modules/which");
        assert!(link.is_symlink());
        let old = link.canonicalize().unwrap();
        change(dir, |pkg| pkg["dependencies"]["abbrev"] = json!("2.0.0"));
        install(dir, reg, "linked", &[]);
        assert!(link.exists());
        if link.canonicalize().unwrap() != old {
            absent(old.parent().unwrap().parent().unwrap());
        }
    });
}
fn link_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(from, to).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(from, to).unwrap();
}
#[test]
fn orphan_handmade_internal() {
    fixture("2296", &[], |dir, reg| {
        let target = dir.join("tools/local-tool");
        fs::create_dir_all(&target).unwrap();
        write_package(&target, &json!({"name":"local-tool","version":"0.0.0"}));
        let link = dir.join("node_modules/local-tool");
        link_dir(&Path::new("..").join("tools").join("local-tool"), &link);
        install(dir, reg, "linked", &[]);
        absent(&link);
        assert!(target.exists());
    });
}
#[test]
fn orphan_keep_external() {
    fixture("2374", &[], |dir, reg| {
        let external = tempfile::tempdir().unwrap();
        write_package(
            external.path(),
            &json!({"name":"external-pkg","version":"1.0.0"}),
        );
        let link = dir.join("node_modules/external-pkg");
        link_dir(external.path(), &link);
        clear(dir);
        install(dir, reg, "linked", &[]);
        absent(&dir.join("node_modules/abbrev"));
        assert!(link.is_symlink());
    });
}
#[test]
fn orphan_self_link() {
    fixture("2669", &[], |dir, reg| {
        let link = dir.join("packages/@scope/test/node_modules/@scope/test");
        absent(&link);
        assert!(
            dir.join("packages/@scope/a/node_modules/@scope/test")
                .is_symlink()
        );
        link_dir(&Path::new("..").join("..").join(".."), &link);
        assert!(link.is_symlink());
        install(dir, reg, "linked", &[]);
        absent(&link);
    });
}
#[test]
fn repair_wrong_link() {
    fixture("417", &[], |dir, reg| {
        let link = dir.join("node_modules/a");
        let version = || {
            serde_json::from_slice::<Value>(&fs::read(link.join("package.json")).unwrap()).unwrap()
                ["version"]
                .clone()
        };
        assert_eq!(version(), "1.0.0");
        let wrong = fs::read_dir(dir.join("node_modules/.store"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("a@2.0.0-")
            })
            .unwrap();
        #[cfg(unix)]
        fs::remove_file(&link).unwrap();
        #[cfg(windows)]
        fs::remove_dir(&link).unwrap();
        link_dir(&wrong.join("node_modules/a"), &link);
        assert_eq!(version(), "2.0.0");
        install(dir, reg, "linked", &[]);
        assert_eq!(version(), "1.0.0");
    });
}
#[test]
fn orphan_filtered_workspaces() {
    fixture("2180", &[], |dir, reg| {
        let a = dir.join("packages/ws-a");
        let b = dir.join("packages/ws-b");
        let c = dir.join("packages/ws-c");
        let stale = b.join("node_modules/stale-pkg");
        let target: PathBuf = [
            "..",
            "..",
            "..",
            "node_modules",
            ".store",
            "nonexistent",
            "node_modules",
            "stale-pkg",
        ]
        .iter()
        .collect();
        link_dir(&target, &stale);
        change(&a, |pkg| pkg["dependencies"] = json!({"which":"4.0.0"}));
        clear(&c);
        install(
            dir,
            reg,
            "linked",
            &["--workspace=ws-a", "--workspace=ws-c"],
        );
        absent(&a.join("node_modules/abbrev"));
        assert!(a.join("node_modules/which").is_symlink());
        absent(&c.join("node_modules/abbrev"));
        assert_eq!(fs::read_link(stale).unwrap(), target);
    });
}

// A retained external link must stay out of script and bin handling. A
// newly selected registry package still takes precedence at the same path.
#[test]
fn external_links_are_never_adopted() {
    fixture("2374", &[], |dir, reg| {
        let external = tempfile::tempdir().unwrap();
        write_package(
            external.path(),
            &json!({"name":"@scope/tool","version":"0.1.0","bin":{"unexpected-bin":"bin.js"}}),
        );
        let before = fs::read(external.path().join("package.json")).unwrap();
        let scoped = dir.join("node_modules/@scope/tool");
        link_dir(external.path(), &scoped);
        let stale = dir.join("node_modules/@scope/missing");
        link_dir(&external.path().join("missing"), &stale);
        let managed = dir.join("node_modules/abbrev");
        #[cfg(unix)]
        fs::remove_file(&managed).unwrap();
        #[cfg(windows)]
        fs::remove_dir(&managed).unwrap();
        link_dir(external.path(), &managed);
        install(dir, reg, "linked", &[]);
        assert!(managed.canonicalize().unwrap().starts_with(dir));
        assert_eq!(
            scoped.canonicalize().unwrap(),
            external.path().canonicalize().unwrap()
        );
        assert!(stale.is_symlink());
        absent(&dir.join("node_modules/.bin/unexpected-bin"));
        assert_eq!(
            fs::read(external.path().join("package.json")).unwrap(),
            before
        );
        assert!(!external.path().join("missing").exists());
        let hidden: Value =
            serde_json::from_slice(&fs::read(dir.join("node_modules/.package-lock.json")).unwrap())
                .unwrap();
        assert!(hidden["packages"].get("node_modules/@scope/tool").is_none());
    });
}
#[test]
fn remove_dependency() {
    fixture("1025", &[], |dir, reg| {
        let path = dir.join("node_modules/bar");
        assert!(path.exists());
        run(dir, reg, "linked", "uninstall", &["bar"]);
        absent(&path);
    });
}
#[test]
fn workspace_filter() {
    fixture("1512", &[], |dir, reg| {
        assert!(store_has(dir, "abbrev"));
        let b = dir.join("packages/ws-b/node_modules");
        fs::write(b.join("out-of-scope"), "unchanged").unwrap();
        install(dir, reg, "linked", &["--workspace=ws-a"]);
        assert!(store_has(dir, "abbrev"));
        assert!(
            b.join("out-of-scope").exists(),
            "unselected workspace was rewritten"
        );
        for name in ["ws-a", "ws-b"] {
            let link = dir.join("packages").join(name).join("node_modules/abbrev");
            assert!(fs::read_link(link).unwrap().iter().any(|c| c == ".store"));
        }
    });
}
fn second_install(line: &str, dependency: &str, workspace: Option<&str>) {
    fixture(line, &[], |dir, reg| {
        let link = dir.join("node_modules").join(dependency);
        if workspace.is_none() {
            assert!(link.is_symlink());
        }
        let lock = dir.join("node_modules/.package-lock.json");
        let mut before: Value = serde_json::from_slice(&fs::read(&lock).unwrap()).unwrap();
        assert!(!before["packages"].as_object().unwrap().is_empty());
        let stdout = run(dir, reg, "linked", "install", &["--json"]);
        let report: Value = serde_json::from_slice(&stdout).unwrap();
        for field in ["added", "removed", "changed"] {
            assert_eq!(report[field], 0, "{report}");
        }
        let after: Value = serde_json::from_slice(&fs::read(&lock).unwrap()).unwrap();
        // npm's second linked install refreshes hidden entries from installed
        // metadata, which no longer includes the registry tarball SRI.
        for (location, entry) in before["packages"].as_object_mut().unwrap() {
            if location.starts_with("node_modules/.store/") {
                entry.as_object_mut().unwrap().remove("integrity");
            }
        }
        assert_eq!(before["packages"], after["packages"]);
        if let Some(name) = workspace {
            assert!(resolve(dir, &dir.join("packages").join(name), dependency).is_some());
        } else {
            assert!(link.is_symlink());
        }
        if line != "1865" {
            assert!(resolve(dir, dir, dependency).is_some());
        }
    });
}
#[test]
fn repeat_simple() {
    second_install("1791", "which", None);
}
#[test]
fn repeat_workspace() {
    second_install("1832", "abbrev", Some("mypkg"));
}
#[test]
fn repeat_diamond() {
    second_install("1865", "abbrev", Some("workspace-y"));
}
#[test]
fn postinstall() {
    fixture(
        "1454",
        &["--ignore-scripts=false", "--dangerously-allow-all-scripts"],
        |dir, _| {
            assert!(dir.join("node_modules/which/postInstallRanWhich").exists());
            assert!(dir.join("packages/bar/postInstallRanBar").exists());
        },
    );
}
#[test]
fn once() {
    fixture("1482", &["--ignore-scripts=false"], |dir, _| {
        assert_eq!(
            fs::read_to_string(dir.join("node_modules/which/postinstall-count")).unwrap(),
            "1"
        );
    });
}
fn local_dependency(line: &str, name: &str, workspace: bool) {
    let fixtures: Value =
        serde_json::from_str(include_str!("fixtures/isolated-mode.json")).unwrap();
    let graph = &fixtures[line]["graph"];
    let registry = Registry::start(graph);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    prepare(&dir, graph);
    let target = dir.join(name);
    write_package(&target, &json!({"name":name,"version":"1.0.0"}));
    install(&dir, &registry, "linked", &["--allow-directory=all"]);
    let issuer = if workspace {
        dir.join("packages/ws-a")
    } else {
        dir.clone()
    };
    let link = issuer.join("node_modules").join(name);
    assert!(link.is_symlink());
    assert_eq!(link.canonicalize().unwrap(), target);
    assert_eq!(resolve(&dir, &issuer, name), Some(target));
    if dir.join("node_modules/.store").exists() {
        assert!(!store_has(&dir, name));
    }
}
#[test]
fn project_directory() {
    local_dependency("1602", "project2", false);
}
#[test]
fn workspace_directory() {
    local_dependency("1696", "local-dep", true);
}
