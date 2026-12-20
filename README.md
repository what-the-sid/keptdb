# KeptDB

**Memory for AI apps. Tell it things, ask it questions, and it knows what is still true.**

```python
from keptdb import Memory

memory = Memory("memory.db")   # one file. No server, no model, no API key

# What your assistant learns about Maya, in the order it arrives:
memory.set("Maya", "diet", "vegetarian",  since="2026-01-10", source="Maya, in chat")
memory.set("Maya", "diet", "vegan",       since="2026-03-02", source="Maya, in chat")
memory.set("Maya", "diet", "pescatarian", since="2026-02-01", source="Maya, in chat")   # late news about February
memory.set("Maya", "diet", "keto",        since="2026-04-01", source="she opened a keto recipe",
           trust="agent")                                                               # the model's guess
```

Now ask, in plain words:

```python
memory.ask("Is Maya vegan now?")
# Yes. Maya's diet is vegan, since 2026-03-02 (Maya, in chat).
# On hold, not believed: keto (she opened a keto recipe).

memory.ask("What was Maya's diet in February?")
# Maya's diet was pescatarian, from 2026-02-01 to 2026-03-02 (Maya, in chat).

memory.ask("Where does Maya work?")
# Not recorded as a fact about Maya. Known about Maya: diet.
```

No query language and no model of any kind: everything above runs with nothing downloaded. Answers come back in a fraction of a millisecond, from one file inside your app, offline.

Look at what it had to get right. The last thing written was a guess ("keto"), and it did not win. The February detail arrived in April, and it was filed in February. Nobody mentioned where Maya works, and it said so instead of inventing an answer.

| The same four messages, in | "What does Maya eat?" |
|---|---|
| A database table, newest row wins | **keto**, the model's guess |
| Text search over the chat history | all four sentences; the model has to pick |
| **KeptDB** | **vegan**, with the reason |

## Could I build this on a plain database?

Yes. KeptDB is built on SQLite, and none of this is magic. It is the part you would have to write, and get right, on top of the database:

| You would write | KeptDB does |
|---|---|
| What happens when a new value arrives for something that has one value | The old value gets an end date; nothing is deleted |
| What happens when news about the past arrives late | It is placed by the date it was true, not the date it was written |
| What happens when sources disagree | A weaker source (`agent`, `web`) cannot replace a stronger one (`user`, `document`, `tool`); its claim is held until someone settles it |
| A record of why each value is believed, and a way to take a write back | Every write is logged with its source and the rule applied; any write can be undone |
| Turning a plain question into the right lookup | `ask` finds the subject, the attribute and the date in the question, with no language model |
| Noticing that a note about code is stale | A note is linked to the files it names; when one changes or is deleted, the note comes back marked "may be out of date" |
| Keeping a fact about code correct after the code changes | A fact can be read from the file that states it; when the file changes, the new value is recorded and the old one becomes history |
| A way for a model to know that something is not known | Lookups return `found`, `not_recorded` or `conflicting` |
| Search over notes and documents, by meaning, with versions | Built in, in the same file, with no vector database |
| Tools so an AI agent can use all of it | A ready server for Claude Code, Cursor and other MCP clients |

If your app only needs the latest value of a setting, use a plain table. KeptDB is for memory that changes, comes from several sources, and has to be trusted by a model.

It is a library, like SQLite: one file inside your app. No server, no GPU, no API key, and it works offline.

## The calls

**`ask`** answers a question in plain words. It is also a command (`keptdb memory.db ask "Is Maya vegan now?"`) and a tool for agents. It works out who the question is about, what is being asked, and which date is meant, then reads the answer from the facts. The result is text, with the details attached:

```python
answer = memory.ask("Is Maya vegan now?")

answer.yes       # True
answer.values    # ['vegan']
answer.status    # 'conflicting'   because a guess is on hold against it
```

It understands "now", "in February", "on 2026-02-15", "last year" and yes-or-no questions. It finds what is being asked from the attribute's name, a stored value, or a wording you taught it. If it cannot tell what you mean, it says what it does know instead of guessing. It answers direct questions about one thing; it does not reason across several facts.

