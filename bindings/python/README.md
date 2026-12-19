# keptdb for Python

An embedded memory store that knows what is still true, what changed, and
what it does not know. One file, no server.

```python
from keptdb import Memory

memory = Memory("memory.db")

memory.set("maya", "city", "Kochi", since="2024-01-10")
memory.set("maya", "city", "Pune", since="2025-06-01")    # replaces Kochi
memory.add("maya", "allergy", "peanuts")                   # adds to a list

memory.get("maya", "city")                    # 'Pune'
memory.get("maya", "city", at="2024-08-01")   # 'Kochi'
memory.get("maya", "allergy")                 # ['peanuts']
memory.get("maya", "employer")                # None
memory.history("maya", "city")                # both values, with dates
```

No model is needed for any call in this table.

| Method | What it does |
|---|---|
| `set(subject, attribute, value)` | Save something that has one value at a time; a new value replaces the old one |
| `add(subject, attribute, value)` | Add to something that holds several values |
| `remove(subject, attribute, value)` | Say a value stopped being true |
| `get(subject, attribute, at=None)` | The value now or on a date: a value or `None`, or a list |
| `history(subject, attribute)` | Every value, with the dates it held |
| `ask(question)` | A plain question answered from the facts: text, with `.yes`, `.values`, `.status` |
| `answer.ask(question)` | A follow-up on an answer from `ask`, keeping its subject and attribute: `answer.ask("and in February?")` |
| `save(name, text, files=[...])` | A note about code, linked to the files it describes. `stale()` lists notes whose files changed; `confirm(name)` clears one |
| `suggest(about="")` | Questions the store can answer, narrowed by a subject or by what has been typed. `answer.suggest()` gives others about the same subject |
| `set(..., read_from="src/config.ts")` | A fact that a file states. It is read from the file before every answer, so it follows the file; `probes()` lists them |
| `teach(wording, attribute)` | Teach `ask` a wording: `teach("boss", "manager")`. `wordings()` lists them, `unteach` removes one |
| `why(subject, attribute)` | In plain words: what is believed, on whose word, and what was not believed |
| `save(name, text)` | Store a document, or a new version of it |
| `find(query, limit=5)` | The passages that best match, as text |
| `define(attribute, description, many=False)` | Optional: describe an attribute before using it |

`set` and `add` take `since` (a date), `source`, and `trust` (`user`,
`document`, `tool`, `web`, `agent`). A less trusted source cannot replace a
more trusted one: its value is held, and `fact(...)` reports `conflicting`.

Search matches the words in a note. An optional embedding model adds matching
by meaning, for `find` and for untaught wordings in `ask`:

```python
memory = Memory("memory.db", model="minishlab/potion-base-8M")   # 30 MB, downloaded once
memory.save("handbook", "Office hours are 9 to 5.\n\nLunch is at noon.")
memory.find("when does the office open")
```

For every detail (source, dispute, reason) use the ten agent tools, which
are also methods: `store`, `search`, `grep`, `read`, `fact`, `ask`, `timeline`,
`resolve`, `undo`, `forget`. Each returns a dict; lookups carry a `status`
(`found`, `not_recorded`, `conflicting`, `weak_match`). A refused request
raises `ValueError` with a message that says what to do.

A full example: [examples/assistant_memory.py](examples/assistant_memory.py).

Not in this package yet: reading documents into facts automatically. That
needs a 830 MB model and is available through the `keptdb-mcp` server.

## Build from source

```bash
pip install maturin
cd bindings/python
maturin build --release
pip install target/wheels/keptdb-*.whl
```
