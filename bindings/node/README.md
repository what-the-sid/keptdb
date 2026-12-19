# keptdb for Node.js

An embedded memory store that knows what is still true, what changed, and
what it does not know. One file, no server.

```js
const { Memory } = require('keptdb')

const memory = new Memory('memory.db')

memory.store({ subject: 'Asha', attribute: 'lives_in', value: 'Kochi',
               cardinality: 'one', definition: 'the city a person lives in',
               valid_from: '2024-01-10', trust: 'user', source: 'chat, January' })
memory.store({ subject: 'Asha', attribute: 'lives_in', value: 'Pune',
               valid_from: '2025-06-01', trust: 'user', source: 'chat, June' })

memory.fact('Asha', 'lives_in').values                          // ['Pune']
memory.timeline('Asha', 'lives_in', { at: '2024-08-01' }).values // ['Kochi']
memory.fact('Asha', 'works_at').status                          // 'not_recorded'
```

Documents are stored with versions and searched by keywords, or by meaning
when a model is given:

```js
const memory = new Memory('memory.db', { model: 'minishlab/potion-base-8M' }) // 30 MB, downloaded once
memory.store({ name: 'handbook', text: 'Office hours are 9 to 5.\n\nLunch is at noon.' })
memory.search('when does the office open').results
```

The methods are the nine agent tools: `store`, `search`, `grep`, `read`,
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