**Follow-up questions** keep the context. Ask the answer, not the memory, and it remembers who and what you were talking about:

```python
memory.add("Maya", "allergy", "peanuts", since="2026-01-10", source="Maya, in chat")

answer = memory.ask("Is Maya vegan now?")
# Yes. Maya's diet is vegan, since 2026-03-02 (Maya, in chat). ...

then = answer.ask("and in February?")             # still Maya, still her diet
# Maya's diet was pescatarian, from 2026-02-01 to 2026-03-02 (Maya, in chat).

then.ask("what about her allergies?")             # still Maya
# Maya's allergy is peanuts, since 2026-01-10 (Maya, in chat).
```

Each answer carries only a subject and an attribute forward, so a chain stays as exact as a single question. Naming someone or something new moves the conversation on to it.

**`suggest`** lists questions the store can answer, for a search box that completes as someone types, or for "you could also ask" under an answer. Each one is checked with `ask` before it is offered, so none comes back "not recorded":

```python
memory.suggest()                      # ["What is Maya's city?", "What is Maya's allergy?", "What is Maya's diet?"]
memory.suggest("what is maya's d")    # ["What is Maya's diet?"]

answer = memory.ask("Is Maya vegan now?")
answer.suggest()                      # ["What is Maya's city?", "What is Maya's allergy?"]
```

**`teach`** fixes a wording `ask` did not understand. It learns it once, for every subject, as an ordinary record you can list and remove:

```python
memory.ask("Who is Arjun's boss?")      # Not recorded as a fact about Arjun Rao. Known about Arjun Rao: manager.
memory.teach("boss", "manager")
memory.ask("Who is Arjun's boss?")      # Arjun Rao's manager is Leela, since 2025-01-01.
```

**`get`, `history` and `why`** are the exact versions, for code:

```python
memory.get("Maya", "diet")                   # 'vegan'
memory.get("Maya", "diet", at="2026-02-15")  # 'pescatarian'
memory.get("Maya", "employer")               # None

memory.history("Maya", "diet")
# vegetarian    2026-01-10 → 2026-02-01
# pescatarian   2026-02-01 → 2026-03-02
# vegan         2026-03-02 → still true

print(memory.why("Maya", "diet"))
# vegan: since 2026-03-02, from user (Maya, in chat)
# not believed: keto, from agent (she opened a keto recipe): lower trust than the fact it disputes
```


**`set` and `add`.** Some things have one value at a time and some have several. You say which by the call you use.

```python
memory.set("Maya", "city", "Bengaluru")      # one at a time: a new value replaces it
memory.add("Maya", "allergy", "peanuts")     # several: a new value joins the list
memory.add("Maya", "allergy", "shellfish")

memory.get("Maya", "allergy")                # ['peanuts', 'shellfish']
```

Both take `since` (when it became true), `source`, and `trust`: `user`, `document`, `tool`, `web` or `agent`.

**`save` and `find`.** For everything that is not a fact: notes and documents, found by meaning and not only by matching words. `ask` looks here too when no fact fits.

```python
memory.save("maya/notes", "Maya cooks for four on Sundays and likes meals under 40 minutes.")

memory.find("how long should a recipe take")
# ['Maya cooks for four on Sundays and likes meals under 40 minutes.']
```

**`save_file`.** A PDF goes in the same way. Its text is read page by page, so a result can say which page it came from.

```python
memory.save_file("handbook.pdf")

memory.find("paid leave")
# ['Leave\nEmployees receive 25 days of paid leave each year.']

hit = memory.search(query="paid leave")["results"][0]
hit["item"], hit["page"]
# ('handbook.pdf', 2)
```

A heading stays with the paragraph under it, which is why the result starts with "Leave". Saving the file again adds a new version only if its text changed, and `memory.stale()` lists the document once the file on disk has been edited. This needs no model and no download.

Only text that is inside the PDF is read. A scanned page is a picture and has no text, and photos are not read at all; `save_file` says so instead of storing nothing quietly.

## What about "help me find recipes for Maya"?

Writing recipes takes a language model: Claude, GPT, or one running locally. KeptDB is not a language model and does not replace yours. It is what your model reads first, so that it does not guess, and does not use what is out of date.

