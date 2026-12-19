# KeptDB

**Memory for AI apps that knows what is still true.**

In January, Maya tells your assistant she is vegetarian. In March she says she has gone vegan.

Ask an ordinary AI memory "what does Maya eat?" and it finds both sentences, because both match. The model picks one. Sometimes it picks the old one.

KeptDB gives one answer: **vegan**. It also remembers that she was vegetarian until March, and it says "I don't know" when you ask something she never told it.

```python
from keptdb import Memory

memory = Memory("memory.db")                 # one file, no server

memory.set("maya", "diet", "vegetarian", since="2026-01-10")
memory.set("maya", "diet", "vegan",      since="2026-03-02")   # she changed

memory.get("maya", "diet")                   # 'vegan'        what is true now
memory.get("maya", "diet", at="2026-02-01")  # 'vegetarian'   what was true then
memory.get("maya", "employer")               # None           never told, so no guess
```

It is a library, like SQLite: everything lives in one file inside your app. No server, no GPU, no API key, and it works offline.

## How it works: three ideas

Everything KeptDB does follows from these.

**1. A fact is who, what and a value.** `maya`, `diet`, `vegan`. Some things have one value at a time, and some have several. You say which by the call you use:

```python
memory.set("maya", "diet", "vegan")          # one at a time: replaces 'vegetarian'
memory.add("maya", "allergy", "peanuts")     # several: joins the list
memory.add("maya", "allergy", "shellfish")

memory.get("maya", "allergy")                # ['peanuts', 'shellfish']
```

**2. Every fact has a date.** A new value does not erase the old one; it ends it. So you can always ask about the past.

```python
memory.history("maya", "diet")
# vegetarian   2026-01-10 → 2026-03-02
# vegan        2026-03-02 → still true
```

**3. Every fact has a source, and sources are not equal.** What the user said beats what a model guessed. A weaker source cannot overwrite a stronger one; its claim is kept on hold instead.

```python
guess = memory.set("maya", "diet", "keto", trust="agent",    # the model's guess
                   source="she opened a keto recipe")

guess["held"]                # True      saved, but not believed
memory.get("maya", "diet")   # 'vegan'   what Maya said still stands
```

Trust runs `user` > `document` > `tool` > `web` and `agent`.

**Plus search, for everything that is not a fact.** Save notes and documents, and find them by meaning, not only by matching words.

```python
memory = Memory("memory.db", model="minishlab/potion-base-8M")   # optional 30 MB model

memory.save("maya/notes", "Maya cooks for four on Sundays and likes meals under 40 minutes.")

memory.find("how long should a recipe take")
# ['Maya cooks for four on Sundays and likes meals under 40 minutes.']
```

That is the whole library. The **[tutorial](docs/TUTORIAL.md)** builds a complete assistant from these pieces in eight steps.

## What people build with it

| You are building | KeptDB remembers | So that |
|---|---|---|
| A chat assistant | What each user said about themselves | It stops asking twice, and stops using what is out of date |
| A coding agent (Claude Code, Cursor, Antigravity) | Project decisions, dead ends, settings | A new session starts where the last one ended |
| A support tool | Each customer's plan, setup and history | "What plan were they on in February?" has an answer |
| A notes or research app | Every version of every document | You can see what changed, and search offline |

## Use it with a coding agent

KeptDB includes a server that speaks the Model Context Protocol, so an agent can use it directly.

```bash
cargo install --git https://github.com/what-the-sid/keptdb keptdb-mcp --features model2vec
```

```bash
claude mcp add keptdb -- keptdb-mcp .keptdb/memory.db --model minishlab/potion-base-8M
```

Now tell the agent "we use SQLite, the API is on port 8787". Next week, in a new session, it looks that up instead of asking you again.

We replayed a four-session project through the server to see what an agent gets back:

| | Result |
|---|---|
| Settings remembered in a new session | 6 of 6 |
| Settings that changed: current value returned | 2 of 2, old value still in the history |
| Right note found first | 9 of 12 questions |
| Text sent back per question | about 120 tokens, against about 850 for loading every note |

Setup for other clients, the instructions to give your agent, and how this was measured: **[agent guide](docs/AGENTS.md)**.

## Install

KeptDB 0.1 is built from source and needs [Rust](https://rustup.rs) 1.89 or newer. Packages on PyPI, npm and crates.io are planned.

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

**Command line**

```bash
cargo install --git https://github.com/what-the-sid/keptdb keptdb-cli
```

## Does it work? The numbers

Measured on an Apple M3 Pro. Run `sh bench/run.sh` to reproduce them.

| Question | Keyword search | KeptDB |
|---|---|---|
| 40 chat messages where things change, then "what is the current value?" | 59% correct | **83% correct** |
| Find a note when the question uses different words | 0 of 12 | **8 of 12** |

| Speed and size | |
|---|---|
| Looking up a fact | 0.1 ms |
| Searching 1,000,000 passages | 2.3 ms |
| Saving, safely flushed to disk | 243 per second (8,486 in fast mode) |
| Size | 10 MB program, 30 MB optional model, about 80 MB of memory |

These are small test sets of our own, good for showing that the parts work. KeptDB has not yet been run on public benchmarks. Method and raw output: [bench/README.md](bench/README.md).

## Status

Version 0.1, for desktops and servers. Be aware:

- **Facts you save yourself are exact.** Turning free text into facts automatically is optional and imperfect: about one in six is wrong.
- **Phones are in progress.** Swift and Kotlin bindings exist and are tested on a Mac, not yet on a device.
- **The file format may change** before 1.0, with a migration when it does.

KeptDB is not a general-purpose database, and not a vector database for millions of documents.

## Learn more

| | |
|---|---|
| [Tutorial](docs/TUTORIAL.md) | Build an assistant that remembers its user, step by step |
| [Agent guide](docs/AGENTS.md) | Claude Code, Cursor, Antigravity and other MCP clients |
| [Python](bindings/python/README.md) · [Node.js](bindings/node/README.md) · [Command line](docs/QUICKSTART.md) | Every call |
| [Mobile](docs/MOBILE.md) | Swift and Kotlin |
| [Internals](docs/INTERNALS.md) · [File format](docs/FORMAT.md) | The rules, the storage, every table |

## Licence

Apache 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). The optional models are downloaded from Hugging Face under their own licences (`minishlab/potion-base-8M`, MIT; `fastino/gliner2-base-v1`, Apache 2.0).
