# KeptDB

**Memory for AI agents and apps that knows what is still true.**

KeptDB is an embedded memory store, like SQLite for what your agent has learned. It is a library, not a service: one file on disk, no server, no GPU, no API key.

Most agent memory is a pile of text chunks with vector search on top. Ask it where someone lives and it returns every city they ever mentioned. KeptDB keeps **facts** next to the text: each fact has a time it became true, a source, and a trust level, so a new value replaces an old one, the old one stays in history, and a question with no answer gets "not recorded" instead of a guess.

```python
from keptdb import Memory

memory = Memory("memory.db")

memory.set("maya", "city", "Kochi", since="2024-01-10")
memory.set("maya", "city", "Pune",  since="2025-06-01")   # she moved

memory.get("maya", "city")                    # 'Pune'    what is true now
memory.get("maya", "city", at="2024-08-01")   # 'Kochi'   what was true then
memory.get("maya", "employer")                # None      never told, so no guess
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

## What you can build with it

| You are building | What you store | What you ask | Why plain search is not enough |
|---|---|---|---|
| **A coding agent that remembers the project** (Claude Code, Antigravity, Cursor) | Decisions, dead ends, ports, commands, conventions | "Which database did we pick, and why?" at the start of a new session | The agent starts every session empty, or you paste the same notes file into every prompt |
| **A support assistant** | Each customer's plan, integrations and open issues, plus help articles | "What plan is Acme on?" and "what were they on in February?" | A customer's plan changes; search returns the old and the new answer together |
| **A personal assistant** | Preferences, people, places, dates | "Where does Asha live now?" | People move, change jobs and change their minds |
| **A research or reading tool** | Notes and documents, every revision kept | "What did this page say before the edit?" | Edits overwrite; nothing records what changed |
| **A desktop or local-first app** | Anything, in one file beside the app | Search by keyword or meaning, offline | A vector database is a server to run and a network to trust |

It is not a general-purpose database, a vector database for millions of documents, or a hosted service.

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

## Build an app with it: an assistant that remembers you

A chat assistant forgets everything when the conversation ends. Here is the memory behind one that does not, in Python. Every output below comes from running [bindings/python/examples/assistant_memory.py](bindings/python/examples/assistant_memory.py).

**1. Open a memory file.** One file holds everything.

```python
from keptdb import Memory

memory = Memory("assistant.db", model="minishlab/potion-base-8M")
```

The model is optional: 30 MB, downloaded once, and it lets search match meaning as well as words.

**2. Save what the user tells you.** In January, Maya mentions her diet, her city and an allergy.

```python
memory.set("maya", "diet", "vegetarian", since="2026-01-10", source="chat, 10 Jan")
memory.set("maya", "city", "Bengaluru",  since="2026-01-10", source="chat, 10 Jan")
memory.add("maya", "allergy", "peanuts", since="2026-01-10", source="chat, 10 Jan")
```

There are two ways to save, and the difference matters:

| Call | Use it for | A new value |
|---|---|---|
| `set` | Something with **one value at a time**: a diet, a city, a plan, a port number | replaces the old one |
| `add` | Something that can have **several at once**: allergies, languages, team members | joins the others; `remove` takes one out |

This is the one thing KeptDB has to know about your data, because it decides whether "vegan" replaces "vegetarian" (yes) and whether "shellfish" replaces "peanuts" (no). The documentation calls it *cardinality*: `one` or `many`.

**3. Save changes the same way.** In March she goes vegan and discovers a second allergy. You do not look up the old value or delete anything.

```python
memory.set("maya", "diet", "vegan",        since="2026-03-02", source="chat, 2 Mar")
memory.add("maya", "allergy", "shellfish", since="2026-03-02", source="chat, 2 Mar")

memory.get("maya", "diet")      # 'vegan'
memory.get("maya", "allergy")   # ['peanuts', 'shellfish']
```

*Why it matters:* with plain text search, "what is Maya's diet?" finds both "vegetarian" and "vegan" and leaves the model to guess which is current.

**4. Ask about the past.** Nothing was overwritten; the old value has an end date.

```python
memory.get("maya", "diet", at="2026-02-01")   # 'vegetarian'
memory.history("maya", "diet")
# vegetarian   2026-01-10 → 2026-03-02
# vegan        2026-03-02 → (still true)
```

*Why it matters:* "why did you suggest paneer last month?" has a real answer.

**5. Let the model guess, safely.** Maya opens a keto recipe and the model concludes she is on a keto diet. Save it as a guess (`trust="agent"`) and it cannot replace what she said herself.

```python
guess = memory.set("maya", "diet", "keto", since="2026-04-01", trust="agent",
                   source="guessed from a recipe she opened")

guess["held"]                           # True       recorded, but not believed
memory.get("maya", "diet")              # 'vegan'    unchanged
memory.fact("maya", "diet")["status"]   # 'conflicting'   so the assistant can ask her
```

*Why it matters:* one wrong inference does not quietly corrupt the assistant. Trust runs `user` > `document` > `tool` > `web` and `agent`; a weaker source can add to what is known but cannot overrule a stronger one.

**6. Ask for something nobody said.**

```python
memory.get("maya", "employer")   # None
```

*Why it matters:* your code can tell "not known" from "known", so the assistant asks instead of inventing an employer.

**7. Keep longer notes and find them by meaning.**

```python
memory.save("maya/notes", source="chat, 2 Mar", text=(
    "Maya cooks for four people on Sundays and likes meals that take under 40 minutes.\n\n"
    "She is training for a half marathon in October and runs on Tuesday and Friday mornings.\n\n"
    "Her sister Priya visits in the first week of every month."))

