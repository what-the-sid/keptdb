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

`set` is for something with one value at a time, `add` for something that
holds several; `remove` ends a value. Both take `{ since, source, trust }`. A
less trusted source cannot replace a more trusted one: its value is held, and
`fact(...)` reports `conflicting`.

Search matches keywords, or meaning when a model is given:

```js
const memory = new Memory('memory.db', { model: 'minishlab/potion-base-8M' }) // 30 MB, downloaded once
memory.save('handbook', 'Office hours are 9 to 5.\n\nLunch is at noon.')
memory.find('when does the office open')
```

For every detail (source, dispute, reason) use the nine agent tools, which
are also methods:
 `store`, `search`, `grep`, `read`,
`fact`, `timeline`, `resolve`, `undo`, `forget`. Each returns an object;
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
