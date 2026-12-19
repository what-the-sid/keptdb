# KeptDB

**Memory for AI agents and apps that knows what is still true.**

KeptDB is an embedded memory store, like SQLite for what your agent has learned. It is a library, not a service: one file on disk, no server, no GPU, no API key.

Most agent memory is a pile of text chunks with vector search on top. Ask it where someone lives and it returns every city they ever mentioned. KeptDB keeps **facts** next to the text: each fact has a time it became true, a source, and a trust level, so a new value replaces an old one, the old one stays in history, and a question with no answer gets "not recorded" instead of a guess.

```console
$ keptdb memory.db attr lives_in one "the city a person lives in"
$ keptdb memory.db put Asha lives_in Kochi --at 2024-01-10
$ keptdb memory.db put Asha lives_in Pune  --at 2025-06-01

$ keptdb memory.db fact Asha lives_in
status: found
#2 Asha / lives_in = Pune  [valid 2025-06-01 onward; trust user]

$ keptdb memory.db fact Asha lives_in --at 2024-08-01
status: found
#1 Asha / lives_in = Kochi  [valid 2024-01-10 to 2025-06-01; trust user]

$ keptdb memory.db fact Asha works_at
status: not recorded
```

## Why use it

| Problem with plain vector memory | What KeptDB does |
|---|---|
| Old and new values both come back, and the model picks one | A new value ends the old one. `fact` returns what is true now |
| No way to ask "what was true last March?" | Every fact has a validity period. Ask about any point in time |
| Something read on a web page overwrites what the user said | Sources have trust levels. A weaker source cannot replace a stronger one; the disagreement is kept as a dispute |
| A missing answer looks like a bad match | Lookups return a status: `found`, `not_recorded`, `conflicting` or `weak_match` |
| Nobody can say why the memory believes something | Every fact records its source and the rule that produced it. Any write can be undone |
| Needs a server, a GPU or a cloud API | One file. Runs in-process on a laptop CPU, offline |

## Where it fits

- **Coding and task agents** that should remember decisions, findings and dead ends across sessions.
- **Assistants and support bots** that keep per-user facts which change over time: plans, preferences, addresses, order status.
- **Desktop apps and local-first tools** that want search and memory without shipping a server.
- **Document stores for agents**: versioned notes with keyword and meaning search, where every edit is kept.

It is not a general-purpose database, a vector database for millions of documents per second, or a hosted service.

## Install

