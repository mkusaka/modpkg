"""Compare packed file choices and tar modes with npm 12.2.3, offline.

    python3 tools/pack-files-parity.py target/debug/mod /path/to/npm-cli.js
    python3 tools/pack-files-parity.py target/debug/mod /path/to/npm-cli.js --suite files

Both commands disable lifecycle scripts and write outside the package. Mode
fixtures require a POSIX filesystem; files-only comparisons do not use chmod.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile


def cases(suite):
    paths = ['cli.js', 'bin/tool.js', 'bin/ready.js', 'src/a.js', 'docs/a.md', 'LICENSE', 'README.md']
    if suite in ('modes', 'all'):
        if os.name != 'posix':
            raise ValueError('The modes suite requires POSIX; run --suite files on this host')
        for name, manifest, executable in [
            ('default', {}, []),
            ('root-string', {'bin': './cli.js'}, []),
            ('nested-string', {'bin': 'bin/tool.js'}, []),
            ('nested-object', {'bin': {'tool': 'bin/tool.js'}}, []),
            ('nested-array', {'bin': ['bin/tool.js', 'src/a.js']}, []),
            ('already-executable', {'bin': {'tool': 'bin/ready.js'}}, ['bin/ready.js']),
            ('mixed', {'bin': {'root': 'cli.js', 'tool': 'bin/tool.js', 'ready': 'bin/ready.js'}},
             ['bin/ready.js']),
            ('directory', {'directories': {'bin': 'bin'}, 'files': []}, []),
            ('main-files', {'main': 'src/a.js', 'bin': {'tool': 'bin/tool.js'}, 'files': ['docs/*.md']}, []),
            ('brace', {'files': ['{docs,src}/**/*.{md,js}']}, []),
        ]:
            yield name, manifest, paths, executable, None
    if suite in ('files', 'all'):
        primary = ['a.js', 'b.js', 'c.js', '.a.js', '.c.js', 'a.ts', 'b.tx', 'a/index', 'b/index']
        extra = ['prefix.js', 'prefix-a.js', 'prefix-b.js', 'prefix-c.js', '.js', 'a.js', 'b.js',
                 'plain.js', 'alternate-plain.js', 'other-plain.js']
        for name, rules, available, selected in [
            ('alternation', ['src/@(a|b).js'], primary, ['a.js', 'b.js']),
            ('explicit-dot', ['src/@(.a|b).js'], primary, ['.a.js', 'b.js']),
            ('extension', ['src/*.@(js|ts)'], primary, ['.a.js', '.c.js', 'a.js', 'a.ts', 'b.js', 'c.js']),
            ('exclude', ['src/@(a|b).js', '!src/b.js'], primary, ['a.js']),
            ('directory-group', ['src/@(a|b)'], primary, ['a/index', 'b/index']),
            ('brace-control', ['src/{a,b}.js'], primary, ['a.js', 'b.js']),
            ('optional', ['src/prefix?(-a|-b).js'], extra, ['prefix.js', 'prefix-a.js', 'prefix-b.js']),
            ('empty-alternative', ['src/@(a|).js'], extra, ['.js', 'a.js']),
            ('empty-brace', ['src/{,alternate-}plain.js'], extra, ['alternate-plain.js', 'plain.js']),
        ]:
            yield (name, {'files': rules}, ['src/' + p for p in available], None,
                   sorted(['package/package.json', *('package/src/' + p for p in selected)]))


def archive(command, source, dest, env):
    dest.mkdir()
    result = subprocess.run([*command, 'pack', '--json', '--ignore-scripts', '--offline',
                             '--pack-destination', str(dest)], cwd=source, env=env,
                            capture_output=True, timeout=30)
    if result.returncode:
        raise RuntimeError(f'{source.name}: {command[0]} returned {result.returncode}: {result.stderr!r}')
    paths = list(dest.glob('*.tgz'))
    if len(paths) != 1:
        raise ValueError(f'{source.name}: expected one archive, saw {len(paths)}')
    with tarfile.open(paths[0]) as tar:
        members = [(item.name, item.mode) for item in tar]
    return {'stdout': result.stdout, 'stderr': result.stderr,
            'archive': paths[0].read_bytes(), 'members': members}


def verify(package, oracle, suite, temp):
    failures, total = [], 0
    for name, manifest, files, executable, expected in cases(suite):
        total += 1
        root = temp / name
        root.mkdir()
        source = root / 'package'
        source.mkdir()
        for file in files:
            path = source / file
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(f'fixture {file}\n'.encode())
            if executable is not None:
                path.chmod(0o755 if file in executable else 0o644)
        (source / 'package.json').write_bytes((json.dumps(
            {'name': 'pkg-' + name, 'version': '1.0.0', **manifest}, indent=2) + '\n').encode())
        rows = []
        for label, command in [('npm', oracle), ('mod', [package])]:
            home = root / (label + '-home')
            home.mkdir()
            env = {k: v for k, v in os.environ.items()
                   if k.upper() in {'PATH', 'SYSTEMROOT', 'COMSPEC', 'PATHEXT', 'TEMP', 'TMP', 'WINDIR'}}
            env.update({'HOME': str(home), 'USERPROFILE': str(home), 'LC_ALL': 'C', 'NO_COLOR': '1',
                        'npm_config_cache': str(home / 'cache'), 'npm_config_userconfig': str(home / 'user.npmrc'),
                        'npm_config_globalconfig': str(home / 'global.npmrc'), 'npm_config_update_notifier': 'false'})
            rows.append(archive(command, source, root / (label + '-out'), env))
        ref, native = rows
        if expected is not None and sorted(k for k, _ in ref['members']) != expected:
            raise ValueError(f'{name}: pinned npm returned unexpected members: {ref["members"]!r}')
        diff = [key for key in ref if ref[key] != native[key]]
        if diff:
            failures.append(name)
            print(f'{name}: mismatch {", ".join(diff)}; npm/mod SHA256: ' +
                  ' / '.join(hashlib.sha256(row['archive']).hexdigest() for row in rows))
        else:
            print(f'{name}: match')
    print(f'{total - len(failures)}/{total} matched')
    return not failures


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('mod', type=Path)
    parser.add_argument('npm_cli', type=Path)
    parser.add_argument('--suite', choices=('modes', 'files', 'all'), default='all')
    args = parser.parse_args()
    node = shutil.which('node')
    if not node:
        raise SystemExit('Node is required for the npm oracle')
    oracle = [node, str(args.npm_cli.resolve())]
    if subprocess.check_output([*oracle, '--version'], timeout=10, text=True).strip() != '12.2.3':
        raise SystemExit('Expected npm 12.2.3')
    with tempfile.TemporaryDirectory() as temp:
        raise SystemExit(0 if verify(str(args.mod.resolve()), oracle, args.suite, Path(temp)) else 1)
