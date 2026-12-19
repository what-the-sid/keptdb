# Tutorial: an assistant that remembers you

A chat assistant forgets everything when the conversation ends. Here is the memory behind one that does not, in Python. Every output below comes from running [bindings/python/examples/assistant_memory.py](../bindings/python/examples/assistant_memory.py).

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

The same calls exist in [Node.js](../bindings/node/README.md) (`memory.set(...)`, `memory.get(...)`) and on the [command line](QUICKSTART.md). When you need the source, the dispute or the reason behind a value, `memory.fact(...)` returns all of it.
