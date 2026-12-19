# keptdb for Node.js

An embedded memory store that knows what is still true, what changed, and
what it does not know. One file, no server.

```js
const { Memory } = require('keptdb')

const memory = new Memory('memory.db')

memory.set('maya', 'city', 'Kochi', { since: '2024-01-10' })
memory.set('maya', 'city', 'Pune', { since: '2025-06-01' })   // replaces Kochi
memory.add('maya', 'allergy', 'peanuts')                       // adds to a list

memory.get('maya', 'city')                         // 'Pune'
memory.get('maya', 'city', { at: '2024-08-01' })   // 'Kochi'
memory.get('maya', 'allergy')                      // ['peanuts']
memory.get('maya', 'employer')                     // null
memory.history('maya', 'city')                     // both values, with dates
```

No model is needed for any of this, or for `ask` below.

| Method | What it does |
|---|---|
| `set(subject, attribute, value)` | Save something that has one value at a time; a new value replaces the old one |
| `add(subject, attribute, value)` | Add to something that holds several values |
| `remove(subject, attribute, value)` | Say a value stopped being true |
| `get(subject, attribute, { at })` | The value now or on a date: a value or `null`, or an array |
| `history(subject, attribute)` | Every value, with the dates it held |
| `ask(question)` | A plain question answered from the facts: `.answer`, `.yes`, `.values`, `.status` |
| `answer.ask(question)` | A follow-up that keeps the subject and attribute: `answer.ask('and in February?')` |
| `suggest(about)` | Questions the store can answer, narrowed by a subject or by what has been typed. `answer.suggest()` gives others about the same subject |
| `teach(wording, attribute)` | Teach `ask` a wording: `teach('eat', 'diet')`. `wordings()` lists them, `unteach` removes one |
| `set(..., { readFrom: 'src/config.ts' })` | A fact that a file states. It is read from the file before every answer; `probes()` lists them |
| `save(name, text, { files })` | A note, or a new version of it, linked to the files it describes. `stale()` lists notes whose files changed; `confirm(name)` clears one |
| `find(query)` | The passages that best match, as text |

```js
memory.set('maya', 'diet', 'vegetarian', { since: '2026-01-10' })
memory.set('maya', 'diet', 'vegan', { since: '2026-03-02' })

const answer = memory.ask('Is maya vegan now?')
answer.answer                          // "Yes. maya's diet is vegan, since 2026-03-02."
answer.yes                             // true
answer.ask('and in February?').answer  // "maya's diet was vegetarian, from 2026-01-10 to 2026-03-02."
answer.suggest()                       // ["What is maya's allergy?", "What is maya's city?"]

memory.ask('What does maya eat?').answer   // "Not recorded as a fact about maya. Known about maya: allergy, city, diet."
memory.teach('eat', 'diet')
memory.ask('What does maya eat?').answer   // "maya's diet is vegan, since 2026-03-02."
```

`set` is for something with one value at a time, `add` for something that
holds several; `remove` ends a value. Both take `{ since, source, trust }`. A
less trusted source cannot replace a more trusted one: its value is held, and
`fact(...)` reports `conflicting`.

Search matches the words in a note. An optional embedding model adds matching
by meaning, for `find` and for untaught wordings in `ask`:

```js
const memory = new Memory('memory.db', { model: 'minishlab/potion-base-8M' }) // 30 MB, downloaded once
memory.save('handbook', 'Office hours are 9 to 5.\n\nLunch is at noon.')
memory.find('when does the office open')
```

For every detail (source, dispute, reason) use the ten agent tools, which
are also methods:
`store`, `search`, `grep`, `read`,
`fact`, `ask`, `timeline`, `resolve`, `undo`, `forget`. Each returns an object;
lookups carry a `status` (`found`, `not_recorded`, `conflicting`,
`weak_match`). A refused request throws an `Error` whose message says what to
do. Calls are synchronous and block the event loop for their duration, which
is under a millisecond for facts and keyword search.

Not in this package yet: reading documents into facts automatically, and
prebuilt binaries. For now the native module is built on your machine.

## Build from source

Needs Rust 1.89 or newer.

```bash
cd bindings/node
npm run build
npm test
```
