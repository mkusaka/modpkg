"""Opt-in real-project checks with npm 12.2.3 and a native mod executable.

    python3 tools/locked-project-checks.py target/debug/mod /path/to/npm/bin/npm-cli.js --allow-downloads
    python3 tools/locked-project-checks.py target/debug/mod /path/to/npm/bin/npm-cli.js \
        --archives /pinned/archives --seed-cache /public/fixture/cache --project navigation

Without --allow-downloads, archives and locked tarballs must already be available.
With it, only the seed stage may download pinned project archives and public
npm dependencies. Measured installs are offline and do not run install hooks.
These pinned projects use Node 24. The authored tests/build run only in
disposable project directories. This is not a general-purpose script runner.
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import stat
import subprocess
import tempfile
from urllib.parse import urlsplit

TREE = runpy.run_path(str(Path(__file__).with_name('tree-parity.py')))
PROJECT_FILES = runpy.run_path(str(Path(__file__).with_name('project-parity.py')))['project_files']
PINS = {
    'navigation': ('11ty/eleventy-navigation', 'c0f067b69d7b3c869aa68533a668780ebddeaf88', 25),
    'rss': ('11ty/eleventy-plugin-rss', '0501c47ca805fd6646892142159e474e78d00889', 44),
    'highlight': ('11ty/eleventy-plugin-syntaxhighlight', 'c085f7c387158a8aa138d26d198ec59a2c5c5d1f', 53),
    'azure': ('Azure/cli', '9426457e542f7a383d50b7a964b4a29a283b7259', 0),
    'octokit': ('octokit/auth-token.js', '7265e62635a91994d35e5be6897dd94bf935a81b', 16),
}
# Pin the bytes as well as the Git archive comment before running project code.
ARCHIVE_SHA256 = {
    'navigation': 'bb639e959bd1b3f4aa5dd89b9745570c20259f8d05280c79b5a9c8e74c7b11f6',
    'rss': 'b5bb81319c4709fe6ada44fbe00a17b729c3b0beb1755781e29c85e1f74fdeaa',
    'highlight': '64af0a940a0732e1b28ce1d15c2263440fe270a6073fcb0d7517c1a6542bd67e',
    'azure': 'ab948992951046134768260e552fa0dadff60d60bc3f1b35e114ca0ba6cefba0',
    'octokit': 'c32947e37dbafc62c803ddc8a1d7e15e70019bb4eb3e5971dcbb46f97860e619',
}
CI = ['ci', '--ignore-scripts', '--no-audit', '--no-fund']


def digest(path):
    with path.open('rb') as source:
        return hashlib.file_digest(source, 'sha256').hexdigest()


def environment(home, cache, online=False):
    home.mkdir()
    keep = {'PATH', 'SYSTEMROOT', 'WINDIR', 'COMSPEC', 'PATHEXT', 'TEMP', 'TMP'}
    if online:
        keep |= {'HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY', 'NO_PROXY', 'SSL_CERT_FILE', 'NODE_EXTRA_CA_CERTS'}
    env = {key: value for key, value in os.environ.items() if key.upper() in keep}
    env.update({'HOME': str(home), 'USERPROFILE': str(home), 'LC_ALL': 'C', 'TZ': 'UTC', 'CI': 'true',
                'NO_COLOR': '1', 'GIT_TERMINAL_PROMPT': '0', 'npm_config_registry': 'https://registry.npmjs.org/',
                'npm_config_cache': str(cache), 'npm_config_offline': 'false' if online else 'true',
                'npm_config_userconfig': str(home / 'user.npmrc'), 'npm_config_globalconfig': str(home / 'global.npmrc'),
                'npm_config_audit': 'false', 'npm_config_fund': 'false', 'npm_config_update_notifier': 'false',
                'npm_config_fetch_retries': '1', 'npm_config_fetch_timeout': '20000'})
    return env


def run(command, project, env):
    result = subprocess.run(command, cwd=project, env=env, capture_output=True, timeout=180)
    if result.returncode:
        raise RuntimeError(f'{command} exited {result.returncode}: {(result.stderr or result.stdout)[-2000:]!r}')
    return result.stdout.decode() + result.stderr.decode()


def copy_pinned_tarballs(source, destination, lock):
    """Copy only the public cache keys/content named in the pinned lock, not a user's entire store."""
    for key, item in lock['packages'].items():
        if not key:
            continue
        resolved = item['resolved']
        url = urlsplit(resolved)
        if url.scheme != 'https' or url.netloc != 'registry.npmjs.org' or url.query or url.fragment:
            raise ValueError(f'Expected a public npm tarball: {key}')
        algorithm, encoded = item['integrity'].split('-', 1)
        if algorithm not in {'sha512', 'sha256', 'sha1'}:
            raise ValueError(f'Unexpected integrity algorithm: {key}')
        content = base64.b64decode(encoded, validate=True).hex()
        bucket = hashlib.sha256(('make-fetch-happen:request-cache:' + resolved).encode()).hexdigest()
        if source is None:
            continue
        for parent, value in [('index-v5', bucket), ('content-v2/' + algorithm, content)]:
            rel = Path('_cacache', parent, value[:2], value[2:4], value[4:])
            if (source / rel).is_file():
                target = destination / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(source / rel, target)


