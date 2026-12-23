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

## Choices and state

[DRAFT](https://magic.wizards.com/en/news/mtg-arena/mtg-arena-state-game-alchemy-2021-12-02)
samples up to three entries without replacement from a named spellbook and
privately offers the controller one to conjure into hand.

[June 2022 release notes](https://magic.wizards.com/en/news/mtg-arena/mtg-arena-announcements-june-22-2022)
describe SPECIALIZE, DOUBLE_TEAM and BOON. Specialization permanently replaces
the underlying definition with the chosen variant. Printed mana and discard
costs belong to the enclosing ability. Put double team on an attack trigger.
A nontoken makes a fresh duplicate in hand, then both physical cards lose that
ability. A boon is a single-use CREATE_DELAYED_TRIGGER with the player's effect.

[INTENSITY](https://magic.wizards.com/en/news/mtg-arena/mtg-arena-state-game-alchemy-kamigawa-2022-03-16)
changes a persistent physical-card value. Scripts specify its initial value and
delta.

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
| CONJURE | definition, optional zone |
| DUPLICATE | objects, optional zone |
| SEEK | optional objects, intersected with the controller's library |
| PERPETUAL | objects, signed power and toughness deltas |
| INCORPORATE | objects, mana cost string, optional power and toughness deltas |
| DRAFT | spellbook label and pool of distinct definition keys |
| SPECIALIZE | objects and variants mapping labels to definition keys |
| INTENSITY | objects, initial and delta, exposed as MEMORY intensity |
| DOUBLE_TEAM | none, binds to the trigger's source |
| HEIST | player |

Zone defaults to HAND. Other supported destinations are LIBRARY, EXILE,
GRAVEYARD and BATTLEFIELD. Hand and library choices retain the standard
private audience. Draft and specialization use private option prompts.
The host checks heist targets against team relationships. The exile permission
ends on a change of object identity. This profile charges normal mana costs.
