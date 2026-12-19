# KeptDB

A local memory store that knows what is still true, what changed, and what it does not know, with a record of why.

KeptDB is a library, not a service: one file on disk, no server and no GPU. It keeps facts with the period each was true, the source and trust of each, the disputes between sources, and versioned documents with keyword and meaning search. A small model may propose facts from text; fixed rules decide what is believed.

Version 0.1 runs on desktops and servers. Design: [ARCHITECTURE.md](../ARCHITECTURE.md). Plan: [BUILD_PLAN.md](../BUILD_PLAN.md).

## Start here

| To | Read |
|---|---|
| Try it in five minutes | [docs/QUICKSTART.md](docs/QUICKSTART.md) |
| Give an agent a memory | [Search and agent tools](#search-and-agent-tools) below |
| Use it from Python or Node.js | [bindings/python](bindings/python/README.md), [bindings/node](bindings/node/README.md) |
| Read or repair the file without KeptDB | [docs/FORMAT.md](docs/FORMAT.md) |
| See how the numbers here were measured | [bench/README.md](bench/README.md) |

## Layout

| Path | Contents |
|---|---|
| `crates/keptdb-core` | The library: storage on SQLite, the operation log, the fact rules, reads |
| `crates/keptdb-core/tests/rules.rs` | 19 rule tests; the first 13 are ported from the Python prototype |
| `crates/keptdb-core/src/content.rs` | Versioned content: passages, versions, diff, snapshots, rollback |
| `crates/keptdb-core/tests/properties.rs` | 5 property tests over random write sequences |
| `crates/keptdb-core/tests/content.rs` | 12 tests for versioned content |
| `crates/keptdb-core/tests/corrections.rs` | 14 tests for aliases, undo, conflict resolution and durability |
| `crates/keptdb-cli` | The `keptdb` command-line tool |
| `crates/keptdb-cli/tests/kill.rs` | Kill test: 40 kills of a writing process, then recovery checks |

## Search and agent tools

Two more crates sit on top of the core:

| Crate | What it is |
|---|---|
| `keptdb-search` | Vector files beside the database, embedders, and adaptive search |
| `keptdb-mcp` | Nine agent tools and a Model Context Protocol server for them |
| `keptdb-extract` | Reads text for facts: the model, the checks, subject linking and the queue |
| `bindings/python`, `bindings/node` | The same nine tools as a Python and a Node.js package |

**Adaptive search.** A query first runs as a keyword search that requires every
word. If any passage matches, that is the answer and no embedding model runs.
Otherwise the query is embedded, and results by meaning are interleaved with
partial keyword matches. The result says which path ran and carries a status:
`found`, `weak_match` (leads, not answers) or `not_recorded`.

**Vector files.** `<database>.vectors/<embedder>/` holds three append-only
files: one bit per dimension for scanning, one byte per dimension for
re-ranking the best candidates, and the passage ids. There is no graph index.
The files are derived data: delete them and they are rebuilt on the next open.

**Embedders.** The default needs no download: it hashes words and character
trigrams, so it catches typos and word forms but not paraphrase. Build with
`--features model2vec` to use a Model2Vec static embedding model, which is
downloaded from Hugging Face on first use (30 MB for `minishlab/potion-base-8M`).

**Run the server:**

```
cargo build --release -p keptdb-mcp --features model2vec
target/release/keptdb-mcp memory.db --model minishlab/potion-base-8M
```

It reads one JSON-RPC message per line on standard input and writes replies on
standard output. To register it with an MCP client, give the client that
command. The tools are `store`, `search`, `grep`, `read`, `fact`, `timeline`,
`resolve`, `undo` and `forget`.

**Measured on this laptop (Apple Silicon, release build):**

| What | Result |
|---|---|
| Scan 1,000,000 vectors of 256 dimensions, re-rank 200 | 2.2 to 2.5 ms per query, 296 MB on disk |
| Scan 1,000,000 vectors of 768 dimensions, re-rank 200 | 4.2 to 5.0 ms per query, 872 MB on disk |
| Server start, 7 tool calls, exit (model loaded) | 0.49 s, 79 MB peak memory |
| Server binary with the embedding model support | 9.8 MB |

The scan figures use random vectors and a warm file cache; they measure speed,
not accuracy. The accuracy check is `crates/keptdb-search/tests/quality.rs`:
24 handbook passages, 12 questions that reuse the passage's words and 12 that
paraphrase it. With `potion-base-8M`, adaptive search put the right passage
first for 12 of 12 same-word questions (running the embedder for 3 of them) and
8 of 12 paraphrases (10 of 12 in the top three). Keyword search alone scored 9
of 12 and 0 of 12. This set is small and written by the same author as the
code, so treat it as a sanity check, not a benchmark.

## Reading text for facts

`keptdb-extract` turns stored text into facts. A small model (GLiNER2, run in
pure Rust with the `gliner2` crate) proposes relations and entity types; fixed
steps decide what becomes a fact:

1. Pronouns are replaced with the last subject seen.
2. Each proposal is checked against the types its attribute allows. This
   corrects reversed sides and drops attributes that cannot apply.
3. The attribute's own noun is trimmed from the subject ("the marketing
   budget" is filed under "marketing").
4. A new name is filed under an existing subject when exactly one fits
   ("Asha" under "Asha Rao"). The link is an alias in the log, and `undo`
   separates the two again.
5. The store's own rules then decide whether the fact updates, restates or
   conflicts with what is known.

**The queue.** Stored documents are read in log order. The reader keeps its
position in the database, reads only the passages a new version added, and
gives each fact its document's version as the source (`notes@v2`) and its
trust. If the process dies part-way, the version is read again and its facts
are restatements, so nothing is duplicated.

**New attributes.** Before an attribute is added, it is compared with the
existing ones by meaning. `resides_in` is refused with a pointer to `lives_in`.
This needs a real embedding model; with the hashing embedder the check is off.

**Run the server with fact reading:**

```
cargo build --release -p keptdb-mcp --features model2vec,accelerate
target/release/keptdb-mcp memory.db --model minishlab/potion-base-8M --extract
```

Use `gliner` in place of `accelerate` outside macOS. The extraction model is
about 830 MB and is downloaded on first use. `--extract` also adds two tools,
`resolve` (list and settle disputes) and `undo` (list recent writes and take
one back); both are available without it too.

**Measured on this laptop (Apple Silicon, release build):**

| What | Result |
|---|---|
| 40 test messages, 94 expected facts: facts found | 86.2% (81 of 94); the Python pipeline of milestone 0 found 86.2% |
| Extracted facts that are correct | 83.5% (81 of 97); Python 84.4% |
| Same key for the same thing across two messages | 75.8% (25 of 33); Python 78.8% |
| Current value correct after both messages, through the store | 83.1% (49 of 59); Python with toy rules 86.4% |
| Same question answered by keyword search over the messages | 59.3% (35 of 59) |
| Time per message | 1.8 s (Python: 0.55 s) |
| Server memory while reading documents | 1.76 GB peak |
| Server memory when nothing is waiting | 80 MB (the model is loaded only while there is work) |
| Duplicate attributes caught / new ones wrongly blocked, at similarity 0.60 | 13 of 14 / 0 of 12 |

The messages were written for the experiment by the same author as the code
and have not been reviewed by another person. The check is
`crates/keptdb-extract/tests/passages.rs`.

## Build and test

`cargo test --workspace` runs 92 tests and needs no download. Four more are opt-in because they are slow or need a model: scan speed, retrieval quality, attribute matching, and the message test (see the comment at the top of each).

```bash
cargo test
```

## Try it

[docs/QUICKSTART.md](docs/QUICKSTART.md) walks through it with the output of each step. In short:

```bash
cargo install --path crates/keptdb-cli
keptdb demo.db attr lives_in one "the city a person lives in"
keptdb demo.db put Asha lives_in Kochi --at 2024-01-10
keptdb demo.db put Asha lives_in Pune --at 2025-06-01
keptdb demo.db fact Asha lives_in
keptdb demo.db fact Asha lives_in --at 2024-08-01
keptdb demo.db why 2
```

`--at` takes a date or a whole number. `keptdb` with no arguments lists every command.

## Versioned content

A document is split into passages at blank lines. Each passage is stored once, under the hash of its text. A version is an ordered list of passage hashes, so an edit to one paragraph stores one new passage. A rollback adds a new version; nothing is deleted. A snapshot names a write number, and both documents and facts can be read as of it.

## Corrections

- **Alias:** `alias "Asha Menon" Asha` makes two names one subject. Facts already written under either name are merged by replaying their writes under the shared key, so the rules decide the result. An alias can be re-pointed; its facts move with it.
- **Undo:** `undo <write-number>` takes back one put or retraction. The log keeps the write, marked as undone; the facts are derived again without it. `log` lists write numbers.
- **Conflicts:** `resolve <held-fact-id> accept` records the held value with the user's trust; `keep` rejects it. Both close the conflict and stay on record.

Corrections are themselves entries in the log, and a full replay reproduces them.

## Durability

| Mode | A killed process | Power loss | Speed on an Apple-silicon laptop |
|---|---|---|---|
| Full (default) | Loses nothing | Loses nothing that was committed | About 240 writes a second (4 ms each) |
| Fast (`--fast`, `Durability::Fast`) | Loses nothing | May lose the last few writes; the file stays sound | About 9,000 writes a second (0.1 ms each) |

Full mode asks macOS for a complete flush on every write, which is what makes it slow. Power loss itself has not been tested; the kill test covers a killed process only.

## Rules

1. A single-value attribute holds one value at a time; a newer value ends the older one.
2. Valid time decides, not arrival order. A statement about the past takes its place in the past.
3. A lower-trust source cannot end a higher-trust fact. Its statement is held and listed as a conflict.
4. A many-value attribute collects values; a value ends only when retracted.
5. Restating a value adds no fact, but the time of the restatement is kept.

Every write is appended to an operation log in the same transaction that applies it. The fact tables can be rebuilt from the log, and the tests check that the rebuild matches.

## Licence

Apache 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE). KeptDB ships no model. The two it can use are downloaded from the Hugging Face hub when asked for: `minishlab/potion-base-8M` (MIT) for search by meaning and `fastino/gliner2-base-v1` (Apache 2.0) for reading text into facts.
