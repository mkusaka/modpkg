//! The host only imports the explicitly approved project module and invokes
//! its JavaScript function. Validation, overlay, cache and provenance stay in Rust.
use super::{Error, Source};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};

const HOST: &str = r#"
const {pathToFileURL} = require('node:url')
const {createInterface} = require('node:readline')
const send = v => process.stdout.write(JSON.stringify(v) + '\n')
async function start() {
  const path = require('node:path').resolve(process.argv[1])
  const mod = path.endsWith('.mjs') ? await import(pathToFileURL(path)) : require(path)
  const transform = mod?.transformManifest ?? mod?.default?.transformManifest
  if (typeof transform !== 'function') return send({error:'shape'})
  const lines = createInterface({input:process.stdin, terminal:false})
  const context = {root: process.cwd(), extensionPoint:'transformManifest', log:()=>{}}
  lines.on('line', line => {
    try {
      const output = transform(JSON.parse(line), {...context})
      if (typeof output?.then === 'function') {
        Promise.resolve(output).catch(()=>{})
        return send({error:'promise'})
      }
      send({output})
    } catch { send({error:'throw'}) }
  })
  send({ready:true})
}
start().catch(()=>send({error:'load'}))
"#;

pub(super) struct Worker {
    child: Child,
    input: Sender<Vec<u8>>,
    output: Receiver<Value>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn failed() -> Error {
    Error::new("ENPMEXTENSIONLOAD", "extension host failed or timed out")
}

impl Worker {
    pub(super) fn start(node: &Path, root: &Path, source: &Source) -> Result<Self, Error> {
        let mut command = Command::new(node);
        command
            .current_dir(root)
            .env_clear()
            .args(["--input-type=commonjs", "--eval", HOST, "--"])
            .arg(source.path.strip_prefix(root).map_err(|_| failed())?)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        if let Some(win) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", win);
        }
        let mut child = command.spawn().map_err(|_| failed())?;
        let mut writer = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let (send, input) = mpsc::channel::<Vec<u8>>();
        let (output, receive) = mpsc::channel();
        let mut worker = Self {
            child,
            input: send,
            output: receive,
        };
        // A single outstanding request bounds queued data. Include both
        // writing and reading in the timeout if the JS code stops responding.
        std::thread::Builder::new()
            .spawn(move || loop {
                let mut bytes = Vec::new();
                if reader
                    .by_ref()
                    .take(16 * 1024 * 1024)
                    .read_until(b'\n', &mut bytes)
                    .is_err()
                    || !bytes.ends_with(b"\n")
                {
                    break;
                }
                let Ok(response) = serde_json::from_slice(&bytes) else {
                    break;
                };
                if output.send(response).is_err() {
                    break;
                }
                let Ok(request) = input.recv() else { break };
                if writer.write_all(&request).is_err() {
                    break;
                }
            })
            .map_err(|_| failed())?;
        let initial = worker.receive(None)?;
        if initial["ready"] != true {
            return Err(failed());
        }
        Ok(worker)
    }

    fn receive(&mut self, pkg: Option<&Value>) -> Result<Value, Error> {
        let Ok(v) = self.output.recv_timeout(Duration::from_secs(20)) else {
            let _ = self.child.kill();
            return Err(failed());
        };
        let id = || pkg.map(super::package_id).unwrap_or_default();
        match v["error"].as_str() {
            Some("shape") => Err(Error::new(
                "ENPMEXTENSIONSHAPE",
                ".npm-extension must export a transformManifest function",
            )),
            Some("throw") => Err(Error::new(
                "ENPMEXTENSIONTHROW",
                // Preserve the host's redaction of arbitrary exception text.
                format!(
                    ".npm-extension transformManifest threw while processing {}",
                    id()
                ),
            )),
            Some("promise") => Err(Error::new(
                "ENPMEXTENSIONRETURN",
                format!(
                    ".npm-extension transformManifest must return a manifest synchronously, \
                     not a promise, for {}",
                    id()
                ),
            )),
            Some(_) => Err(failed()),
            None => Ok(v),
        }
    }

    pub(super) fn transform(&mut self, pkg: &Value) -> Result<Value, Error> {
        let mut bytes = serde_json::to_vec(pkg).map_err(|_| failed())?;
        bytes.push(b'\n');
        self.input.send(bytes).map_err(|_| failed())?;
        Ok(self.receive(Some(pkg))?["output"].take())
    }
}