def test_titles(output, expected):
    for key in ('tests', 'pass', 'fail', 'skipped', 'cancelled', 'todo'):
        counts = re.findall(r'(?m)^(?:#|ℹ) ' + key + r' (\d+)\s*$', output)
        if counts != [str(expected if key in ('tests', 'pass') else 0)]:
            raise ValueError(f'Unexpected Node test counts for {key}: {counts}')
    titles = re.findall(r'(?m)^✔ (.+?) \([\d.]+ms\)\s*$', output)
    if not titles:
        titles = re.findall(r'(?m)^ok \d+ - (.+)$', output)
    if len(titles) != expected:
        raise ValueError(f'Expected {expected} individual test names, got {len(titles)}')
    return sorted(titles)


def octokit_checks(project, command, env, scratch, client, manifest):
    if os.name != 'posix':
        raise ValueError('Octokit nested npm selection requires a POSIX host')
    scripts = manifest['scripts']
    if [scripts[k] for k in ('build', 'pretest', 'test')] != [
        'node scripts/build.mjs && tsc -p tsconfig.json', 'npm run -s lint', 'vitest run --coverage',
    ]:
        raise ValueError('Unexpected Octokit scripts')
    # The project invokes npm in pretest. Make its nested command use the
    # matching client rather than silently using a global npm in both arms.
    binary_dir = scratch / (client + '-bin')
    binary_dir.mkdir()
    (binary_dir / 'npm').symlink_to(command[-1])
    env['PATH'] = str(binary_dir) + os.pathsep + env['PATH']
    run(command + ['run', 'build'], project, env)
    outputs = PROJECT_FILES(project / 'pkg')
    files = {p for p, (mode, _) in outputs.items() if stat.S_ISREG(int(mode, 8))}
    if files != {
        'LICENSE', 'README.md', 'package.json', 'dist-bundle/index.js', 'dist-bundle/index.js.map',
        'dist-src/auth.js', 'dist-src/hook.js', 'dist-src/index.js', 'dist-src/is-jwt.js',
        'dist-src/with-authorization-prefix.js', 'dist-types/auth.d.ts', 'dist-types/hook.d.ts',
        'dist-types/index.d.ts', 'dist-types/is-jwt.d.ts', 'dist-types/types.d.ts',
        'dist-types/with-authorization-prefix.d.ts',
    }:
        raise ValueError(f'Unexpected Octokit package files: {files}')
    report = re.sub(r'\x1b\[[\d;]*m', '', run(command + ['test'], project, env))
    per_file = sorted((path, int(n)) for path, n in re.findall(r'✓ (test/[^ ]+) \((\d+) tests\)', report))
    if (per_file != [('test/index.test.ts', 14), ('test/is-jwt-token.test.ts', 2)]
            or not re.search(r'\bTests\s+16 passed\s*\(16\)', report)
            or not re.search(r'Test Files\s+2 passed\s*\(2\)', report)
            or 'Coverage enabled with v8' not in report
            or 'All matched files use Prettier code style!' not in report):
        raise ValueError(f'Unexpected Vitest or pretest result: {report[-2000:]}')
    return outputs, dict(per_file)


