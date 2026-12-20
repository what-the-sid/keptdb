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
| `context(request)` | For a request your language model will answer ("Help me find recipes for Maya"): everything known about the subject it names, and the notes that fit, as text for the prompt |
| `suggest(about="")` | Questions the store can answer, narrowed by a subject or by what has been typed. `answer.suggest()` gives others about the same subject |
| `set(..., read_from="src/config.ts")` | A fact that a file states. It is read from the file before every answer, so it follows the file; `probes()` lists them |
| `teach(wording, attribute)` | Teach `ask` a wording: `teach("boss", "manager")`. `wordings()` lists them, `unteach` removes one |
| `why(subject, attribute)` | In plain words: what is believed, on whose word, and what was not believed |
| `save(name, text)` | Store a document, or a new version of it |
| `save_file(path, name=None)` | Store a PDF or a text file. A PDF is read page by page; `search(query=...)` results carry `page` |
| `find(query, limit=5)` | The passages that best match, as text |
| `define(attribute, description, many=False)` | Optional: describe an attribute before using it |

`set` and `add` take `since` (a date), `source`, and `trust` (`user`,
`document`, `tool`, `web`, `agent`). A less trusted source cannot replace a
more trusted one: its value is held, and `fact(...)` reports `conflicting`.

## PDFs

```python
memory.save_file("handbook.pdf")           # the document is named after the file

memory.find("paid leave")
# ['Leave\nEmployees receive 25 days of paid leave each year.']

hit = memory.search(query="paid leave")["results"][0]
hit["item"], hit["page"]
# ('handbook.pdf', 2)
```

No model is needed. A heading stays with the paragraph under it. Saving the same file again adds a version only if its text changed, and `stale()` lists the document when the file on disk changes. Only text inside the PDF is read: a file of scanned pages raises `ValueError` ("no text found in this PDF"), and so does a photo or a PDF locked with a password.

## With your language model

KeptDB does not write replies; your language model does. `context` gives it
what is known first:

```python
memory.save("maya/notes", "Maya cooks for four people on Sundays and likes meals that take under 40 minutes.")

request = "Help me find recipes based on Maya"
known = memory.context(request)
# Known about maya:
# - allergy: peanuts
# - city: Pune
# Notes:
# - Note maya/notes: Maya cooks for four people on Sundays and likes meals that take under 40 minutes.

reply = your_model(known + "\n\nUser: " + request)
```

It returns `""` when nothing is stored about the request, and needs no model.

## When to add the model

Nothing above needs a model. One optional embedding model (30 MB, downloaded
once, runs on the CPU) adds matching by meaning:

```python
memory = Memory("memory.db", model="minishlab/potion-base-8M")
```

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
