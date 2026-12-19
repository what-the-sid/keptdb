# keptdb for Python

An embedded memory store that knows what is still true, what changed, and
what it does not know. One file, no server.

```python
from keptdb import Memory

memory = Memory("memory.db")

memory.store(subject="Asha", attribute="lives_in", value="Kochi",
             cardinality="one", definition="the city a person lives in",
             valid_from="2024-01-10", trust="user", source="chat, January")
memory.store(subject="Asha", attribute="lives_in", value="Pune",
             valid_from="2025-06-01", trust="user", source="chat, June")

memory.fact("Asha", "lives_in")["values"]                         # ['Pune']
memory.timeline("Asha", "lives_in", at="2024-08-01")["values"]   # ['Kochi']
memory.fact("Asha", "works_at")["status"]                         # 'not_recorded'
```

Documents are stored with versions and searched by keywords, or by meaning
when a model is given:

```python
memory = Memory("memory.db", model="minishlab/potion-base-8M")   # 30 MB, downloaded once
memory.store(name="handbook", text="Office hours are 9 to 5.\n\nLunch is at noon.")
memory.search("when does the office open")["results"]
```

The methods are the nine agent tools: `store`, `search`, `grep`, `read`,
`fact`, `timeline`, `resolve`, `undo`, `forget`. Each returns a dict; lookups
carry a `status` (`found`, `not_recorded`, `conflicting`, `weak_match`). A
refused request raises `ValueError` with a message that says what to do.

Not in this package yet: reading documents into facts automatically. That
needs a 830 MB model and is available through the `keptdb-mcp` server.

## Build from source

```bash
pip install maturin
cd bindings/python
maturin build --release
pip install target/wheels/keptdb-*.whl
```
