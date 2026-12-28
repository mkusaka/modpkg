# Signed TUF test repository

The public metadata files and first target come from the
[reference fixture for tough v0.24.1](https://github.com/awslabs/tough/tree/tough-v0.24.1/tough/tests/data/tuf-reference-impl).
The upstream MIT license is included. Preserve the files byte for byte.

Tests use a local file transport with normal expiration checks. Replace
the fixture with fresh signed metadata before 2030-01-01 UTC.