def check(name, paths, archive_dir, seed_cache, online, scratch):
    repo, pin, count = PINS[name]
    src = scratch / 'source'
    src.mkdir(parents=True)
    archive = archive_dir / (repo.replace('/', '_') + '.tgz')
    if not online and not archive.is_file():
        raise FileNotFoundError(f'Offline archive missing: {archive}')
    if archive.exists() and digest(archive) != ARCHIVE_SHA256[name]:
        raise ValueError(f'Archive bytes do not match the pinned {repo} release')
    TREE['extract_project'](repo, pin, archive, src)  # Includes the Git PAX revision check.
    archive_digest = digest(archive)
    if archive_digest != ARCHIVE_SHA256[name]:
        raise ValueError(f'Archive bytes do not match the pinned {repo} release')
    root, = (p for p in src.iterdir() if p.is_dir())
    manifest = json.loads((root / 'package.json').read_bytes())
    lock = json.loads((root / 'package-lock.json').read_bytes())
    seed = scratch / 'seed'
    seed.mkdir()
    copy_pinned_tarballs(seed_cache, seed, lock)
    npm, native = paths
    pristine = PROJECT_FILES(root)
    if online:
        run(npm + CI, root, environment(scratch / 'seed-home', seed, online=True))
        if PROJECT_FILES(root) != pristine:
            raise ValueError('Seed installation changed project source')
    out = root / {'azure': 'dist', 'octokit': 'pkg'}.get(name, 'sample/_site')
    expected_dist = PROJECT_FILES(out) if name == 'azure' else None
    reference = None
    rows = []
    for client, command in [('npm', npm), ('mod', native)]:
        # Keep the physical source files: RSS dates undated posts using file creation times.
        for generated in [root / 'node_modules', out, *([root / 'coverage'] if name == 'octokit' else [])]:
            if generated.exists():
                shutil.rmtree(generated)
        cache = scratch / (client + '-cache')
        shutil.copytree(seed, cache)
        env = environment(scratch / (client + '-home'), cache)
        run(command + [*CI, '--offline'], root, env)
        installed = TREE['snapshot'](root)
        titles, outputs, per_file = [], {}, {}
        if name in ('navigation', 'rss', 'highlight'):
            expected = 'node --test test/*Test.js' if name == 'highlight' else 'node --test'
            if manifest['scripts']['test'] != expected:
                raise ValueError('Unexpected test script')
            titles = test_titles(run(command + ['test'], root, env), count)
        if name == 'rss':
            # The authored sample invokes unversioned npx. Do not resolve its
            # latest tag; exercise the exact locked root renderer, separately.
            tool = root / 'node_modules/@11ty/eleventy'
            info = json.loads((tool / 'package.json').read_bytes())
            if info['version'] != lock['packages']['node_modules/@11ty/eleventy']['version'] or info['version'] != '3.1.8':
                raise ValueError('Expected the locked Eleventy 3.1.8 renderer')
            run(['node', str(tool / info['bin']['eleventy']), '--config=config-sample.js', '--pathprefix=pathprefix'],
                root / 'sample', env)
            outputs = PROJECT_FILES(out)
            regular = {key for key, (mode, _) in outputs.items() if stat.S_ISREG(int(mode, 8))}
            if regular != {'atom.xml', 'feed.json', 'rss.xml', 'post/index.html'}:
                raise ValueError(f'Unexpected site files: {regular}')
        elif name == 'azure':
            if manifest['scripts']['build'] != 'ncc build -C -m src/entrypoint.ts':
                raise ValueError('Unexpected build script')
            run(command + ['run', 'build'], root, env)
            outputs = PROJECT_FILES(out)
            if not outputs or outputs != expected_dist or 'index.js' not in outputs:
                raise ValueError('Fresh ncc output differs from the source release')
        elif name == 'octokit':
            outputs, per_file = octokit_checks(root, command, env, scratch, client, manifest)
            if (root / 'coverage').exists():
                shutil.rmtree(root / 'coverage')
        if name in ('rss', 'octokit'):
            shutil.rmtree(out)
        if PROJECT_FILES(root) != pristine:
            raise ValueError(f'{client} changed project files')
        outcome = (installed, titles, per_file, outputs)
        if reference is None:
            reference = outcome
        elif outcome != reference:
            raise ValueError(f'Native install, test names or generated output differs: {repo}')
        rows.append({'client': client, 'entries': len(installed), 'tree_sha256': TREE['tree_digest'](installed),
                     'public_lock_sha256': installed['package-lock.json'][1],
                     'hidden_lock_sha256': installed[TREE['HIDDEN']][1], 'passed_tests': len(titles) + sum(per_file.values()),
                     'test_titles_sha256': hashlib.sha256(json.dumps(titles).encode()).hexdigest() if titles else None,
                     'test_files': per_file,
                     'output_files': {p: value for p, (mode, value) in outputs.items() if stat.S_ISREG(int(mode, 8))}})
        shutil.rmtree(cache)
    return {'project': repo, 'revision': pin, 'archive_sha256': archive_digest, 'rows': rows,
            'execution': {'navigation': 'authored test; no build script',
                          'highlight': 'authored test; no build script',
                          'rss': 'authored test; locked local sample renderer, not the unversioned npx script',
                          'azure': 'authored build; placeholder test not counted',
                          'octokit': 'authored build, same-client Prettier pretest and Vitest coverage tests'}[name]}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('mod', type=Path)
    p.add_argument('npm_cli', type=Path)
    p.add_argument('--archives', type=Path, help='pinned project archive directory')
    p.add_argument('--seed-cache', type=Path, help='read-only public npm cache (parent of _cacache)')
    p.add_argument('--allow-downloads', action='store_true', help='allow source and dependency downloads during seeding only')
    p.add_argument('--project', action='append', choices=tuple(PINS), help='repeat to select projects; default: all projects')
    args = p.parse_args()
    npm = ['node', str(TREE['pinned_npm'](args.npm_cli))]
    native = args.mod.resolve(strict=True)
    with tempfile.TemporaryDirectory() as temp:
        scratch = Path(temp)
        archives = args.archives.resolve() if args.archives else scratch / 'archives'
        if args.allow_downloads:
            archives.mkdir(parents=True, exist_ok=True)
        for name in dict.fromkeys(args.project or PINS):
            result = check(name, (npm, [str(native)]), archives, args.seed_cache, args.allow_downloads, scratch / name)
            print(json.dumps({'node': subprocess.check_output(['node', '--version'], text=True).strip(),
                              'npm': '12.2.3', 'mod_sha256': digest(native), **result}), flush=True)


if __name__ == '__main__':
    main()
