# Format of a definition

## What you write: one answer for each line

`answers/<batch>.jsonl` in the work folder holds one JSON object per line of the file, in any
order. If an id comes twice, the later answer counts.

| Field | Meaning |
|---|---|
| `id` | the id in the batch, `card.face.line` |
| `does` | what the line does, from the reading steps; written before anything else |
| `words` | the same instruction in words that the reader knows; a list is tried in order |
| `join` | instead of `words`: texts with the same start whose instructions follow one another |
| `abilities` | instead of `words`: the full list of nodes, when nothing else works |
| `fill` | with `words`: the value of each hole in the text |
| `edits` | with any of them: changes to the nodes that came out |
| `sure` | why the doubts that `try` shows are fine; only after you compared each with the text |
| `skip` | instead of all of them: `engine: …` (the engine can't do this) or `stuck: …` |

`~` stands for the card. In `words`, a line break inside one ability (modes) is `\n`.

### words

```json
{"id":"12.0.1","does":"triggered; when ~ attacks; you; draw a card, then discard a card; must","words":["Whenever ~ attacks, draw a card, then discard a card."]}
```

### fill: holes in a readable text

| Hole | Stands for | Value |
|---|---|---|
| `[do x]` | an instruction, as a sentence of its own or after a comma | list of instruction nodes |
| `[if x]` | a condition after "if" or "as long as" | a condition node |
| `[n x]` | a number | a number or an amount node |
| `[when x]` | an event after "Whenever" | an event node |

```json
{"id":"12.0.2","does":"triggered; when ~ enters; if you have at most 5 cards in hand; you; gain 3 life; must","words":["When ~ enters, if [if few], you gain 3 life."],"fill":{"few":{"pred":"COMPARE","cmp":"LE","lhs":{"PLAYER_ATTR":{"ref":"CONTROLLER","attr":"HAND_SIZE"}},"rhs":{"LITERAL":5}}}}
```

### edits: read a similar line, change the part that differs

Each edit has `at`, a path of keys and list places from the list of nodes (`/0` is the first
ability), and one of `to` (new value), `add` (items to append to a list) or `drop` (`true`).
Edits apply in order. Take the paths from `show`.

```json
{"id":"12.0.3","does":"triggered; when ~ dies; you; create two 1/1 tokens; must; the tokens enter tapped","words":["When ~ dies, create two 1/1 white Goblin creature tokens."],"edits":[{"at":"/0/effect/0/tapped","to":true}]}
```

### join

```json
{"id":"12.0.4","does":"spell; you; ~ deals 2 damage to one target creature, a different instruction gives another target creature +1/+1; must; until end of turn","join":["~ deals 2 damage to target creature.","Target creature gets +1/+1 until end of turn."]}
```

Each part keeps targets of its own. That is wrong when the card uses one target twice.

## The nodes

A definition is a list of abilities. Never guess a name: the engine ignores rule kinds, fields,
designations and memory keys that it doesn't know, so an invented one loads and does nothing. Copy
names from what `show` and `like` print.

| Ability `kind` | Main fields |
|---|---|
| `SPELL` | `targets`, `effect` (instructions in order) |
| `TRIGGERED` | `trigger` (`mode` `EVENT` with `event`, or `PHASE_STEP` with `step` and `whose`), `interveningIf`, `targets`, `effect`, `functionsIn` |
| `ACTIVATED` | `cost`, `targets`, `effect`, restrictions |
| `STATIC` | `effects` (each `CHAR` for characteristics or `RULE` for what may be done), `condition` |
| `REPLACEMENT` | `match`, `replaceWith` or `modify`, `condition` |
| `KEYWORD` | `keyword`, `params` |

| Part | Nodes |
|---|---|
| Players | `{"ref":"CONTROLLER"}` you, `EACH_OPPONENT`, `{"players":"ALL_PLAYERS"}`, `{"ref":"CONTROLLER_OF","of":…}`, `{"ref":"OWNER_OF","of":…}` |
| Objects | `{"ref":"SELF"}`, `{"ref":"TARGET","slot":0}`, `{"ref":"BOUND","var":"$triggerSubject"}` for what the event bound, `{"ref":"REMEMBERED","key":…}` for what an earlier instruction remembered |
| Groups | `{"zones":["BATTLEFIELD"],"op":"AND","conditions":[…]}` with `op` `AND`, `OR`, or `NOT` and `condition` |
| Conditions | `{"pred":"IS_CREATURE"}`, `CONTROLLED_BY`, `OWNED_BY` (cards outside the battlefield), `HAS_CARD_TYPE`, `HAS_SUBTYPE`, `COMPARE` with `cmp`, `lhs`, `rhs` |
| Amounts | `{"LITERAL":2}`, `{"COUNT":<group>}`, `{"ATTR":{"ref":…,"attr":"POWER"}}`, `{"MEMORY":"event.amount"}`, `{"MATH":{"op":"ADD","lhs":…,"rhs":…}}` |
| Choices | `{"op":"MAY","player":…,"body":[…]}`; a target's `min` and `max`; `UNLESS` with `payer`, `cost`, `body` |

`abilityId` of the first ability is `@`, of others `@.b`, `@.c`. The tool sets missing ones.

## Recipes

Pieces that solved lines which looked impossible. Look here before you write `engine: …`.

| The text says | Nodes |
|---|---|
| "if it was kicked" (or another optional cost) | `{"pred":"COMPARE","cmp":"GE","lhs":{"MEMORY":"costPaid.kicker"},"rhs":{"LITERAL":1}}`; also `costPaid.collectEvidence` and others that `like --node costPaid` shows |
| "if that creature is …", a question about one object | count it: `{"pred":"COMPARE","cmp":"GE","lhs":{"COUNT":{"zones":["BATTLEFIELD"],"op":"AND","conditions":[{"pred":"SAME_AS","ref":"TARGET","slot":0},{"pred":"IS_CREATURE"}]}},"rhs":{"LITERAL":1}}` |
| "A. If …, B instead" | `{"op":"IF","cond":…,"then":[B],"else":[A]}` |
| "you may pay/sacrifice …. If you do, A. Otherwise, B" | `{"op":"UNLESS","payer":…,"cost":[…],"ifPaid":[A],"body":[B]}` |
| "unless they A or B" | an `UNLESS` with cost A whose `body` is an `UNLESS` with cost B |
| "another target" | the second target has `"previous":"DIFFERENT"` |
| "from a single graveyard", "from an opponent's graveyard" for several targets | the target has `"singleGraveyard":true` |
| "up to X targets" | the target has `"min":0,"max":4294967295,"xBound":{"upTo":<amount>}` |
| several targets move or are destroyed together | one instruction with `"objects":{"op":"OR","conditions":[{"pred":"SAME_AS","ref":"TARGET","slot":0},{"pred":"SAME_AS","ref":"TARGET","slot":1}]}` |
| "those creatures", "the rest", "that card" later in the line | `{"op":"REMEMBER","into":"MEMORY","key":"k","objects":…}` first, then `{"zones":[…],"pred":"SAME_AS","ref":"REMEMBERED","key":"k"}` with the zone where it is by then |
| "life equal to its power" after it left | `{"op":"FOLLOW_MOVE","bind":"$new","previousBind":"$old","body":[<the move>,<an instruction that reads $old>]}` |
| "the greatest power among" | `{"pred":"POWER","cmp":"GE","value":{"AGGREGATE":{"op":"MAX","attr":"POWER","selector":<group>}}}` |
| "at random" | the instruction's `choice` has `"random":true` |
| "that many times", "for each …" with several instructions | `{"op":"REPEAT","times":<amount>,"body":[…]}` |
| "enters with a counter" after a move by this effect | the `MOVE` has `"entryCounters":{"+1/+1":{"LITERAL":1}}` |
| "when that creature dies this turn" | `CREATE_DELAYED_TRIGGER` with `"thisTurn":true`, `"oneShot":true` and `"captures":{"$victim":{"ref":"TARGET","slot":0}}` |
| "exiled with ~", "the exiled cards" in another line | both abilities have the same `linkIds`; the second reads `{"zones":["EXILE"],"op":"AND","conditions":[{"pred":"SAME_AS","ref":"LINKED","linkId":…}]}`. Copy the first one's form from `like --node linkIds`. For exiled cards the id is `"action.linked.exiled.shared"`, exactly: the build then links the exiling line, even one that the grammar reads. An id of your own or a suffixed one links nothing |
| "if {G} was spent" | `{"HISTORY":{"MANA_SPENT_TO_CAST":{"color":{"name":"green"},"ref":"SELF"}}}` as an amount |

A remembered key follows a card that `MOVE` puts into another zone, but not one that `MANIFEST` turns
into a creature: no node names the manifested creature so far.

Amounts in `CREATE_CONTINUOUS_EFFECT` are read once, when it is created; amounts in a `STATIC`
ability change all the time. Costs are always paid by the payer with their own cards.
`COPY_COUNTERS`, then `REMOVE_SELECTED_COUNTERS` without a count, moves all counters. "Any target"
is a player, or a permanent that is a creature, luminary or battle.

## What the database reads

`merge` writes the file that the build takes with `--readings`:

```json
{"version":1,"lines":[{"sourceId":"…","face":0,"ability":1,"textHash":"…","words":"…"}]}
```

`textHash` is the SHA-256 of the printed line, so a definition stops counting when the card's text
changes, and the next `scan` lists the line again. The tool fills in these four fields; an entry
holds `words` or `abilities`. The reader always goes first: a definition counts only for a line
that it can't read.