`context` takes the request and returns what is stored that bears on it:

```python
memory.add("Maya", "allergy", "peanuts", source="Maya, in chat")
memory.save("maya/notes", "Maya cooks for four people on Sundays and likes meals that take under 40 minutes.\n\n"
                          "She is training for a half marathon in October.")

request = "Help me find recipes based on Maya"
known = memory.context(request)
# Known about Maya:
# - allergy: peanuts
# - diet: vegan
# - Unconfirmed, do not rely on it: diet keto (she opened a keto recipe)
# Notes:
# - Note maya/notes: Maya cooks for four people on Sundays and likes meals that take under 40 minutes.
# - Note maya/notes: She is training for a half marathon in October.

reply = your_model(known + "\n\nUser: " + request)    # your language model writes the recipes
```

Your model now knows she is vegan, allergic to peanuts, cooks for four, and that "keto" was only a guess. KeptDB found Maya in the request and gathered this in under a millisecond, with no model of its own.

So there are three different things called a model here:

| | What it does | Needed? |
|---|---|---|
| Your language model | Writes the reply: recipes, summaries, code | Yours to choose. KeptDB never calls it |
| KeptDB's embedding model, 30 MB | Matches a question to stored words when the wording differs | Optional. See below |
| KeptDB's reading model, 830 MB | Turns free text into facts automatically | Optional and off unless asked for. About one fact in six is wrong |

## Do I need a model inside KeptDB?

No. Everything on this page so far runs with nothing downloaded.

There is one optional add-on worth knowing: a small embedding model (30 MB, downloaded once, runs on the CPU). It does one thing, which is matching by meaning when the words differ.

| | Without a model | With `model="minishlab/potion-base-8M"` |
|---|---|---|
| Saving facts, history, trust, disputes, undo | Yes | Same |
| `ask` when the question uses the attribute's name or a stored value ("Is Maya vegan now?") | Yes | Same |
| `ask` with a different wording ("What does Maya eat?" for `diet`) | After `teach("eat", "diet")` | Yes, untaught |
| `find` in notes | By the words in the note | Also by meaning |
| `context`, `suggest`, facts read from files, notes linked to files, hooks | Yes | Same |

Start without it. Adding it later is one argument, and notes saved earlier are searchable by meaning straight away:

```python
memory = Memory("memory.db", model="minishlab/potion-base-8M")
```

### When the model is worth it

The same data, opened both ways:

```python
memory.set("Maya", "diet", "vegan", since="2026-03-02", source="Maya, in chat")
memory.save("handbook", "Office hours are 9 to 5.\n\n"
                        "Lunch is served at noon in the canteen.\n\n"
                        "Refunds are paid within 14 days of a return.\n\n"
                        "The wifi password is changed on the first Monday of each month.")
```

| You call | Without a model | With the model |
|---|---|---|
| `ask("What is Maya's diet?")` | Maya's diet is vegan, since 2026-03-02 | The same |
| `ask("What does Maya eat?")` | Not recorded as a fact about Maya. Known about Maya: diet. | Maya's diet is vegan, since 2026-03-02 |
| `find("refunds")` | Refunds are paid within 14 days of a return. | The same |
| `find("when does the office open")` | The wifi password passage, which is wrong, marked `weak_match`: a guess | Office hours are 9 to 5., marked `found` |
| `find("how long until I get my money back")` | The refunds passage, marked `weak_match`: a guess | The refunds passage, marked `found` |

`find` returns the text; `search(query=...)["status"]` gives the mark. A `weak_match` is a lead to check, not an answer, so without a model KeptDB tells you when it is guessing.

The pattern: when the question uses the words that are stored, a model changes nothing. When it uses other words ("eat" for diet, "open" for office hours), the model is what finds the answer.

**Use the model when:**

- You save notes or documents and people search them in their own words. This is where it helps most.
- Users type free questions and you cannot know their wording ahead of time.
- A coding agent should be reminded of a note that fits the task, not only one that shares its words.

**Skip it when:**

