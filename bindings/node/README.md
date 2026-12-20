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
| `context(request)` | For a request your language model will answer ("Help me find recipes for Maya"): everything known about the subject it names, and the notes that fit, as text for the prompt |
| `suggest(about)` | Questions the store can answer, narrowed by a subject or by what has been typed. `answer.suggest()` gives others about the same subject |
| `teach(wording, attribute)` | Teach `ask` a wording: `teach('eat', 'diet')`. `wordings()` lists them, `unteach` removes one |
| `set(..., { readFrom: 'src/config.ts' })` | A fact that a file states. It is read from the file before every answer; `probes()` lists them |
| `save(name, text, { files })` | A note, or a new version of it, linked to the files it describes. `stale()` lists notes whose files changed; `confirm(name)` clears one |
| `saveFile(path, { name })` | Store a PDF or a text file. A PDF is read page by page; `search(query).results` carry `page` |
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

## PDFs

```js
memory.saveFile('handbook.pdf')            // the document is named after the file

memory.find('paid leave')
// [ 'Leave\nEmployees receive 25 days of paid leave each year.' ]

const hit = memory.search('paid leave').results[0]
;[hit.item, hit.page]
// [ 'handbook.pdf', 2 ]
```

No model is needed. Only text inside the PDF is read: a scanned page is a picture and has none, and a file with no text at all throws.

## With your language model

KeptDB does not write replies; your language model does. `context` gives it
what is known first:

```js
const request = 'Help me find recipes based on Maya'
const known = memory.context(request)
// Known about maya:
// - allergy: peanuts
// - city: Pune
// - diet: vegan

const reply = await yourModel(known + '\n\nUser: ' + request)
```

It returns `''` when nothing is stored about the request, and needs no model.

## When to add the model

Nothing above needs a model. One optional embedding model (30 MB, downloaded
once, runs on the CPU) adds matching by meaning:

```js
const memory = new Memory('memory.db', { model: 'minishlab/potion-base-8M' })
```

The same data, opened both ways:

```js
memory.set('maya', 'diet', 'vegan', { since: '2026-03-02' })
memory.save('handbook', 'Office hours are 9 to 5.\n\nLunch is served at noon in the canteen.\n\nRefunds are paid within 14 days of a return.')

memory.find('when does the office open')[0]
// without a model: 'Office hours are 9 to 5.'   the words "office" and "hours" are close enough here
// with the model:  'Office hours are 9 to 5.'

memory.ask('What does maya eat?').answer
// without a model: "Not recorded as a fact about maya. Known about maya: diet."
// with the model:  "maya's diet is vegan, since 2026-03-02."
```

When the question uses the words that are stored, a model changes nothing.
When it uses other words ("eat" for diet), the model is what finds the answer.
Search over notes gains the most as the notes grow: on a 24-passage handbook,
reworded questions found the right passage first 8 times in 12 with the model
and 0 in 12 with keyword search.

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
