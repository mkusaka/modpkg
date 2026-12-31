# Verified removal of one direct development dependency

The Linux hoisted installer has one narrow additional incremental case:
the project removes a single unscoped, direct, unaliased registry dev leaf.
The old public table and the newly generated public table may differ only
in that record and the corresponding root request. Every survivor in the
hidden table must have the identical old public record. The live installation,
private verified archives, supported platform, real package identities, bin
targets and ordinary package layout must agree. Untested layouts and registry
URL forms use the ordinary install path. No installed data is used as a source
to populate an archive or shared cache.

On pinned `typicode/lowdb` at `6a6a4398d6c9ee72459491d89c81b818fc26e949`,
remove only `devDependencies.husky`, then install with `--offline --ignore-scripts
--no-audit --no-fund` and the same fixed tarball cache in private trees. The npm
12.2.3 baseline retained all 749 surviving regular payload files, whereas the
previous optimized native binary (SHA-256
`1471d3246e4469c9724e219135270f9ef03a91b4b5446ce6247bf53896c680cc`) retained
none. The patched Rust public reify API and pre-reify public-lock renderer
verified all ten archives, invoked zero extractors, and retained all 749 files
on their original inodes. Its complete 810-path snapshot matched npm:
`68bd9b35d8435743006dbf892e29a2815a07a9f6fcdc992b452981f5e8b75148`.
Public and hidden lock digests were respectively
`09d00f9b993b14ccbf0103688e1878993d5014f89c4eb0479a03128921068295`
and `d2c6631f4b5e488fa27f92babf9e5be859def851edafeeee8b1cc6cb84a607e3`.
This is an inode/write qualification, not a runtime speed or general parity claim.

For a deliberately changed survivor README, the strict verifier refuses
retention. On the ordinary path the native implementation restores its original
archive contents, whereas npm retains the local edit. This known difference is
not classified as parity.

Restoring the removed request offline without registry metadata must fail in
both CLIs. Compare the complete structured npm error as well as the project
state: cache-only misses name the validated registry endpoint and retain
`ENOTCACHED` rather than adding an outer `EFETCH`. Invalid or credentialed
registry URLs remain redacted and are not reclassified.

The hermetic `pure_dev_leaf` integration tests exercise the public API with
checked-in tarballs. Transaction tests additionally inject failure after the
package, launcher and hidden lock are moved, check restoration of the original
inodes, and reject a launcher replaced after planning.

To run the actual CLI gate with a fresh npm reference (Linux), supply the
pinned checkout and a **tarball-only** private seed. The seed is copied per
runner, never mutated. Include both controls:

```sh
python3 tools/check-project-leaf-removal.py --mod "$MOD" --npm-cli "$NPM" \
  --checkout "$LOWDB" --seed "$CACHE/_cacache" --scratch "$SCRATCH"
python3 tools/check-project-leaf-removal.py --mod "$MOD" --npm-cli "$NPM" \
  --checkout "$LOWDB" --seed "$CACHE/_cacache" --scratch "$SCRATCH" --dirty
```

The clean check rejects an older binary even when all output bytes match if
unrelated file inodes were discarded. Both arms must reject the offline
reversal with an unchanged full snapshot and the same live entries, inode
numbers, modes, modification and change timestamps. The default dirty check
fails on any difference. `--dirty --observe-dirty` is a separate diagnostic
that reports `"parity": false` for the known README difference; never count
that observation as passing full parity.


The real CLI verifier selects its registry from validated incoming dependency
edges. A removed package has no incoming edge in the final graph. In offline
mode only, the incremental planner derives that identity from the unchanged
prior public lock's sole valid, direct root development edge, after checking
the live hidden lock. It requires the exact canonical registry tarball, pin,
requested range and unambiguous actual package identity. An alias, additional
owner, non-development edge, changed origin, or unverifiable prior record
falls back to regular installation. Enabling this cache-only proof does not
authorize a new network request for a removed package. None of these checks
waives verification of the installed data or an edited README.
