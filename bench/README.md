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
| `tests.txt` | The 92 correctness tests | `cargo test --workspace` |
| `write-speed.txt` | Writes per second, full flush and fast | `keptdb <file> bench 2000` |
| `scan-speed.txt` | Query time over 1,000,000 vectors | `keptdb-search/tests/engine.rs` |
| `retrieval.txt` | Right passage first, by search method | `keptdb-search/tests/quality.rs` |
| `attribute-matching.txt` | Duplicate attributes caught, by threshold | `keptdb-search/tests/attributes.rs` |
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
