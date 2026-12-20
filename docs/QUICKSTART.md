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
attribute's description. No model is involved. `--at 2026-06-01` sets the
date taken as today.

When it does not understand a wording, teach it once:

```console
$ keptdb memory.db teach diet eat
learned: 'eat' means diet

$ keptdb memory.db ask "What does Maya eat?"
Maya's diet is vegan, since 2026-03-02 (Maya, in chat). On hold, not believed: keto (a guess).
```

`keptdb memory.db wordings` lists what was taught, and `unteach` removes one.
### When a model helps

Everything so far used no model. One optional 30 MB model makes `ask`
understand wordings nobody taught it. Install with it once:

```bash
cargo install --path crates/keptdb-cli --features model2vec
```

Then add `--model` to a command. The same question, both ways, before any
teaching:

```console
$ keptdb memory.db ask "What does Maya eat?"
Not recorded as a fact about Maya. Known about Maya: diet.

$ keptdb memory.db ask "What does Maya eat?" --model minishlab/potion-base-8M
Maya's diet is vegan, since 2026-03-02 (Maya, in chat).
```

Use it when people will ask in words you cannot predict, or when you store
notes and want them found by meaning. If a few wordings cover your case,
`teach` does the job with no model.

## 9. Gather what is known for a request

Some requests are not lookups. "Help me find recipes based on Maya" needs a
language model to write the reply. `context` prints what that model should
be told first:

```console
$ keptdb memory.db context Help me find recipes based on Maya
Known about Maya:
- allergy: peanuts
- diet: vegan
- Unconfirmed, do not rely on it: diet keto (she opened a keto recipe)
Notes:
- Note maya/notes: Maya cooks for four people on Sundays and likes meals that take under 40 minutes.
```

Put that text in front of the request in your prompt. It prints nothing when
nothing is stored about the request.

## 10. See what can be asked

`suggest` lists questions the store can answer. Give it what someone has
typed so far and it narrows them.

```console
$ keptdb demo.db suggest
What is Asha's lives in?

$ keptdb memory.db suggest maya d
What is Maya's diet?
```

Each question is checked with `ask` before it is listed, so none comes back
"not recorded". The wording follows the attribute's name, so a name like
`city` reads better than `lives_in`.

## 11. Keep a fact in step with a file

Some facts are copies of what a file says. Point the fact at the file, and it
is read from there before every answer.

```console
$ cat src/config.ts
export const PORT = 8080;

$ keptdb demo.db attr api_port one "the port the API listens on"
$ keptdb demo.db put orion api_port 8080
$ keptdb demo.db probe orion api_port src/config.ts
orion api_port is now read from src/config.ts with the pattern: \bexport\s*const\s*PORT\s*=\s*(-?\d+(?:\.\d+)?)
```

Edit the file to say `9090`, then ask:

```console
$ keptdb demo.db fact orion api_port
orion api_port: src/config.ts now says 9090 (was 8080)
status: found
#5 orion / api_port = 9090  [valid 2026-12-19 onward; trust user]
```

The old value stays in `history`. If the line is renamed or the file deleted,
the last value is kept and a warning says it could not be checked.
`keptdb demo.db probes` lists these facts and `unprobe` stops reading one.

## 12. Store a PDF

`store` takes a PDF as well as a text file. This one is the three-page sample
in the repository:

```bash
keptdb demo.db store handbook tests/data/handbook.pdf
```

```text
handbook: version 1 (5 passages, 5 new)
read 3 pages
linked to: tests/data/handbook.pdf
```

`find` returns the passages that match, with the document and the page:

```bash
keptdb demo.db find paid leave
```

```text
handbook, page 2: Leave
Employees receive 25 days of paid leave each year.
```

The heading "Leave" is kept with the paragraph under it. Only text inside the
PDF is read: a scanned page is a picture, and `store` reports how many pages
had none. Because the file is linked, `keptdb demo.db stale` lists the
document after the PDF changes, and storing it again adds version 2.

## Next

- **Documents with versions:** `keptdb demo.db store notes notes.txt`, edit
  the file, store it again, then `keptdb demo.db diff notes 1 2`.
- **Notes about code:** `store notes/x notes.txt` links a note to the files
  it names; `stale` lists notes whose files changed since.
- **Agents:** `keptdb-mcp` serves the same store to an agent over the Model
  Context Protocol, and `brief`, `recall` and `hooks` deliver memory to a
  session without being asked. See the [agent guide](AGENTS.md).
- **The file itself:** [FORMAT.md](FORMAT.md) describes every table.
- `keptdb` with no arguments lists every command.
