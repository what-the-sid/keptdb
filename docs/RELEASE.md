# Releasing

Publishing to a registry cannot be undone: a version number can be withdrawn
but never reused. Run the checks first.

## Checks

```bash
cargo clippy --workspace --all-targets
cargo test --workspace
cargo package --workspace
sh bench/run.sh
(cd bindings/python && maturin build --release && pip install --force-reinstall target/wheels/keptdb-*.whl && python tests/test_memory.py)
(cd bindings/node && npm run build && npm test)
```

## Before the first release

1. Create the public repository and add its address as `repository` under
   `[workspace.package]` in `Cargo.toml`, and in `bindings/python/pyproject.toml`
   and `bindings/node/package.json`.
2. Decide where `ARCHITECTURE.md` and `BUILD_PLAN.md` live; the README links to them.
3. Build the Python wheels and Node modules for Linux and Windows as well.
   The ones built by the commands above are for the machine they ran on.

## Publish, in this order

Each crate depends on the ones before it.

```bash
cargo publish -p keptdb-core
cargo publish -p keptdb-search
cargo publish -p keptdb-extract
cargo publish -p keptdb-mcp
cargo publish -p keptdb-cli
(cd bindings/python && maturin publish)
(cd bindings/node && npm publish)
```

Then tag the commit `v0.1.0`.
