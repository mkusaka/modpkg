#!/usr/bin/env bash
set -euo pipefail
dest=${1:-../upstream}
mkdir -p "$dest"
if [[ ! -d "$dest/npm" ]]; then
    git clone --depth=1 https://github.com/npm/npm.git "$dest/npm"
fi
rev=7acc37758c66bd6c7fb04d80e21b61c2e886a71a
if [[ ! -d "$dest/cli" ]]; then
    git clone --no-checkout --depth=1 https://github.com/npm/cli.git "$dest/cli"
fi
git -C "$dest/cli" fetch --depth=1 origin "$rev"
git -C "$dest/cli" checkout --detach "$rev"
