# EXT-DIGITAL 1.0

This opt-in profile implements REQ-FMT-004 independently of the Comprehensive Rules
baseline. The source for each behavior is listed below.
A host selects the digital preset or enables digitalExtensions and
permits digital-only cards. Scripts use NATIVE_EFFECT with id `native.digital`,
version 1 and a tagged params object. Choices and randomness use the ordinary
match protocol and seeded stream. A card may carry several instructions.

## Physical cards

[July 2021 release notes](https://magic.wizards.com/en/news/mtg-arena/mtg-arena-state-game-jumpstart-historic-horizons-2021-07-29)
describe conjure, perpetual and seek. Section 11.5 supplies copy and knowledge policy.

* CONJURE creates a real card from a registered definition in the requested
  zone, owned by the controller. DUPLICATE uses an object's definition without
  carrying over modifiers.
* PERPETUAL attaches a base change to a physical card. Layer one sees the
  changed values on every subsequent object. For a leader moving into the
  command zone with removePerpetualOnCommandZone enabled the owner may clear
  the changes. Specialization changes the underlying definition itself.
* SEEK samples one matching card from the controller's library without revealing
  it or reordering the rest. Invalidate known positions at and below the removal.

## Keyword abilities

PRISMATIC (vocabulary rule reference `EXT-DIGITAL`, no rule number) is a static ability of a card:
mana can be spent as though it were mana of any color to cast it, from every zone that it can be
cast from. This covers the total cost of that spell, additional costs with mana included, and
nothing else: no ability of the card and no other spell. Colorless mana can pay for a color
as well, but colored mana can't pay for {C}.
It can be printed, granted, or gained perpetually (`"keywords":["PRISMATIC"]`).

## Choices and state

[DRAFT](https://magic.wizards.com/en/news/mtg-arena/mtg-arena-state-game-alchemy-2021-12-02)
samples up to three entries without replacement from a named spellbook and
privately offers the controller one to conjure into hand.

[June 2022 release notes](https://magic.wizards.com/en/news/mtg-arena/mtg-arena-announcements-june-22-2022)
describe SPECIALIZE, DOUBLE_TEAM and BOON. Specialization permanently replaces
the underlying definition with the chosen variant. UNSPECIALIZE gives the card the
definition back that it had before; perpetual changes stay, and it can specialize again. Printed mana and discard
costs belong to the enclosing ability. Put double team on an attack trigger.
A nontoken makes a fresh duplicate in hand, then both physical cards lose that
ability. A card that is given double team later has it again until it is used.
A boon is a CREATE_DELAYED_TRIGGER with the player's effect and `boon` set to true.
It is used up by one event (`oneShot`) or by `uses` events. `player` names another
player who gets and controls it. While its `interveningIf` is false an event does
not use it up. MEMORY `controller.boons` counts the boons that a player still has.

[INTENSITY](https://magic.wizards.com/en/news/mtg-arena/mtg-arena-state-game-alchemy-kamigawa-2022-03-16)
changes a persistent physical-card value. Scripts specify its initial value and
delta. This profile starts the intensity of a card without a printed value at 0.
Static abilities can read it too.

The published [heist](https://api.scryfall.com/cards/yotj/9) and
[incorporate](https://api.scryfall.com/cards/ymkm/17) data establish the library
and mana associations. This profile uses the following conventions.
HEIST samples up to three nonland cards from an opponent's library. The controller
privately chooses one to exile face down. Only the controller may look at that card,
and may cast it as a normal face-up spell for as long as it remains there.
INCORPORATE adds mana symbols and an accompanying base modifier perpetually.

## Version 1 wire parameters

Every object argument is an ordinary object selector. Each player argument is a
player selector. Definition keys are resolved in the saved match catalog.
Unrecognized fields and unknown kinds fail the instruction.

| kind | Additional fields |
|---|---|
| CONJURE | definition, optional zone, count, player, entryCounters and thenEdit |
| CONJURE_RANDOM | objects (predicates without zones), optional zone, count, player, entryCounters and thenEdit |
| DUPLICATE | objects, optional zone, player, entryCounters, linkId, randomPerPlayer and thenEdit |
| SEEK | optional objects, player, count, and one of putOntoBattlefield, thenMoveTo or thenEdit |
| PERPETUAL | objects, power, toughness, optional choose and the change fields below |
| INCORPORATE | objects, mana cost string, optional power and toughness deltas |
| DRAFT | spellbook label and pool of distinct definition keys, optional player, twice, chooseOne, putOntoBattlefield or thenEdit |
| CONJURE_FROM_BOOK | spellbook, pool, random (required boolean), optional zone, all, count, filter, player, entryCounters and thenEdit |
| INTENSIFY | group (SELF, CHORUS or SAME_NAME), optional amount |
| SPECIALIZE | objects and variants mapping labels to definition keys, optional paymentOrder |
| UNSPECIALIZE | objects; only those that are specialized change |
| INTENSITY | objects, initial and delta, exposed as MEMORY intensity |
| DOUBLE_TEAM | none, binds to the trigger's source |
| HEIST | player |

`thenEdit` takes the change fields of PERPETUAL, including power and
toughness. It accepts neither a selector nor a choice. A seek applies
the edit only to cards that reached the requested hand. No cards
change on a miss. Other actions edit only the physical cards they created.

For DRAFT, `twice` requests two private offers from the full pool.
`putOntoBattlefield` deploys the draft results together, using the same
entry convention as SEEK. Use `chooseOne` with `twice` and a deployment
to choose one of the two privately. Deployment and editing are exclusive.
CONJURE_FROM_BOOK accepts `all` only with random set to false. `count` takes that
many different cards, and `filter` (predicates without zones) limits the pool.
A following SHUFFLE applies once after all copies have been created.

PERPETUAL selects physical cards once. The optional `choose` value is
`ONE` for a private selection or `RANDOM` for a random sample of one.
An omitted choice applies the edit to all matches. Both fixed deltas
are signed 32-bit integers. Each optional value expression (`powerChange`
or `toughnessChange`) requires a zero fixed delta for that characteristic.
The engine evaluates both before editing any card. A new `basePower`
resets earlier power changes before applying this edit's deltas, and
`baseToughness` does the same for toughness. Both take an integer or an
expression. `setCardTypes`, `setSubtypes`, `addCardTypes`, `addSubtypes` and
`addSupertypes` change the type line, `colors` (letters) the colors in every
zone and `manaCost` the mana cost. `gainThisAbility` and `loseThisAbility` give
or take away the ability that is resolving.

`removeAbilities` clears previous abilities before granting `keywords`
and `abilities`. Each grant receives a separate identity on each face.
The `abilities` array accepts typed activated, triggered, static and
replacement abilities with independent targets and costs, and keywords with
parameters. `"costFromMana":true` makes the mana cost of the card the cost of
the keyword. A card without a mana cost does not get it. Spell effects,
linked pairs and references to printed ability resolution counts are
ineligible. The edit follows that physical card across zones.

A destination of BATTLEFIELD_TAPPED applies to the entire conjured
group on entry. A destination of `{"RANDOM_TOP":n}` inserts the new
cards at distinct random positions among the first n cards of the
resulting library. A shorter library uses all its positions. A SEEK
with `top` samples only from the initial prefix, before checking types.
These operations never shuffle the rest unless the effect says to do so.

Count is a value expression. An omitted count creates or seeks one card.
A single action emits one batch of CONJURED or SOUGHT occurrences, one per
result. A group trigger can listen once per player or once for the batch.

SEEK defaults to the controller. Each selected player seeks up to the
specified number of distinct matching cards in their own library. The
initial set is fixed before replacements take effect. Only cards that
actually entered that player's hand can move again. putOntoBattlefield
takes TAPPED or UNTAPPED. thenMoveTo takes GRAVEYARD or EXILE. Supplying
both fails the action.

CONJURE_RANDOM picks among the registered definitions of the match that are
complete, can be in a deck and match `objects`, with the seeded stream. The
result depends on the cards that are registered. `player` names who conjures
or drafts instead of the controller. `entryCounters` maps kinds of counters to
numbers for cards conjured onto the battlefield.

`randomPerPlayer` (a value) makes DUPLICATE pick that many of `objects` at random, anew for each
player who conjures. `objects` is then read as if that player controlled the effect.

HAS_DESIGNATION with STARTING_DECK holds for a card that was in the deck of its
owner as the game started, while nobody else controls it. MEMORY
`controller.spellsCastNotFromStartingDeck` counts the other spells that the
player has cast this game.

CONJURE_FROM_BOOK uses the complete linked pool. With random set to true,
the generator picks one uniformly without asking a player. With false,
the controller privately chooses one from the whole list. Empty,
unresolved and repeated entries invalidate the action before any choice.

Zone defaults to HAND. Other supported destinations are LIBRARY, EXILE,
GRAVEYARD and BATTLEFIELD. Hand and library choices retain the standard
private audience. Draft and specialization use private option prompts.
The host checks heist targets against team relationships. The exile permission
ends on a change of object identity. This profile charges normal mana costs.

For a specialization with a printed payment, `paymentOrder` lists the
variant labels in the same order as the alternatives in PAY_ONE_OF.
The color is chosen at announcement. A card of that color or a land
with the corresponding basic land type pays the discard. A missing
payment never defaults to the first variant. The new definition takes
effect before the SPECIALIZED event. No second prompt is issued.
