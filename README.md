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

## Build an app with it: a support assistant

A walk through a small app in Python. Each step shows the code, what it does, and what comes back. The whole file is [bindings/python/examples/support_assistant.py](bindings/python/examples/support_assistant.py); the outputs below are from running it.

**1. Open a memory file.** One file holds everything. The model is optional: it lets search match meaning, not only words.

```python
from keptdb import Memory

memory = Memory("support.db", model="minishlab/potion-base-8M")   # 30 MB, downloaded once
```

**2. Record what you know about a customer.** A fact is a subject, an attribute and a value, with the date it became true and where it came from. The first time you use an attribute you say whether a customer has `one` value for it or `many`.

```python
memory.store(subject="acme", attribute="plan", value="Pro", cardinality="one",
             definition="the subscription plan a customer is on",
             valid_from="2026-01-05", trust="tool", source="billing system")
memory.store(subject="acme", attribute="uses_integration", value="Slack", cardinality="many",
             definition="an integration the customer has turned on",
             valid_from="2026-01-05", trust="tool", source="billing system")
```

**3. Record changes the same way.** You never update or delete. You say the new thing, and the rules work out what it replaces.

```python
memory.store(subject="acme", attribute="plan", value="Enterprise",
             valid_from="2026-03-01", trust="tool", source="billing system")
memory.store(subject="acme", attribute="uses_integration", value="Jira",
             valid_from="2026-03-10", trust="user", source="chat with Dana, 10 March")

memory.fact("acme", "plan")["values"]               # ['Enterprise']       the upgrade replaced Pro
memory.fact("acme", "uses_integration")["values"]   # ['Slack', 'Jira']    a "many" attribute adds up
```

*Where this helps:* the assistant answers "what plan are they on?" with one value, not with every plan the customer has ever had.

**4. Ask about the past.** The old value was not deleted; it has an end date.

```python
memory.timeline("acme", "plan", at="2026-02-15")["values"]   # ['Pro']
```

*Where this helps:* a billing question such as "why was I charged the Pro price in February?" has an exact answer.

**5. Let a weak source disagree.** A scraped web page says the customer is on the free plan. It does not overwrite the billing system; the claim is kept as a dispute for a person to settle.

```python
memory.store(subject="acme", attribute="plan", value="Free",
             valid_from="2026-04-01", trust="web", source="a directory listing")

answer = memory.fact("acme", "plan")
answer["status"]        # 'conflicting'
answer["values"]        # ['Enterprise']      still believed
answer["disputed_by"]   # the 'Free' claim, with its source
```

*Where this helps:* bad data from a low-quality source cannot silently change what your assistant tells a customer. Trust runs `user` > `document` > `tool` > `web` and `agent`.

**6. Ask for something nobody recorded.**

```python
memory.fact("acme", "account_manager")["status"]   # 'not_recorded'
```

*Where this helps:* your code can tell "we do not know" from "we know", and the assistant can say so instead of inventing a name.

**7. Add help articles as documents.** Documents are split into passages, versioned, and searched by keyword first and by meaning when the words do not match.

```python
memory.store(name="help/exports", source="help centre",
             text="Reports can be exported as CSV or PDF from the Reports page.\n\n"
                  "Exports are limited to 10,000 rows on the Pro plan.")
memory.store(name="help/exports", source="help centre, April update",        # same name: a new version
             text="Reports can be exported as CSV or PDF from the Reports page.\n\n"
                  "Exports are limited to 50,000 rows on the Pro plan.")

memory.search("how many rows can I export")["results"][0]["text"]
# 'Exports are limited to 50,000 rows on the Pro plan.'     the current version
memory.read("help/exports", version=1)["text"]
# ...'Exports are limited to 10,000 rows on the Pro plan.'  the earlier one is still there
```

**8. Build the prompt.** Hand the language model the current facts with their sources, and only the passages that matter:

```text
Known about acme:
- plan = Enterprise (since 2026-03-01, from billing system)
- uses_integration = Slack (since 2026-01-05, from billing system)
- uses_integration = Jira (since 2026-03-10, from chat with Dana, 10 March)

Relevant help text:
- Exports are limited to 50,000 rows on the Pro plan.
```

That is the whole pattern: write what you learn as it arrives, ask for what is true when you need it, and pass the model a short, current, sourced context. The same calls exist in [Node.js](bindings/node/README.md) and on the [command line](docs/QUICKSTART.md).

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
| [Internals](docs/INTERNALS.md) | Crates, search, extraction, corrections, durability |
| [File format](docs/FORMAT.md) | Every table, readable with plain `sqlite3` |
| [Benchmarks](bench/README.md) | How the numbers were measured |

## Licence

Apache 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE). KeptDB ships no model weights; the optional models are downloaded from Hugging Face under their own licences (`minishlab/potion-base-8M`, MIT; `fastino/gliner2-base-v1`, Apache 2.0).
