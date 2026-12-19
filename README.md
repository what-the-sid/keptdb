# KeptDB

**Memory for AI apps that decides what is still true.**

Saving what an assistant learns is easy; any database does that. The hard part is that an assistant learns things in a mess: out of order, from sources that disagree, mixed in with its own guesses. Something has to decide what to believe. KeptDB is that something.

Here are four things an assistant learns about Maya, in the order they arrive:

```python
from keptdb import Memory

memory = Memory("memory.db")                 # one file, no server

# January. Maya says she is vegetarian.
memory.set("maya", "diet", "vegetarian",  since="2026-01-10", source="Maya, in chat")

# March. Maya says she has gone vegan.
memory.set("maya", "diet", "vegan",       since="2026-03-02", source="Maya, in chat")

# April. Maya mentions that back in February she ate fish for a while.
memory.set("maya", "diet", "pescatarian", since="2026-02-01", source="Maya, in chat")

# April. She opens a keto recipe, and the model concludes she is on a keto diet.
memory.set("maya", "diet", "keto",        since="2026-04-01", source="she opened a keto recipe",
           trust="agent")
```

Now ask: **what does Maya eat?**

| | Answer | Why |
|---|---|---|
| A database table, newest row wins | **keto** | The model's guess was written last |
| Text search over the chat history | all four | Every sentence matches; the model has to pick |
| **KeptDB** | **vegan** | See below |

```python
memory.get("maya", "diet")
# 'vegan'

memory.history("maya", "diet")
# vegetarian    2026-01-10 → 2026-02-01
# pescatarian   2026-02-01 → 2026-03-02     late news, filed where it belongs
# vegan         2026-03-02 → still true

print(memory.why("maya", "diet"))
# vegan: since 2026-03-02, from user (Maya, in chat)
# not believed: keto, from agent (she opened a keto recipe): lower trust than the fact it disputes

memory.get("maya", "employer")
# None      nobody said, so it does not guess
```

Nothing was thrown away. The guess is on record as a guess, the February detail is in February, and every answer can say where it came from.

## Could I build this on a plain database?

Yes. KeptDB is built on SQLite, and none of this is magic. It is the part you would have to write, and get right, on top of the database:

| You would write | KeptDB does |
|---|---|
| What happens when a new value arrives for something that has one value | The old value gets an end date; nothing is deleted |
| What happens when news about the past arrives late | It is placed by the date it was true, not the date it was written |
| What happens when sources disagree | A weaker source (`agent`, `web`) cannot replace a stronger one (`user`, `document`, `tool`); its claim is held until someone settles it |
| A record of why each value is believed, and a way to take a write back | Every write is logged with its source and the rule applied; any write can be undone |
| A way for a model to know that something is not known | Lookups return `found`, `not_recorded` or `conflicting` |
| Search over notes and documents, by meaning, with versions | Built in, in the same file, with no vector database |
| Tools so an AI agent can use all of it | A ready server for Claude Code, Cursor and other MCP clients |

If your app only needs the latest value of a setting, use a plain table. KeptDB is for memory that changes, comes from several sources, and has to be trusted by a model.

It is a library, like SQLite: one file inside your app. No server, no GPU, no API key, and it works offline.

## The calls

**`set` and `add`.** Some things have one value at a time and some have several. You say which by the call you use.

```python
memory.set("maya", "city", "Bengaluru")      # one at a time: a new value replaces it
memory.add("maya", "allergy", "peanuts")     # several: a new value joins the list
memory.add("maya", "allergy", "shellfish")

memory.get("maya", "allergy")                # ['peanuts', 'shellfish']
memory.get("maya", "diet", at="2026-02-15")  # 'pescatarian'   any date in the past
```

Both take `since` (when it became true), `source`, and `trust`: `user`, `document`, `tool`, `web` or `agent`.

**`save` and `find`.** For everything that is not a fact: notes and documents, found by meaning and not only by matching words.

```python
memory = Memory("memory.db", model="minishlab/potion-base-8M")   # optional 30 MB model

memory.save("maya/notes", "Maya cooks for four on Sundays and likes meals under 40 minutes.")

memory.find("how long should a recipe take")
# ['Maya cooks for four on Sundays and likes meals under 40 minutes.']
```

The **[tutorial](docs/TUTORIAL.md)** builds a complete assistant from these calls in eight steps.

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
