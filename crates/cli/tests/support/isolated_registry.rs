//! Disposable loopback registry based on npm/cli isolated-nock.js.
use modpkg_libnpmpack::{Options, Package};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    thread,
    time::Duration,
};

pub fn write_package(dir: &Path, pkg: &Value) {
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
pub struct Registry {
    pub url: String,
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
    pub fn start(graph: &Value, synthetic_bins: bool) -> Self {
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
            if synthetic_bins {
                pkg["bin"] = json!("./bin.js");
            }
            // Simulate an abbreviated packument. The verified archive
            // still carries the original lifecycle declarations.
            if graph["omitScriptMetadata"]
                .as_array()
                .is_some_and(|names| names.iter().any(|item| item == &name))
            {
                let metadata = pkg.as_object_mut().unwrap();
                metadata.remove("scripts");
                metadata.remove("hasInstallScript");
            }
            if !graph["missingTarballs"]
                .as_array()
                .is_some_and(|missing| missing.iter().any(|item| item == &name))
            {
                routes.insert(path, archive.data);
            }
            let doc = packuments.entry(format!("/{name}")).or_insert_with(
                || json!({"name":name,"dist-tags":{"latest":version},"versions":{}}),
            );
            if let Some(tags) = graph["distTags"][&name].as_object() {
                for (key, value) in tags {
                    doc["dist-tags"][key] = value.clone();
                }
            }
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
