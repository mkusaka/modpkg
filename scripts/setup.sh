#!/usr/bin/env bash
set -euo pipefail
rustup toolchain install stable --profile minimal --component rustfmt,clippy
if ! cargo +stable nextest --version >/dev/null 2>&1; then
    cargo +stable install cargo-nextest --locked --version 0.9.154
fi
curl --proto '=https' --tlsv1.2 -fsSL https://labs.astral.sh/ohm/releases/ohm-1.100.0-18/install.sh | sh
cargo +ohm --version