- You only save and read facts (`set`, `get`, `history`), or your own code writes the questions.
- A handful of wordings cover your users: `teach("eat", "diet")` fixes one for good, with no model.
- Every megabyte or millisecond counts: the model adds 30 MB on disk and about 60 ms to start-up.

It is a small model, not a mind. "Where is Maya based?" is still not matched to `city` with it; teach that one.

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
cargo install --git https://github.com/what-the-sid/keptdb keptdb-mcp
```

```bash
claude mcp add keptdb -- keptdb-mcp .keptdb/memory.db
```

That is the whole setup, with no model. To also find notes by meaning, install with `--features model2vec` and add `--model minishlab/potion-base-8M` to the second command.

Now tell the agent "we use SQLite, the API is on port 8787". Next week, in a new session, it looks that up instead of asking you again.

Agents rarely look things up unless prompted, so there are two hook commands that deliver memory without being asked. `brief` gives a new session what is currently true in about 400 tokens. `recall` checks each message you send and adds what is stored about it, or stays silent:

```text
You:    switch orion to a different database driver
Added:  orion's database is Postgres, since 2026-10-01 (user).
        On hold, not believed: MySQL (agent guess from a config file).
```

`keptdb .keptdb/memory.db hooks` prints the settings for Claude Code. See the [agent guide](docs/AGENTS.md).

We replayed a four-session project through the server to see what an agent gets back:

| | Result |
|---|---|
| Settings remembered in a new session | 6 of 6 |
| Settings that changed: current value returned | 2 of 2, old value still in the history |
| Right note found first | 9 of 12 questions with the optional model, 5 of 12 without |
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

| Plain questions with `ask`, 61 questions over four subjects and some notes | |
|---|---|
| Answered correctly | 53 |
| Answered wrongly | 0 |
| Declined ("not recorded" or "closest note") when an answer existed | 8 |
| Time per question | 0.1 ms |

The 8 it declined were rewordings too far from the stored names, such as "who is Arjun's boss?" for an attribute called `manager`. Teaching those wordings once (`memory.teach("boss", "manager")`) brought the reworded questions from 4 of 14 to 14 of 14 with no model at all. The matching thresholds were tuned on this same set, so treat it as a demonstration, not a benchmark.

The `ask` and file rows above use no model. The two rows below that compare with keyword search do use the optional ones.

| Question | Keyword search | KeptDB |
|---|---|---|
| 40 chat messages where things change, then "what is the current value?" | 59% correct | **83% correct** |
| Find a note when the question uses different words | 0 of 12 | **8 of 12** |

| Speed and size | |
|---|---|
| Looking up a fact | 0.1 ms |
| Searching 1,000,000 passages | 2.3 ms |
| Saving, safely flushed to disk | 243 per second (8,486 in fast mode) |
| Size | 12 MB program, 30 MB optional model, about 80 MB of memory |

| A project changed in 12 steps (edits, a branch switch and back, a rename, deleted files), 3 facts checked after each | Plain facts | Facts read from files |
|---|---|---|
| Right | 12 of 36 | **30 of 36** |
| Wrong, with a warning | 0 | 6 |
| Wrong, with no warning | 24 | **0** |

The 6 warnings are the rename and the deleted files, where the value can no longer be read and KeptDB says so instead of guessing. Of 33 checks, 20 were skipped because the file had not changed and 5 reused an earlier reading of the same content (the branch switch).

| PDFs: five files, 200 pages, 60,155 words | |
|---|---|
| Words a reference tool (`pdftotext`) reads that KeptDB stores | 98.6% |
| Storing a 158-page manual (1,451 passages) | 0.3 s |
| Added to the program by PDF reading | 1.7 MB |

Three of the five files score 99.7% or more. The other two, typeset in 1994, score 93%: the file leaves out the space between some words, so they are stored run together.

These are small test sets of our own, good for showing that the parts work. KeptDB has not yet been run on public benchmarks. Method and raw output: [bench/README.md](bench/README.md).

## Status

Version 0.1, for desktops and servers. Be aware:

- **Facts you save yourself are exact.** Turning free text into facts automatically is optional and imperfect: about one in six is wrong.
- **PDFs are read as text.** Scanned pages and photos are not read, tables lose their columns, and a PDF locked with a password is refused.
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
