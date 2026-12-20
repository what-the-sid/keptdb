# Measurements

Every number quoted in the project's README comes from a test in this
repository, and this folder holds the script that runs them and the raw
output of each run.

```bash
sh bench/run.sh            # everything; downloads about 1 GB of models on first use
sh bench/run.sh --offline  # only what needs no download
```

Results go to `bench/results/<date>/`. `machine.txt` records the machine.

| File | What it measures | Test |
|---|---|---|
| `tests.txt` | The 139 correctness tests | `cargo test --workspace` |
| `write-speed.txt` | Writes per second, full flush and fast | `keptdb <file> bench 2000` |
| `scan-speed.txt` | Query time over 1,000,000 vectors | `keptdb-search/tests/engine.rs` |
| `retrieval.txt` | Right passage first, by search method | `keptdb-search/tests/quality.rs` |
| `attribute-matching.txt` | Duplicate attributes caught, by threshold | `keptdb-search/tests/attributes.rs` |
| `agent-sessions.txt` | A four-session project replayed through the server | `bench/mcp_session.py` |
| `messages.txt` | Messages read into facts, with controls | `keptdb-extract/tests/passages.rs` |
| `messages-extracted.txt` | Every fact extracted from every message, with its score | same |

## Run of 19 December 2026 (Apple M3 Pro)

| Measure | Result |
|---|---|
| Writes, full flush | 243 per second |
| Writes, fast mode | 8,486 per second |
| Scan 1,000,000 vectors, 256 / 768 dimensions | 2.3 ms / 3.9 ms per query |
| Right passage first: same-word questions, adaptive search | 12 of 12 |
| Right passage first: paraphrased questions, adaptive search | 8 of 12 |
| Right passage first: paraphrased questions, keyword only | 0 of 12 |
| Duplicate attributes caught / new ones blocked, at 0.60 | 13 of 14 / 0 of 12 |
| Facts found in 40 messages | 86.2% (81 of 94) |
| Extracted facts that are correct | 83.5% (81 of 97) |
| Current value correct through the store | 83.1% (49 of 59) |
| Current value by keyword search over the messages (baseline) | 59.3% (35 of 59) |
| Time per message | 1.9 s |

## Plain questions, and facts read from files

These two are ordinary tests and need no model. Run them with `--nocapture` to see the counts.

| Measure | Result | Test |
|---|---|---|
| `ask`, 61 questions: right / wrong / declined, with the embedding model | 53 / 0 / 8 | `keptdb-search/tests/ask.rs` (opt-in, needs the model) |
| Reworded questions answered with no model, before and after `teach` | 4 of 14, then 14 of 14 | `keptdb-search/tests/ask.rs` |
| Plain facts over 12 project changes, 36 readings: right / wrong unnoticed | 12 / 24 | `keptdb-core/tests/probes.rs` |
| Facts read from files, same changes: right / warned / wrong unnoticed | 30 / 6 / 0 | same |
| Probe runs: parsed / reused from an earlier reading / skipped | 8 / 5 / 20 | same |

The 12 changes are edits, a reformat, a branch switch and back, a rename and two deleted files. The taught wordings were chosen knowing the questions, and the project is one we wrote, so both show that the mechanism works, not how it does on other people's data.

## PDFs

Not part of `bench/run.sh`: the files are ones that ship with macOS (four Bash manuals and a one-page product guide), so the run is by hand. Each was stored with `keptdb <file> store`, read back with `read`, and compared with the output of `pdftotext`: of the words of three or more letters that `pdftotext` gives, the share that is also in the stored text, counting repeats.

| File | Pages | Words | Also stored |
|---|---|---|---|
| Bash reference manual | 158 | 41,368 | 99.8% |
| Bash builtins | 17 | 7,307 | 99.7% |
| Product guide | 1 | 284 | 100.0% |
| Bash article (1994) | 11 | 5,157 | 93.6% |
| Bash paper (1994) | 13 | 6,039 | 93.3% |
| All five | 200 | 60,155 | 98.6% |

The two 1994 files leave out the space between some words, and those words are stored run together ("overshfor"). Storing the 158-page manual took 0.3 s and made 1,451 passages. The command line program is 6.6 MB with PDF reading and 4.9 MB without. Scanned PDFs were not measured, because they are not read.

## Agent sessions

`mcp_session.py` talks to `keptdb-mcp` over standard input and output, as an
agent's client does, and starts a new server process for each of four
sessions: store 30 notes and 6 settings; answer 12 questions and recall the
settings; change two settings; ask for the current and the earlier values.

| Measure | With the embedding model | Keyword only |
|---|---|---|
| Right note first, of 12 questions (6 reworded) | 9 | 5 |
| Right note in the top three | 10 | 5 |
| Settings recalled in a new session | 6 of 6 | 6 of 6 |
| Current value after a change | 2 of 2 | 2 of 2 |
| Earlier value still in the history | 2 of 2 | 2 of 2 |
| Text returned per question | about 120 tokens | about 120 tokens |
| All 30 notes in one file | about 850 tokens | about 850 tokens |
| Lookup time, median | 0.11 ms | 0.13 ms |
| Server start to ready | 74 ms | 15 ms |

The script replays the tool calls; no language model is involved. It shows
what the server returns, not how often a model decides to ask.

## Controls

A measurement is only worth quoting if it can come out badly. Two controls
run with the message test:

| Control | Expected | Result |
|---|---|---|
| Score each message against another message's expected facts | near zero | 0.0% (0 of 94) |
| Leave out the pronoun step | a large drop | 43.6% (41 of 94), down from 86.2% |

In the retrieval check, the hashing embedder plays the same part: it matches
spelling, not meaning, and puts the right passage first for 0 of 12
paraphrased questions.

## What these numbers are not

- **Not a public benchmark.** The test messages, the handbook passages and
  the attribute pairs are internal test sets written for this project. They show that the parts work
  and respond to change; they do not rank KeptDB against anything.
- **No judge model.** Every score here is an exact or substring match
  computed by the test, so there is nothing to judge repeatedly. Benchmarks
  that need a judge model (LongMemEval, MEME, MemoryAgentBench) have not been
  run; they need a paid API.
- **Small.** 40 messages, 24 passages, 26 attribute pairs. One changed answer
  moves a percentage by one to eight points.
- **One machine.** Times are from a single machine (Apple M3 Pro) with a warm file cache; expect different numbers on other hardware.
