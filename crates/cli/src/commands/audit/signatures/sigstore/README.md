# Sigstore TUF bootstrap

The initial signed root is the base64-decoded `root.json` for
`https://tuf-repo-cdn.sigstore.dev` in
[npm/cli's bundled @sigstore/tuf 5.0.0 seed](https://github.com/npm/cli/blob/7acc37758c66bd6c7fb04d80e21b61c2e886a71a/node_modules/%40sigstore/tuf/seeds.json).
The upstream Apache 2.0 license is included here.

Root version 15 is a bootstrap trust anchor. The TUF client must authenticate
root rotations and enforce expiration on the updated metadata before reading
a target. The CLI never reads preseeded targets as trusted registry keys.
Keep the bootstrap pinned to a reviewed upstream revision.
