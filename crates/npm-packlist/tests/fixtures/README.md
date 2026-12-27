# npm-packlist fixtures

The source is npm/npm-packlist v11.3.0, under the ISC license in this crate.
Each `test` value in `packlist.json` identifies a file and TAP registration line in the upstream `test/` directory. Repeated entries represent multiple assertions in that registration. The fixtures preserve manifest text, ignore rules, tree structure and expected paths. Files whose contents play no part in selection have empty bodies. A `sorted` flag means the upstream assertion sorted both arrays first. The Rust harness writes a fresh temporary tree for each case.

## Platform and API differences

- On Unix, `bundled-workspace.js` and `symlink.js` use real relative symbolic links. These tests are excluded on Windows, where link creation can require elevated privileges.
- On Unix, `cannot-include-non-file-or-directory.js` uses POSIX `mkfifo` for the two special entries. The JavaScript test mocks the filesystem to report the same file type predicates. The Rust test does not open the FIFOs.
- On Unix, `star-names.js` creates literal `made*of*stars` files at the root and under a subdirectory. JavaScript injects that name in directory listings. Windows disallows this filename.
- `bin.js` invokes the argument handler shared with the standalone Cargo example. A successful Rust result corresponds to exit status zero. The tests check output including indentation and final newlines.
- `constructor.js` uses the default `packlist` entry point. Warning assertions inspect the report returned by `packlist_report`.
- The two bundled symlink cases whose package targets are outside the project remain unmapped. Packing rejects paths outside the project. The JavaScript callback API is also unmapped.

Run the tests with `cargo nextest run -p modpkg-npm-packlist`. To exercise the standalone fixture utility, run `cargo run -p modpkg-npm-packlist --example npm-packlist -- --sort .` from a project in the Cargo workspace.
