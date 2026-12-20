# Give your coding agent a memory

A coding agent starts every session knowing nothing about the last one. The usual fix is a notes file that is loaded into every prompt and grows until it is in the way. `keptdb-mcp` gives the agent ten tools instead (`store`, `search`, `grep`, `read`, `fact`, `ask`, `timeline`, `resolve`, `undo`, `forget`), and it looks up only what the task needs.

**1. Install and connect it.**

```bash
cargo install --git https://github.com/what-the-sid/keptdb keptdb-mcp
```

Claude Code:

```bash
claude mcp add keptdb -- keptdb-mcp .keptdb/memory.db
```

No model is needed. Facts, history, `ask`, the hooks and the file checks all work this way, and notes are found by their words.

**When to add the model.** Add it if the agent stores notes (decisions, dead ends, how things work) and should find them when the task is worded differently. Install with `--features model2vec` and add `--model minishlab/potion-base-8M` (30 MB, downloaded once):

```bash
claude mcp add keptdb -- keptdb-mcp .keptdb/memory.db --model minishlab/potion-base-8M
```

What changes, on a project with a handbook note saying "Office hours are 9 to 5.":

| | Without a model | With the model |
|---|---|---|
| You type "what time does the office open" | `recall` adds nothing: no note shares those words | `recall` adds: Note handbook: Office hours are 9 to 5. |
| 12 questions about 30 project notes, half reworded | Right note first for 5 | Right note first for 9 |
| Settings such as the port or the test runner | Recalled, 6 of 6 | The same |
| Server start | 15 ms | 74 ms |

If the project memory is mostly settings and facts, leave the model out. If it is mostly notes, add it.

Antigravity, Cursor, Claude Desktop and other MCP clients, in the client's MCP configuration:

```json
{
  "mcpServers": {
    "keptdb": {
      "command": "keptdb-mcp",
      "args": ["/path/to/project/.keptdb/memory.db"]
    }
  }
}
```

Add `--extract` (build with `--features model2vec,gliner`) to have stored notes read into facts in the background.

**2. Tell the agent to use it.** Put this in `CLAUDE.md`, `AGENTS.md` or your client's rules file:

```markdown
## Project memory

This project has a memory through the `keptdb` tools.

- At the start of a task, look things up before asking or guessing:
  `search` for notes, `fact` for a single current value.
- If the status is `not_recorded`, say so. Do not guess.
- When a decision is made or changes, store it: `store` with `name` and `text`
  for a note, or with `subject`, `attribute` and `value` for a value that can change.
  Always give `source`, and `trust: "user"` for what the user said.
```

**Make it automatic with hooks.** Agents rarely call a memory tool unless something prompts them to, so a memory that waits to be asked is mostly not read. Hooks fix that: the client runs a command at fixed moments and puts its output in front of the model. KeptDB has two commands made for this.

`keptdb .keptdb/memory.db brief` runs when a session starts. It prints what is true now, what is disputed and which notes exist, within 1,600 characters (about 400 tokens; `--budget` changes it):

```text
Project memory (keptdb). Recorded earlier; check against the code before relying on a detail.
Disputed: orion database is Postgres (user), but agent guess from a config file says MySQL. Not settled.
orion: api_port = 8080; database = Postgres; package_manager = pnpm; test_runner = Vitest
Notes: notes/decisions
For history, reasons or a note's text, use the keptdb tools (ask, read, timeline).
```

`keptdb .keptdb/memory.db recall` runs on each message you send. It looks the message up and prints what is stored about it, or nothing:

| You type | Added to the message |
|---|---|
| "bump the orion test runner config to run in parallel" | orion's test runner is Vitest, since 2026-12-10 (user, session 2026-12-10). |
| "switch orion to a different database driver" | orion's database is Postgres, since 2026-10-01 (user). On hold, not believed: MySQL (agent guess from a config file). |
| "the csv export is failing for big customers, fix it" | Note notes/decisions: The CSV export times out above 50,000 rows; it must be paginated. |
| "rename the variable foo to bar in utils.ts" | nothing |
| "thanks, looks good" | nothing |

Silence is the usual result, on purpose: text that does not help makes a model worse. A fact is added only when the message names a stored subject and something recorded about it. A note is added only when it is close in meaning, which needs `--model`; without a model only the facts are recalled. At most 800 characters are added, and only the start of a long message is read.

For Claude Code, print the settings and put them in `.claude/settings.json`:

```bash
keptdb .keptdb/memory.db hooks
```

Add `--model minishlab/potion-base-8M` if you use the optional model, so `recall` can also bring back notes.

Both commands print nothing and succeed when the memory file does not exist or anything goes wrong, so they cannot block a session. On the sample project above, `recall` with the model took 36 ms a message and `brief` 3 ms. Other clients with command hooks can run the same two commands; `recall` takes the message as words, as plain text on standard input, or as JSON with a `prompt` field.

This has been checked against Claude Code's documented hook format and run by hand with that input. It has not yet been measured inside live agent sessions.

**Facts that follow the code.** Some facts are copies of something a file already says: a port, a version, the name of the test runner. Tell KeptDB which file, and it reads the value from there before every answer.

```python
memory.set("orion", "api_port", 8080, read_from="src/config.ts")

# Later, someone edits the file to say PORT = 9090.
memory.get("orion", "api_port")              # '9090'
memory.history("orion", "api_port")          # 8080, then 9090, each with its date
```

An agent does the same with the `store` tool's `read_from` field; on the command line it is `keptdb <file> probe orion api_port src/config.ts`.

