# Lumen

Lumen is the showcase client of the Fine Print rules engine: a 3D card table with painted cards,
four places to play, animated companions, spell effects and a score that follows the match. The
rules engine runs in the page as WebAssembly. There is no server and nothing is sent anywhere.

The plain [web client](../web/README.md) stays the reference for accessibility, for machines without
WebGL 2 and for exact comparison with the native engine.

## Run it

You need Node.js 22, the Rust toolchain of this repository and `wasm-bindgen-cli` 0.2.130.

```bash
npm ci --ignore-scripts --prefix bindings/wasm-js && npm run build --prefix bindings/wasm-js
```

```bash
cd clients/lumen && npm ci --ignore-scripts && npm run data && npm run dev
```

Open <http://localhost:5173>. `npm run build` writes a static site to `dist/` that works from any
web server and any sub-path. `npm run preview` serves it.

The [desktop app](desktop/README.md) wraps the same build for Linux, Windows and macOS.

## Play

| Input | Action |
|---|---|
| Point at a card | Look at it closely |
| Click a glowing card, or drag it onto the table | Play it, or choose it |
| Right click, or hold on a touch screen | Full card with notes on its keywords |
| Click a portrait | Choose that player, or look through a graveyard |
| Click a graveyard or exile | See its cards. A glowing one can be played: click it, or right click to read it |
| Click a library | See the cards in it that you know |
| Space or Enter | Confirm the suggested answer |
| Escape | Take back the spell you are announcing, or open the match menu |
| Click the scenery and the companions | Try it |

Every decision is also a panel that works with the keyboard and a screen reader.

- **Shared device:** give several seats to people. Each hand stays covered until its owner confirms.
- **Watch:** give every seat to the computer.
- **Match length:** with two players, choose best of 1 or best of 3 in Play. The first player with two
  wins takes the match, and a drawn game is played again. Between games you can swap cards with your
  sideboard, and the engine checks the deck. The loser of the last game chooses who starts. Computer
  players keep their decks and always choose to start. On a shared device each deck stays covered
  until its owner confirms.
- **Automatic passing** stops for your main phases, for spells of opponents, for attacks on you and
  at the end of an opponent's turn. It never passes while you have mana left. The settings can add
  stops on your own spells and at every end step. Turn it off there or beside the table.
- **Graveyard order** is only asked for when you turn it on in the settings.
- **Paying:** lands that only make mana tap by themselves. If a creature, damage or another price would be
  involved, the panel shows what would tap, and **Pay** does it. The settings can turn this off.
- **Every question** names the card that asks and shows its text. Cards that an effect has just revealed or
  put into a graveyard are shown too.
- **Save replay** after a game writes `lumen-match.fpreplay`. It is not offered earlier, because the
  file holds the whole game, hidden cards included.
- **When the engine fails,** try the call again or go back to the menu. The cards load into a fresh engine.
- **Quality** follows the graphics hardware and steps down when frames are slow. Reduced motion,
  text size, halo patterns and four volume controls are in the settings.

### Your own cards

*Settings* loads an unsigned `.fpdb` database and a deck list in the format of
`public/data/lumen.json`. Files stay on the device. Only `decks` is required. Cards without
presentation data get a generated picture and no invented text.

- **Progress:** the settings list the steps of the import and how far the current one is. The import
  goes on when you leave the settings, and **Cancel** keeps the cards you had. When it finishes
  during a match or in the deck builder, the new cards come into use once you leave it.
- **Next start:** the browser keeps the files, so the cards open by themselves next time. The engine
  does not check them all again unless it or the file has changed. If the opening takes long, you can
  start with the showcase set instead. If the browser has no room, the settings say so.
- **Card update:** once your own cards are in use, *Settings* also takes a small `.fpup` file that brings
  them up to date. Your saved decks stay. Cards that an update does not know are left alone.
- **After an update of Lumen** your cards open as before. If some of them need a card update first, the
  settings say how many. Those have no abilities until then.
- **Use the showcase set** goes back to the packaged cards and forgets the imported ones.
- **Lines that are not read:** the play screen says how many cards of the chosen decks the engine
  does not fully read, and names the lines that do nothing. The enlarged card shows them too.

### Deck builder

