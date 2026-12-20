# KeptDB on phones

Status: the mobile interface is written and tested on macOS through Swift.
It has **not** been built for or run on an iPhone or an Android device yet.
What is measured and what is not is listed at the end.

Not in the Swift and Kotlin interface yet: `ask`, `context`, `teach`, `suggest`, notes linked to files, facts read from files, and PDF reading. These exist in Python, Node.js, the command line and the agent server.

## What an app gets

One library (`keptdb-ffi`) with generated Swift and Kotlin bindings. An app
opens a memory file in its own data folder and calls it directly; nothing
runs in the background except a small timer that unloads the model.

```swift
let config = Config(
    modelDir: appSupport + "/models",
    limits: Limits(maxDownloadMb: 50, maxModelMemoryMb: 64, maxSearchMs: nil),
    unloadAfterSeconds: 30,
    fastWrites: true)
let memory = try Memory.open(path: appSupport + "/memory.db", config: config)

try memory.defineAttribute(name: "city", cardinality: .one, definition: "where a person lives")
_ = try memory.put(subject: "maya", attribute: "city", value: "Pune",
                   validFrom: nowMs, trust: .user, source: "chat")
let answer = try memory.fact(subject: "maya", attribute: "city")   // .found, "Pune"

let hits = try memory.search(query: "remote working policy", limit: 5)
```

Kotlin has the same calls with the same names.

## The model is optional, and the app decides

Facts, documents and keyword search work with no model at all. Search by
meaning needs a 31 MB model (`potion-base-8M`, MIT licence), which is **not**
shipped inside the app:

1. `memory.status()` says whether the model is allowed, present and loaded,
   how many bytes are left to download, and how many passages are waiting.
2. The app calls `memory.downloadModel(listener:)` when it chooses, for
   example on Wi-Fi. The download resumes after an interruption, can be
   cancelled from the listener, and every file is checked against a pinned
   SHA-256 before it is used.
3. The model is loaded on the first search that needs it, and unloaded after
   `unloadAfterSeconds` without a search, or at once with
   `memory.releaseMemory()` (call it from the memory-warning handler).

## Limits are declared, not discovered

The app states what it can afford. KeptDB picks the level that fits and says
why in `status().notes`; it never exceeds a limit silently.

| Limit | Effect when the model does not fit |
|---|---|
| `maxDownloadMb` | below 31: the model is never downloaded; search is by keyword |
| `maxModelMemoryMb` | below 25: the model is never loaded |
| `maxSearchMs` | 0: the model is never used |

Example note: *"Search by meaning is off: the model is a 31 MB download and
the limit is 10 MB."*

## Measured on macOS (Apple M3 Pro), not on a phone

| Measure | Result |
|---|---|
| Model download | 30.9 MB |
| Model load, first search | about 50 to 60 ms |
| Reload after an unload | about 20 ms |
| Memory the model adds (physical footprint) | about 21 to 24 MB |
| The same, if the model file were copied instead of mapped | about 70 MB |
| Search with the model, 20,000 passages | 0.5 ms median |
| Storing 20,000 passages without the model | about 0.2 s |
| Embedding 20,000 waiting passages after the download | about 0.85 s |
| Library size (macOS arm64, dynamic) | 10.2 MB |

The embedding table is mapped from its file, so most of the model costs no
app memory and the system can drop those pages under pressure. One thing to
know: after an unload, the remaining 20-odd MB is returned to the allocator
and reused by the next load, but the process's footprint on macOS did not go
down. Treat unloading as "stops growing", not "shrinks".

## Not done

- **iOS and Android builds.** They need Xcode and the Android NDK. The
  library avoids C dependencies other than SQLite and `ring` to make this
  straightforward, but it is unproven until it is built.
- **Measurements on real devices**, on three tiers as the plan asks.
- **A Kotlin test.** The Kotlin bindings are generated but have not been
  compiled or run.
- **React Native.**
- **Encryption.** The file is not encrypted. SQLCipher would cover the
  database; the vector files beside it are separate and would need their own
  handling.
- **Background downloads** through the operating system (URLSession,
  WorkManager). The built-in download runs in the app's process.
- **Reading documents into facts on the device.** That model is 830 MB and
  stays a desktop and server feature.
