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
| Space or Enter | Confirm the suggested answer |
| Escape | Take back the spell you are announcing, or open the match menu |
| Click the scenery and the companions | Try it |

Every decision is also a panel that works with the keyboard and a screen reader.

- **Shared device:** give several seats to people. Each hand stays covered until its owner confirms.
- **Watch:** give every seat to the computer.
- **Automatic passing** stops for your main phases, for spells of opponents, for attacks on you and
  at the end of an opponent's turn. Turn it off in the settings or beside the table.
- **Quality** follows the graphics hardware and steps down when frames are slow. Reduced motion,
  text size, halo patterns and four volume controls are in the settings.

### Your own cards

*Settings* loads an unsigned `.fpdb` database and a deck list in the format of
`public/data/lumen.json`. Files stay on the device. Only `decks` is required. Cards without
presentation data get a generated picture and no invented text.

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
| `skip=n` | Opens a watched match at its n-th decision |
| `steps=n`, `ratio=x` | n animation steps per picture and at most x pixels per point, for software renderers |
