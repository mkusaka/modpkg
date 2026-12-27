"""Compare npm and mod public packument freshness on an isolated loopback registry.

Run with Python 3.12+, a local mod binary and the README's npm 12.2.3 oracle.
Each changed representation exposes the request count as the patch version. The third call
forces a refresh. Each sample runs in a new process sharing only its own cache.
"""
import argparse
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading

FRESH = [1, 1, 2, 2]
STALE = [1, 2, 3, 4]
CASES = [
    ({}, STALE),
    ({"Cache-Control": "public, max-age=300"}, FRESH),
    ({"Cache-Control": "max-age=0"}, STALE),
    ({"Cache-Control": "max-age=300, no-cache"}, STALE),
    ({"Cache-Control": "no-store"}, STALE),
    ({"Cache-Control": "max-age=300", "Vary": "Accept-Encoding"}, FRESH),
    ({"Cache-Control": "max-age=300", "Vary": "*"}, STALE),
]


class Registry(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path != "/fixture" or "authorization" in self.headers:
            self.send_error(400)
            return
        self.server.requests += 1
        validator = self.headers.get("If-None-Match")
        if self.server.revalidate:
            current = '"first"' if self.server.requests <= 2 else '"second"'
            self.server.validators.append(validator)
            if validator == current:
                self.send_response(304)
                self.send_header("ETag", current)
                self.send_header("Cache-Control", "max-age=0")
                self.end_headers()
                return
            self.server.policy = {"ETag": current, "Cache-Control": "max-age=0"}
        version = f"1.0.{self.server.requests}"
        digest = base64.b64encode(hashlib.sha512(b"fixture").digest()).decode()
        dist = {"integrity": "sha512-" + digest,
                "tarball": f"http://127.0.0.1:{self.server.server_port}/fixture/-/fixture-{version}.tgz"}
        data = json.dumps({
            "name": "fixture", "dist-tags": {"latest": version},
            "versions": {version: {"name": "fixture", "version": version, "dist": dist}},
        }).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        for key, value in self.server.policy.items():
            self.send_header(key, value)
        self.end_headers()
        self.wfile.write(data)


def trial(server, command, policy, expected, mode, *, revalidate=False):
    server.revalidate = revalidate
    server.validators = []
    server.requests = 0
    server.policy = policy
    registry = f"http://127.0.0.1:{server.server_port}/"
    with tempfile.TemporaryDirectory(prefix="mod-metadata-") as temp:
        home = Path(temp)
        env = {
            "HOME": temp, "PATH": os.environ["PATH"], "PREFIX": temp, "TMPDIR": temp,
            "NPM_CONFIG_USERCONFIG": str(home / "user.npmrc"),
            "NPM_CONFIG_GLOBALCONFIG": str(home / "global.npmrc"),
            "NPM_CONFIG_CACHE": str(home / "cache"), "NPM_CONFIG_REGISTRY": registry,
            "NPM_CONFIG_FETCH_RETRIES": "0", "NPM_CONFIG_UPDATE_NOTIFIER": "false",
        }
        (home / "package.json").write_text(json.dumps({
            "name": "fixture-root", "version": "1.0.0", "dependencies": {"fixture": "*"},
        }))
        lock = home / "package-lock.json"
        samples = []
        for index, count in enumerate(expected):
            lock.unlink(missing_ok=True)
            if mode == "view":
                args = [*command, "view", "fixture", "version", "--json"]
            else:
                args = [*command, "install", "--package-lock-only", "--ignore-scripts",
                        "--no-fund", "--no-audit"]
            if index == 2:
                args.append("--prefer-online")
            result = subprocess.run(args, cwd=temp, env=env, capture_output=True,
                                    text=True, timeout=15)
            if result.returncode:
                raise AssertionError((args, result.stderr))
            if mode == "view":
                version = json.loads(result.stdout)
            else:
                version = [json.loads(lock.read_text())["packages"]["node_modules/fixture"]["version"]]
            generation = [1, 1, 3, 3][index] if revalidate else count
            if version != [f"1.0.{generation}"] or server.requests != count:
                raise AssertionError((command, policy, index, version, server.requests, count))
            samples.append(version)
    if revalidate and server.validators != [None, '"first"', '"first"', '"second"']:
        raise AssertionError((command, server.validators))
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mod", type=Path)
    parser.add_argument("oracle", type=Path)
    args = parser.parse_args()
    npm = ["node", args.oracle.resolve(strict=True)]
    mod = [args.mod.resolve(strict=True)]
    with ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            cases = [("install", policy, expected) for policy, expected in CASES]
            # npm view forces preferOnline, even with fresh metadata.
            cases.append(("view", {"Cache-Control": "max-age=300"}, STALE))
            for mode, policy, expected in cases:
                reference = trial(server, npm, policy, expected, mode)
                actual = trial(server, mod, policy, expected, mode)
                if actual != reference:
                    raise AssertionError((policy, reference, actual))
                print(json.dumps({"command": mode, "headers": policy, "requests": expected,
                                  "versions": actual}), flush=True)
            for mode in ("install", "view"):
                for command in (npm, mod):
                    samples = trial(server, command, {}, STALE, mode, revalidate=True)
                print(json.dumps({"command": mode, "validators": server.validators,
                                  "versions": samples}), flush=True)
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    main()
