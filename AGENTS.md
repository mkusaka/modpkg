# Porting guidelines

Keep repository content in English. Mirror the pinned npm package boundaries, algorithms and test cases. Preserve attribution and fixture inputs. Record the upstream revision and the tests covered by each port. Do not weaken assertions, invoke npm as a runtime fallback or optimize before compatibility is established. Use Node and npm as test oracles only, except for user scripts.

Run cargo +ohm check and cargo +ohm build locally. Verify with official Cargo, Clippy with warnings denied, nextest and doctests before integration. Keep experimental toolchains out of CI and release builds.
