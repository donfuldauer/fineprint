# Importing deck lists in Lumen

Select a collection, open the deck builder and paste a list or choose a local file.
Review both card counts and the warnings before replacing your draft. Save the deck
to keep it on this device for that collection and format.

## Supported input

| Export | How Lumen reads it |
|---|---|
| Scryfall text and exact versions for tabletop, Arena or Magic Online | Quantity and name, with optional set, collector number or finish |
| Arena clipboard | About, Name, Commander, Companion, Deck and Sideboard sections |
| MTGO text and .dek XML | Named entries or CatID if the collection has the matching MTGO ID |
| Moxfield text | Quantities, set tags, foil markers and commander tags |
| Plain text, .dec, .mwDeck, .dck and .xmage | One card per line, optional quantity, SB: prefix, bracketed set codes or pipe-delimited printing details |
| Cockatrice .cod and OCTGN .o8d | XML zones or sections with named cards and counts |
| CSV, TSV and semicolon tables | Header row with a name or supported identifier column, optional quantity and board columns |
| JSON | One Lumen deck, Moxfield board maps, Archidekt card arrays, MTGJSON deck data or an array of named entries |

A minimal example using fictional names follows.

```text
About
Name First draft

Deck
2 Sample A
1 Sample B, Test

Sideboard
1 Sample A
```

A missing quantity defaults to one. Repeated entries combine within their section.
In a plain list without headings, a blank line starts a sideboard. Use explicit
headings if you want blank lines between groups. Commanders count toward the main
deck total. Companions go to the sideboard. If a companion is also listed there, the
sideboard count is used once. Maybeboards and token sections are skipped.

## Matching and limits

The importer uses the selected collection offline. It accepts exact local IDs, full
names and unambiguous front names. Set codes, collector numbers and foil tags do
not create separate printings. A deck using an unknown or ambiguous name needs
correction before import. Card recognition and the engine's format check are separate.
Passing both does not guarantee that every ability is implemented.

Import one list at a time, up to 2 MiB. Use text exports instead of links, web pages,
screenshots or compressed archives. For a public site with a different export layout,
use its Arena or plain text option.