KeptDB 0.1 is built from source. You need [Rust](https://rustup.rs) 1.89 or newer.

**Command-line tool**

```bash
cargo install --git https://github.com/what-the-sid/keptdb keptdb-cli
```

**Server for AI agents** (Model Context Protocol)

```bash
cargo install --git https://github.com/what-the-sid/keptdb keptdb-mcp --features model2vec
```

**Python** (3.9 or newer)

```bash
git clone https://github.com/what-the-sid/keptdb && cd keptdb/bindings/python
pip install maturin && maturin build --release
pip install target/wheels/keptdb-*.whl
```

**Node.js** (18 or newer)

```bash
git clone https://github.com/what-the-sid/keptdb && cd keptdb/bindings/node
npm run build
```

Packages on crates.io, PyPI and npm are planned.

## Use it

### From the command line

The [quick start](docs/QUICKSTART.md) is a five-minute walk through storing a fact, replacing it, asking about the past, asking why, and settling a dispute.

### With an AI agent

`keptdb-mcp` gives any MCP client (Claude Code, Claude Desktop, Cursor and others) nine tools: `store`, `search`, `grep`, `read`, `fact`, `timeline`, `resolve`, `undo` and `forget`.

Claude Code:

```bash
claude mcp add keptdb -- keptdb-mcp memory.db --model minishlab/potion-base-8M
```

Any other client, in its MCP configuration:

```json
{
  "mcpServers": {
    "keptdb": {
      "command": "keptdb-mcp",
      "args": ["memory.db", "--model", "minishlab/potion-base-8M"]
    }
  }
}
```

`--model` turns on search by meaning with a 30 MB embedding model, downloaded once. Without it, search is by keyword. Add `--extract` (build with `--features model2vec,gliner`) to have stored documents read into facts automatically in the background.

### From Python

```python
from keptdb import Memory

memory = Memory("memory.db", model="minishlab/potion-base-8M")

# Facts: a new value replaces the old one, and the old one stays in history.
memory.store(subject="Asha", attribute="lives_in", value="Kochi",
             cardinality="one", definition="the city a person lives in",
             valid_from="2024-01-10", trust="user", source="chat")
memory.store(subject="Asha", attribute="lives_in", value="Pune",
             valid_from="2025-06-01", trust="user", source="chat")

memory.fact("Asha", "lives_in")["values"]                        # ['Pune']
memory.timeline("Asha", "lives_in", at="2024-08-01")["values"]  # ['Kochi']
memory.fact("Asha", "works_at")["status"]                        # 'not_recorded'

# Documents: versioned, searched by keyword or by meaning.
memory.store(name="handbook", text="Employees may work from home two days a week.")
memory.search("remote working policy")["results"][0]["text"]
```

### From Node.js

```js
const { Memory } = require('keptdb')

const memory = new Memory('memory.db')
memory.store({ subject: 'Asha', attribute: 'lives_in', value: 'Pune',
               cardinality: 'one', trust: 'user', source: 'chat' })
memory.fact('Asha', 'lives_in').values   // ['Pune']
```

More in [bindings/python](bindings/python/README.md) and [bindings/node](bindings/node/README.md).

## How it works

Five rules decide what is believed. Models may propose facts; they never decide.

1. An attribute that holds one value at a time (such as `lives_in`) keeps one: a newer value ends the older one.
2. The time a fact became true decides, not the order it arrived in. A late statement about the past takes its place in the past.
3. A less trusted source cannot replace a more trusted one. Its claim is held as a dispute until someone settles it.
4. An attribute that holds many values (such as `speaks`) collects them.
5. Saying the same thing again adds nothing new, but the time it was confirmed is kept.

Every write goes into an append-only log in the same transaction, and the facts can be rebuilt from that log at any time. Storage is SQLite in WAL mode. Search runs keywords first and uses the embedding model only when keywords are not enough. Details: [docs/INTERNALS.md](docs/INTERNALS.md) and [docs/FORMAT.md](docs/FORMAT.md).

## Benchmarks

Hardware: Apple M3 Pro, release build. Every number comes from a test in this repository; run `sh bench/run.sh` to reproduce them on your machine. Method, raw output and limits are in [bench/README.md](bench/README.md).

**Does the fact layer help?** 40 conversational messages where values change over time, then one question per fact: "what is the current value?"

| Method | Current value correct |
|---|---|
| Keyword search over the raw messages | 59.3% (35 of 59) |
| **KeptDB: messages read into facts, then `fact` lookup** | **83.1% (49 of 59)** |

**Search quality.** 24 passages, with questions that paraphrase the passage instead of reusing its words:

| Method | Right passage first | In top three |
|---|---|---|
| Keyword search only | 0 of 12 | 0 of 12 |
| **KeptDB adaptive search (30 MB model)** | **8 of 12** | **10 of 12** |

When the question reuses the passage's words, adaptive search puts the right passage first 12 times out of 12 and runs the embedding model for only 3 of them.

**Speed and size.**

| Measure | Result |
|---|---|
| Writes, flushed to disk on every write | 243 per second |
| Writes, fast mode | 8,486 per second |
| Vector search over 1,000,000 passages (256 dimensions) | 2.3 ms per query |
| Server memory, embedding model loaded | 80 MB |
| Server binary | 10 MB (19 MB with fact extraction) |
| Embedding model download | 30 MB |

These are small internal test sets, useful for showing that the parts work and for catching regressions. KeptDB has not yet been run on public benchmarks such as LongMemEval.

## Status

Version 0.1, for desktops and servers. Known limits:

- **Automatic fact extraction is imperfect.** About one extracted fact in six is wrong, and reading costs about 2 seconds per message and 1.8 GB of memory while it runs. Facts you store directly are exact.
- **Built from source.** No prebuilt packages yet.
- **No mobile packages yet.** iOS and Android are in progress.
- **The file format may change** before 1.0; a change will come with a migration.

## Documentation

| | |
|---|---|
| [Quick start](docs/QUICKSTART.md) | Five minutes with the command-line tool |
| [Python](bindings/python/README.md), [Node.js](bindings/node/README.md) | The language packages |
| [Internals](docs/INTERNALS.md) | Crates, search, extraction, corrections, durability |
| [File format](docs/FORMAT.md) | Every table, readable with plain `sqlite3` |
| [Benchmarks](bench/README.md) | How the numbers were measured |

## Licence

Apache 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). KeptDB ships no model weights; the optional models are downloaded from Hugging Face under their own licences (`minishlab/potion-base-8M`, MIT; `fastino/gliner2-base-v1`, Apache 2.0).