How it works, with no language model:

- **Finding the value.** KeptDB looks for the value in the file. It must appear exactly once. The words before it on that line (`export const PORT =`) become the pattern, so the same place is found after the value changes. If the value appears twice or not at all, nothing is guessed: give a pattern yourself, `read_from=("src/config.ts", r"PORT = (\d+)")`.
- **When the file changes.** The new value is recorded as a fact from that moment, with the source "read from src/config.ts". The old value is ended, not deleted. The file speaks with the trust of whoever pointed at it.
- **When it cannot be read.** If the file is deleted or the line is rewritten so the pattern no longer fits, the last value is kept and every answer carries `could_not_check` with the reason. It recovers by itself if the line comes back.
- **Cost.** What a pattern read is remembered by the file's content, not by the time. An unchanged file is not parsed. Switching to another branch and back reuses the earlier readings.

Limits: one value per fact; the file is matched as text, so a constant that is renamed needs a new pattern; files above 4 MB are not read.

**PDFs.** The `store` tool takes `file` in place of `text`, so an agent can put a specification or a manual into memory without reading it into the conversation first:

```text
store { "file": "docs/handbook.pdf", "source": "HR" }
→ { "stored": "document", "name": "handbook.pdf", "pages": 3, "passages": 5, "version": 1, "linked_files": ["docs/handbook.pdf"] }

search { "query": "paid leave" }
→ { "status": "found", "results": [{ "item": "handbook.pdf", "page": 2, "text": "Leave\nEmployees receive 25 days of paid leave each year." }] }
```

The page number lets the agent cite where an answer came from. A page with no text (a scan) is listed under `pages_without_text`, and a PDF with no text at all is refused with that reason. The file is linked like any other, so a result from a PDF that has since changed comes back marked `may_be_out_of_date`.

**Notes that know when the code moved on.** A note about code is only safe while that code is unchanged. When a note is stored, the file paths written in it are linked to it, with a fingerprint of each file's content. The agent can also name files in the `store` tool's `files` field, for a note that does not mention them.

```console
$ keptdb .keptdb/memory.db store notes/decisions decisions.txt
notes/decisions: version 1 (3 passages, 3 new)
linked to: src/middleware/auth.ts, src/export.ts
```

Later, someone edits `src/export.ts` and deletes `src/middleware/auth.ts`. The note still comes back, with the reason to doubt it:

```text
You:    the csv export is failing for big customers, fix it
Added:  Note notes/decisions: The CSV export in `src/export.ts:1` times out above 50,000 rows;
        it must be paginated. [May be out of date: src/export.ts changed since this was written.
        Check the file.]
```

- Each passage answers only for the files it names. The export paragraph above is not blamed for the deleted auth file. Files given in `files` hold for the whole note.
- The session brief lists the notes affected, and so does `keptdb .keptdb/memory.db stale`.
- The mark clears when the note is stored again, or when `keptdb .keptdb/memory.db confirm notes/decisions` says it still holds.
- The note is marked, never hidden: a changed file does not prove a note wrong, and most edits leave it true.
- Only the file's content is compared, so any edit to a linked file marks the note, including one that has nothing to do with it. Paths must be inside the project folder, which is the folder the command runs in, or `--root`.

This marking is for notes. A fact can go further and be read from its file, as described under "Facts that follow the code" above.

**3. Work as usual.** A project then goes like this:

| Session | You say | The agent does | Next time |
|---|---|---|---|
| Monday | "Use SQLite, not Postgres. API on port 8787. We tried Redis for sessions and dropped it." | `store` three notes and the port as a fact | |
| Tuesday, new session | "Add a health check endpoint." | `fact api port` → `8787`; `search "sessions"` → the Redis note | It does not ask which port, and does not suggest Redis again |
| Thursday | "Move the API to 9090." | `store` the new port | `fact` returns `9090`; `timeline` still shows `8787` before it |
| Any day | "Which CI do we use?" | `fact` → `not_recorded` | It says it has no record instead of guessing |

`ask` is the quick one: the agent passes a plain question ("which port is the API on?") and gets a sentence back with the facts behind it. `fact` and `timeline` are the exact ones, for when it knows the subject and the attribute. Outside an agent, an app that builds its own prompts can call `context` with the user's request to get everything stored about its subject in one piece of text. Each `ask` reply also lists up to three other questions the store can answer about the same subject, under `also_ask`. When `ask` answers `unclear` and the agent knows which attribute was meant, it can call `ask` again with `means` set to that attribute: the wording is remembered, and works from then on.

**What it gets you, measured.** [bench/mcp_session.py](../bench/mcp_session.py) replays a project like the one above through the real server: 30 project notes and 6 settings, over four sessions, each a fresh server process, so nothing carries over but the memory file.

| Measure | Result |
|---|---|
| Settings recalled in a new session | 6 of 6 |
| After two settings changed: current value returned | 2 of 2, with the earlier value still in the history |
| A setting that was never stored | `not_recorded` |
| Questions about the notes, right note first (half of them reworded) | 9 of 12; 10 of 12 in the top three |
| The same, without the embedding model | 5 of 12 |
| Text returned per question | about 120 tokens |
| The alternative: all 30 notes in one file, loaded every session | about 850 tokens, and growing with every note |
| Time per lookup | 0.1 ms |
| Server start | under 0.1 s |

This measures what the server gives an agent: whether the right thing comes back, how much text it costs, and how fast. It replays the tool calls a model would make. How often a given model chooses to make them is a separate question that depends on the model and on the instructions above; that has not been measured yet.
