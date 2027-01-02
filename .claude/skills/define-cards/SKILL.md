---
name: define-cards
description: "Updates a card database (fpdb) so that cards the parser can't fully read work too: lists the unread lines, has many agents on fast models write and check a definition for each, merges the good ones and builds the database. Use for 'define the missing cards', 'cover more cards', 'write card definitions', 'make this card work', or after new cards or parser changes."
---

# define-cards

The parser reads most cards. This skill covers the rest with written definitions, each for one
printed line of one card (REQ-ING-007). The result is fixed data: the engine and the build never ask
a model. **You are the orchestrator.** You split, start agents, merge and measure. You don't write
definitions yourself, except for what is left at the end.

**Everything about real cards stays outside the repository** (R5): cache, work folder, definitions,
database. Never put a card name, card text or a definition into a commit, an issue, a pull request
or a log. The tool refuses a work folder inside the repository. This work is data, not a unit of
code, so the `work-classifier` isn't used.

| File | For |
|---|---|
| `scripts/cards.py` | all steps below; `--help` lists them |
| `references/format.md` | the format of an answer, the nodes, recipes |
| `.claude/agents/card-writer.md` | brief of a writer: how to read a line, how to write it |
| `.claude/agents/card-checker.md` | brief of a checker |

## 1. Prepare

You need the card cache (`fineprint-ingest fetch`, see `docs/DEVELOPMENT.md`) and the definitions
file that exists so far, if any. Ask the user where they are if no note says it.

```sh
cargo build --release -p fineprint-ingest --bin fineprint-ingest --example card_definitions
export CARD_WORK=<folder outside the repository>
alias cards='python3 .claude/skills/define-cards/scripts/cards.py'
cards scan --cache <cache> --readings <definitions.json>
```

`scan` takes about a minute. It prints how many playable cards read fully, and writes the unread
lines (most played cards first), every line that reads with its nodes as examples, and the rules it
learns from them for finding wrong definitions. Lines that have a definition don't come up again;
lines whose card text changed do. For one card, use
`split --card "<name>"`.

## 2. Split

```sh
cards split --cards 240            # 20 batches of 12 cards; cards with at most 2 unread lines
```

A batch file has everything a writer needs: card text, the unread lines, the sentence that stops
the parser, and the closest lines that read. `--without <file>` leaves out ids that are excluded.
If another session works on the same cards, agree on `--start` ranges first.

## 3. Write, many at once

Start one `card-writer` for each batch, **all in one message**, as many as the session allows (10 to
20 at a time; each works alone and writes its own file). The prompt is only:

> Batch `<batch>`. Repository: `<path>`. Work folder: `<path>`. CARDS is `python3
> <repository>/.claude/skills/define-cards/scripts/cards.py --work <work folder>`.

When the agent types aren't registered in the session, start a general agent with the same model and
"Follow `<repository>/.claude/agents/card-writer.md`" in front. In Gemini / Antigravity use
`define_subagent` and `invoke_subagent` with the same files.

Keep the writers going: when one finishes, start its checker and the next writer. Don't read the
batches or answers yourself; that is what the tool and the checkers are for.

## 4. Check, by someone else

For each finished batch, run `cards review <batch>` and start a `card-checker` with the batch (one
checker can take two batches). It sees the printed text and the finished definition, not the
writer's thoughts. A definition counts only with its `ok`. Never let the writer of a batch check it,
and never skip this step: a definition can load, run and still be wrong.

## 5. Merge and go again

```sh
cards merge --readings <definitions.json> --out <new definitions.json>
cards status                       # numbers for each batch; --skips lists the reasons
cards split --failed               # new batches from what was wrong or stuck, with the reason
```

`merge` takes what the checkers accepted, runs those cards once more in the engine and leaves out
what it refuses. It keeps every older definition. Then:

1. Send the `--failed` batches **once** to a stronger model (model override, one tier up). What
   fails again stays unread.
2. `merge` those too, then `scan` again with the new file after every 200 to 400 cards. The new
   definitions become examples for the next writers. `scan` sets the old batches aside, so merge
   first. Lines that were given up stay out of later batches until `split --again`, which is worth
   it after the engine or the parser learned something.
3. Repeat from step 2 until the share of written lines in a round falls below about 20 percent.
   Then the engine or the parser is what's missing: group the `engine:` reasons from
   `status --skips` and report the most frequent ones, in words without card data, as candidates for
   issues.

## 6. Build and try the database

```sh
target/release/fineprint-ingest build --cache <cache> --readings <new definitions.json> \
  --out <cards.fpdb> --report <report.json>
```

The build checks every definition again. `readingProblems` in the report must be empty. Compare
the number of complete cards with the one before; it must not fall. Give the user the new numbers,
the file and the lines that were left out.

If the user already has an older database, also make a card update, which is a fraction of the size
and keeps their saved decks. Name every older database that is still around:

```sh
target/release/fineprint-ingest update --new <cards.fpdb> --old <older.fpdb>... --out <cards.fpup>
```

## Models

Speed comes from many small batches on fast models, not from a strong model that thinks longer.

| Step | Tier | Why |
|---|---|---|
| Write | T1 (`sonnet` / `flash`) | see "Measured" |
| Check | T1 (`sonnet` / `flash`) | see "Measured" |
| Failed batches, once | T2 (`opus` / `pro`) | only what T1 couldn't do |
| Orchestrate, merge | the session | commands only |

## Measured (2026-12-30, 96 cards from the less played end, 4 writers at once)

| | `sonnet` | `haiku` |
|---|---|---|
| Lines written, first briefs (54) | 29 | 18 |
| Lines written, current briefs (24, the same batches) | 14 | 4 |
| Time for a batch of 12 cards, current briefs | 2.5 to 3 minutes | 3 to 4 minutes |
| Checker: planted errors found (9) | 9 | 9 |
| Checker: the writer's own error found | yes | no |
| Checker: time for a batch | 15 to 50 seconds | 30 seconds |

The faster model was not faster here: it gave up on more lines and called possible things
impossible. Of the 55 definitions by `sonnet`, checkers rejected 6 (one without need) and reading all
of them by hand found 1 more wrong one. So expect about half of the lines to be written in the first pass, and about
1 in 50 accepted definitions to be wrong.

After a change to the briefs, the format or a model, measure again on one batch: plant errors in a
copy of the answers (a lost "may", another player, a swapped branch) and count what the checker
finds, and read 20 accepted definitions yourself.