memory.find("how long should a recipe take", limit=1)
# ['Maya cooks for four people on Sundays and likes meals that take under 40 minutes.']
```

The question shares no keyword with the note it found. Saving under the same name again stores a new version and keeps the old one.

**8. Build the prompt.** When Maya asks "Suggest a dinner for Sunday", the assistant sends the model this, and nothing stale:

```text
Diet: vegan
Allergies: peanuts, shellfish
City: Bengaluru
Notes: Maya cooks for four people on Sundays and likes meals that take under 40 minutes. ...

User: Suggest a dinner for Sunday.
```

That is the whole pattern: save what you learn as it arrives, ask for what is true when you need it, and give the model a short, current context instead of the whole chat history.

The same calls exist in [Node.js](bindings/node/README.md) (`memory.set(...)`, `memory.get(...)`) and on the [command line](docs/QUICKSTART.md). When you need the source, the dispute or the reason behind a value, `memory.fact(...)` returns all of it.

## Give your coding agent a memory

A coding agent starts every session knowing nothing about the last one. The usual fix is a notes file that is loaded into every prompt and grows until it is in the way. `keptdb-mcp` gives the agent nine tools instead (`store`, `search`, `grep`, `read`, `fact`, `timeline`, `resolve`, `undo`, `forget`), and it looks up only what the task needs.

**1. Connect it.** Claude Code:

```bash
claude mcp add keptdb -- keptdb-mcp .keptdb/memory.db --model minishlab/potion-base-8M
```

Antigravity, Cursor, Claude Desktop and other MCP clients, in the client's MCP configuration:

```json
{
  "mcpServers": {
    "keptdb": {
      "command": "keptdb-mcp",
      "args": ["/path/to/project/.keptdb/memory.db", "--model", "minishlab/potion-base-8M"]
    }
  }
}
```

`--model` turns on search by meaning with a 30 MB model, downloaded once; without it search is by keyword. Add `--extract` (build with `--features model2vec,gliner`) to have stored notes read into facts in the background.

**2. Tell the agent to use it.** Put this in `CLAUDE.md`, `AGENTS.md` or your client's rules file:

```markdown
## Project memory

This project has a memory through the `keptdb` tools.

- At the start of a task, look things up before asking or guessing:
  `search` for notes, `fact` for a single current value.
- If the status is `not_recorded`, say so. Do not guess.
- When a decision is made or changes, store it: `store` with `name` and `text`
  for a note, or with `subject`, `attribute` and `value` for a value that can change.
  Always give `source`, and `trust: "user"` for what the user said.
```

**3. Work as usual.** A project then goes like this:

| Session | You say | The agent does | Next time |
|---|---|---|---|
| Monday | "Use SQLite, not Postgres. API on port 8787. We tried Redis for sessions and dropped it." | `store` three notes and the port as a fact | |
| Tuesday, new session | "Add a health check endpoint." | `fact api port` → `8787`; `search "sessions"` → the Redis note | It does not ask which port, and does not suggest Redis again |
| Thursday | "Move the API to 9090." | `store` the new port | `fact` returns `9090`; `timeline` still shows `8787` before it |
| Any day | "Which CI do we use?" | `fact` → `not_recorded` | It says it has no record instead of guessing |

**What it gets you, measured.** [bench/mcp_session.py](bench/mcp_session.py) replays a project like the one above through the real server: 30 project notes and 6 settings, over four sessions, each a fresh server process, so nothing carries over but the memory file.

| Measure | Result |
|---|---|
| Settings recalled in a new session | 6 of 6 |
| After two settings changed: current value returned | 2 of 2, with the earlier value still in the history |
| A setting that was never stored | `not_recorded` |
| Questions about the notes, right note first (half of them reworded) | 9 of 12; 10 of 12 in the top three |
| The same, without the embedding model | 5 of 12 |
| Text returned per question | about 120 tokens |
| The alternative: all 30 notes in one file, loaded every session | about 850 tokens, and growing with every note |
| Time per lookup | 0.1 ms |
| Server start | under 0.1 s |

This measures what the server gives an agent: whether the right thing comes back, how much text it costs, and how fast. It replays the tool calls a model would make. How often a given model chooses to make them is a separate question that depends on the model and on the instructions above; that has not been measured yet.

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
| [Mobile](docs/MOBILE.md) | Swift and Kotlin bindings: what works and what is not built yet |
| [Internals](docs/INTERNALS.md) | Crates, search, extraction, corrections, durability |
| [File format](docs/FORMAT.md) | Every table, readable with plain `sqlite3` |
| [Benchmarks](bench/README.md) | How the numbers were measured |

## Licence

Apache 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). KeptDB ships no model weights; the optional models are downloaded from Hugging Face under their own licences (`minishlab/potion-base-8M`, MIT; `fastino/gliner2-base-v1`, Apache 2.0).