**Deck builder** in the main menu opens the decks of a format. Each one shows a picture, its colors
and its size, and whether it is unfinished. **New deck** starts from nothing and **Import list** from
a list. A supplied deck opens as a copy. Your own decks can be edited, copied and deleted. **Play**
and **Gallery** lead here too.

**Finding cards.** The collection is one long wall, and a slider sets the size of its cards.

- Type a name, a type or words of the rules text. The closest names come first.
- Colors, mana values, types, rarity and set are buttons that you can combine. **Only these** leaves
  out cards with other colors. The list sorts by color, mana value, name or rarity.
- Cards that are not legal in the format stay hidden until you turn that off. **Fully read only**
  hides the cards with lines that the engine does not read.
- Typed searches work in the same field, such as `t:elf mv<=2`, `o:draw`, `c:rg`, `pow>=4`,
  `r>=rare`, `s:abc`, `-t:elf` or `t:elf or t:orc`. The **?** button lists them. Lumen names the
  words that it does not understand.

**Building the deck.** Click a card to add it, and right-click it, or hold it on a touch screen, to
see it large. A badge counts the copies in the deck. Click a row of the deck to take one copy out.
Rest the pointer on a row to see its card. The sideboard and, where the format has one, the command
zone are below the main deck. Click the name of a section to send new cards there, or drag cards
between the sections. In Leader formats, a leader in the command zone still counts toward the main
total. Scheme, plane and venue decks live in the command zone alone and may repeat cards.

The deck shows its mana curve, and the mana it needs beside the lands that make it. Click a bar to see
only those cards. **Suggest lands** fills the deck up with basic lands. **My deck** shows the deck as
piles of cards, and **Sample hand** draws an opening hand. Undo and redo take back every change
(Ctrl or Cmd with Z). **Copy list** puts the deck on the clipboard as text.

**Import list** accepts [pasted lists](../decklist/README.md) or files up to 2 MiB. Use UTF-8 or
UTF-16 with a byte order mark for local files. Lumen detects the list format and matches names or IDs
against the loaded collection. Check the preview and any printing or sideboard warnings before
replacing a draft. A missing or ambiguous card needs a matching collection or a specific ID.

**Checks and saving.** The engine checks every change for the chosen format. Each finding stands on
its card with the rule behind it and with what the engine cannot do yet. Cards that the database marks
as banned, restricted or not legal get a warning, which does not stop you from playing the deck.
**Save deck** stores the deck in this browser for this database and format, also while it is
unfinished. Only a finished deck can be chosen for play. Leaving the page keeps the draft, and the
next visit continues it. Saving requires local storage and a secure context such as localhost or HTTPS.

## Layout

| Path | Contents |
|---|---|
| `src/host/` | Match host in a worker, computer players, automatic passing |
| `src/game/` | Table, animation director, input, storage |
| `src/stage/` | Renderer, light, camera, post-processing |
| `src/cards/`, `src/vfx/`, `src/battlefields/`, `src/companions/`, `src/audio/`, `src/ui/` | One module each, behind `src/contracts.ts` and `src/ui/contract.ts` |
| `cards/` | Synthetic showcase set and decks, compiled by `cargo xtask lumen-db` |
| `art/` | Programs that paint the illustrations in `public/art/` |
| `lab.html` | Bench to look at one module at a time. It is not part of the build |

[DESIGN.md](DESIGN.md) holds the art direction, the coordinate system and the budgets.

All cards, names, pictures and sounds are original. Pictures are painted by shaders and sounds are
synthesized, both from code in this folder.

## Verification

```bash
npm run check
```

```bash
npm test
```

`tools/play.mjs` plays whole matches between computer players without a browser.
`tools/shot.mjs` photographs a module in the lab.

`npm test` plays the finished build in `dist/`, so run `npm run build` first. Add
`-- --project chromium` for one browser.

The page accepts these query options:

| Option | Meaning |
|---|---|
| `quality=low\|medium\|high\|ultra` | Fixes the quality tier |
| `watch` | Opens a match between computer players |
| `seed=`, `format=`, `decks=0,1`, `place=vesper` | Seed of a match, and format, decks and battlefield of a watched one |
| `best=3` | Makes the watched match a best of 3 |
| `skip=n` | Opens a watched match at its n-th decision |
| `steps=n`, `ratio=x` | n animation steps per picture and at most x pixels per point, for software renderers |
