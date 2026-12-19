# Swift and Kotlin bindings

Generated from `crates/keptdb-ffi` with UniFFI. See [docs/MOBILE.md](../../docs/MOBILE.md)
for what they offer and what has been tested.

Regenerate after changing the interface:

```bash
cargo build --release -p keptdb-ffi --features bindgen
```

```bash
target/release/uniffi-bindgen generate --library target/release/libkeptdb_ffi.dylib --language swift --out-dir bindings/mobile/swift
```

```bash
target/release/uniffi-bindgen generate --library target/release/libkeptdb_ffi.dylib --language kotlin --out-dir bindings/mobile/kotlin
```

Check the Swift bindings on a Mac (add `--model` to the last command to
download the model and test search by meaning):

```bash
swiftc -O -I bindings/mobile/swift -Xcc -fmodule-map-file=bindings/mobile/swift/keptdb_ffiFFI.modulemap -L target/release -lkeptdb_ffi bindings/mobile/swift/keptdb_ffi.swift bindings/mobile/tests/main.swift -o /tmp/keptdb-swift-check
```

```bash
DYLD_LIBRARY_PATH=target/release /tmp/keptdb-swift-check
```

The Kotlin file has not been compiled or run yet.
