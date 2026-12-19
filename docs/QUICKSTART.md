# Quick start

Five minutes, no model downloads. You need Rust 1.89 or newer
(`rustup` from https://rustup.rs).

## 1. Install

From the repository folder:

```bash
cargo install --path crates/keptdb-cli
```

This builds the `keptdb` command; a first build takes under a minute. Everything lives in one file, here `demo.db`; delete it to
start over.

## 2. Store a fact

Say what kind of fact it is, once. `one` means a subject has a single value
at a time.

```bash
keptdb demo.db attr lives_in one "the city a person lives in"
keptdb demo.db put Asha lives_in Kochi --at 2024-01-10 --source "chat, January"
```

```
#1 Asha / lives_in = Kochi  [valid 2024-01-10 onward; trust user]
  rule: first value
```

## 3. See it get replaced

```bash
keptdb demo.db put Asha lives_in Pune --at 2025-06-01 --source "chat, June"
keptdb demo.db fact Asha lives_in
```

```
status: found
#2 Asha / lives_in = Pune  [valid 2025-06-01 onward; trust user]
```

The old value was not deleted. It has an end date, and you can ask about the past:

```bash
keptdb demo.db fact Asha lives_in --at 2024-08-01
```

```
status: found
#1 Asha / lives_in = Kochi  [valid 2024-01-10 to 2025-06-01; trust user]
```

## 4. Ask why

```bash
keptdb demo.db why 2
```

```
fact 2: Asha / lives_in = "Pune" (valid from 2025-06-01, trust user, source "chat, June", write 2)
  rule: replaced the previous value
  ended fact 1: "Kochi" (valid 2024-01-10 to 2025-06-01)
```

## 5. Ask for something it does not know

```bash
keptdb demo.db fact Asha works_at
```

```
status: not recorded
```

It says so instead of returning the nearest thing it has.

## 6. Let a weaker source disagree

```bash
keptdb demo.db put Asha lives_in Paris --at 2026-01-01 --trust web --source "a blog"
keptdb demo.db fact Asha lives_in
```

```
status: conflicting
#2 Asha / lives_in = Pune  [valid 2025-06-01 onward; trust user]
```

A web page cannot overrule what the user said. The claim is kept as a
dispute: `keptdb demo.db conflicts` lists it, and
`keptdb demo.db resolve 3 accept` or `resolve 3 keep` settles it.

## 7. Check the file

```bash
keptdb demo.db check
```

```
file sound: true
facts match the log: true
stored content intact: true
writes: 3
```

"Facts match the log" replays every write from the start and compares the
result with what is stored.

## 8. Ask in plain words

`ask` takes a question, works out who and what it is about and which date is
meant, and answers from the facts.

```console
$ keptdb memory.db ask "Is Maya vegan now?"
Yes. Maya's diet is vegan, since 2026-03-02 (Maya, in chat). On hold, not believed: keto (a guess).

$ keptdb memory.db ask "Where does Maya work?"
Not recorded as a fact about Maya. Known about Maya: diet.
```

It matches the attribute's name, a stored value, or a word from the
attribute's description. To have it understand other wordings too, install
with `--features model2vec` and add `--model minishlab/potion-base-8M`.
`--at 2026-06-01` sets the date taken as today.

When it does not understand a wording, teach it once:

```console
$ keptdb memory.db teach diet eat
learned: 'eat' means diet

$ keptdb memory.db ask "What does Maya eat?"
Maya's diet is vegan, since 2026-03-02 (Maya, in chat). On hold, not believed: keto (a guess).
```

`keptdb memory.db wordings` lists what was taught, and `unteach` removes one.

## Next

- **Documents with versions:** `keptdb demo.db store notes notes.txt`, edit
  the file, store it again, then `keptdb demo.db diff notes 1 2`.
- **Agents:** `keptdb-mcp` serves the same store to an agent over the Model
  Context Protocol, with search by meaning and automatic reading of documents
  into facts. See the README.
- **The file itself:** [FORMAT.md](FORMAT.md) describes every table.
- `keptdb` with no arguments lists every command.
