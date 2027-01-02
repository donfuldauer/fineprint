# Lumen in Godot

This is the native version of [Lumen](../lumen/README.md), the showcase client of the Fine Print
rules engine, made with Godot 4.7. It is the same game: the same table, places, companions, cards,
effects, sounds, menus and controls. It is built the way a game team works, with scenes, materials,
animations and sound buses that you open and change in an editor.

The rules engine runs inside the app as a Rust library. There is no server and nothing is sent
anywhere.

## Run it

You need Godot 4.7.2 (the standard edition, not .NET) as `godot` or in `$GODOT`, Node.js 22 and the
Rust toolchain of this repository. The computer needs a graphics card with Vulkan, Direct3D 12 or
Metal.

```bash
clients/lumen-godot/tools/build.sh --prepare
```

```bash
godot --path clients/lumen-godot
```

On Windows run `powershell -ExecutionPolicy Bypass -File clients\lumen-godot\tools\build.ps1 -Prepare`.

The first command builds the card database, copies it and the pictures from the web version to
`shared/`, builds the extension and imports all assets. Run it again after a change to the engine,
the extension or the cards. [Play](../lumen/README.md#play) lists the controls.

## Build or import a deck

**Deck builder** on the home screen opens the decks of a format. Start a new one, import a list, edit
one of yours or a copy of a supplied one. **Play** and the **Gallery** lead here too. The builder works
as in the web client, whose README describes the
[search, the filters and the deck](../lumen/README.md#deck-builder).

On narrow screens, switch between **Collection** and **Your deck**. Tab moves through controls and
Enter activates a focused button. Escape leaves the builder and keeps the draft.

**Import list** accepts pasted text or a local file up to 2 MiB, including plain text, CSV, TSV,
JSON, DEK and Cockatrice XML. Review the matched cards and warnings before replacing a draft.
Import uses only the open collection. Local decks and the draft are stored per database and format
in the Godot user data directory, separate from the original collection and active match. An
unfinished deck can be saved, but not chosen for play.

## Your own cards

*Settings > Collection* imports a card database and its deck list. It shows each step and how far it is,
and **Cancel** gives up at any time. An import goes on when you leave the settings. New cards that are
ready during a match or while the deck builder holds an unsaved draft wait until you leave it.

The game keeps a copy of the imported files beside its settings and opens them again at the next start,
which is faster than the first time. Should it take long, the loading screen offers to start with the
showcase set. If the copy is damaged, the game starts with the showcase set and asks you to import the
files again. A newer version of the game opens the same copy. If some of its cards need a card update
first, the settings say how many, and those have no abilities until then.

**Card update** takes a small `.fpup` file that brings the imported cards up to date. Your saved decks
stay, and cards that the update does not know are left alone. **Use the showcase set** deletes the copy.

Lines that the engine can't read yet do nothing. Play counts the cards of the chosen decks that have such
lines and lists them, and the enlarged card names them in the gallery and in a match.

## Graveyards and exile

Click a pile to see its cards. A pile glows when one of them can be played. In the open pile, click a
glowing card to play it, or right click to read it.

## Best of 3

With two players, *Play* offers best of 1 or best of 3. The first player with two wins takes the match,
and a drawn game is played again. Between games you can swap cards with your sideboard, and the engine
checks the deck. The loser of the last game chooses who starts. Computer players keep their decks and
always choose to start. On a shared device each deck stays covered until its owner confirms.

## Settings of a match

*Settings > Play* has automatic pass and automatic payment, and three more stops that are off at first:
the order of cards that go to a graveyard together, your own spells, and the end step. A pass is never
automatic while you have mana in your pool. Automatic payment only taps lands that just make mana. Anything
else is shown first, and **Pay** does it. When a game is over, **Save replay** writes its log to a
file. That file holds every hidden card, so it is not offered during a game.

## Open it in the editor

```bash
godot --editor --path clients/lumen-godot
```

Prepare the project first. Without the extension the scripts of the match don't compile, and without
`shared/` there are no cards. F5 starts the game, F6 the open scene. Scenes in `lab/` show one module at
a time, and the comment at the top of each script lists its options.

## Build the app

Install the export templates once, in the editor under *Editor > Manage Export Templates*. Then:

| System | Command | Result |
|---|---|---|
| Linux x86_64 | `tools/build.sh` | `build/linux/lumen.x86_64`, with its data and the extension beside it |
| macOS, Apple and Intel | `tools/build.sh` | `build/macos/Lumen.zip` with `Lumen.app` |
| Windows x86_64 | `tools\build.ps1` | `build\windows\Lumen.exe`, with its data and the extension beside it |

Run it on a system with a screen: Godot only bakes the shaders into the app when it has a graphics
card to ask, and without them the first start takes longer. The last line of the script tells how many
it baked. CI has virtual graphics and builds without them where those are not enough.

The app needs macOS 13 on Apple processors: for older systems Godot bakes shaders that Metal refuses,
and the table is missing from the match.

Build on the system you target, because the extension is compiled there. The version of all three is
`config/version` in `project.godot`.

On macOS the app shows its logo in a small window of the system as soon as the extension is loaded
(`rust/src/splash.rs`), because Godot opens its own window later. It goes away with the first picture of
the loading screen, and after 30 seconds in any case. The editor and headless runs never show it.

The first start of an app also prints that a cached shader can't be read. It is Godot's own volumetric fog
shader, which the export bakes in a form that Godot 4.7.2 can't read back. Godot then compiles it itself
in about a second, once, so nothing has to be done.

The apps have no certificate. macOS apps carry an ad-hoc signature, so macOS stops a downloaded one
until its user allows it under *Privacy & Security*, and Windows shows a warning. To distribute an app,
sign it with a certificate of your own, and never put it or its password into `export_presets.cfg`:
Godot keeps secrets in `.godot/export_credentials.cfg`, which git ignores. Also add the
[license notices of Godot](https://docs.godotengine.org/en/stable/about/complying_with_licenses.html).
The font licenses are inside the app.

## Test

```bash
clients/lumen-godot/tools/check.sh
```

It runs every test. No display is needed. One part alone, as the workflow does on separate machines:

| Part | Tests |
|---|---|
| `check.sh rust` | Format, lints and tests of the extension |
| `check.sh parts` | The engine inside Godot, the interface, the cards. New `*_test.gd` files in `tests/` run too |
| `check.sh places` | The battlefields and companions, from `lab/` |
| `check.sh game` | The real game with mouse and keyboard, that nothing hidden reaches a script, and that nothing is left after a match or after closing the window |
| `check.sh matches` | Whole matches between computer players |

A new test of the game (`tests/game`, extends `GameTest`) needs a line in `check.sh`.

To see a whole match from a terminal, with a line for every turn:

```bash
build/linux/lumen.x86_64 --headless --max-fps 60 -- watch seed=7 steps=20 quit=end
```

All options are in [`game/launch_options.gd`](game/launch_options.gd).

| Tool | Purpose |
|---|---|
| `tools/shot.sh` | Photographs a scene. It needs `xvfb-run` and a Vulkan driver, which can be a software one |
| `tools/parity.mjs` | Repeats matches of the web version in the native host and compares every frame |
| `tools/icons.gd` | Draws the icon files again after a change to `app/icon.svg` |

The workflow `lumen-godot.yml` tests on Linux, then builds the app on all three systems and lets it
play a match to the end. Its Windows and macOS runners have no graphics card that Godot supports, so
the app only draws on Linux, with software rendering.

## Replace an asset

Replace the file, keep its name, and Godot imports it again. No code changes.

| To change | Edit |
|---|---|
| A model | The `.glb` in `battlefields/<id>/models` or `companions/<id>`. Keep the node names, because scenes and animations refer to them |
| The look of a surface | The `.tres` material beside it, in the inspector |
| A texture | The file in `textures/`. Its `.import` file holds mipmaps and compression |
| Light, fog and colors of a place | `stage/moods/<id>.tres`. Open `stage/stage.tscn` to see it |
| A particle effect | Its scene in `vfx/` |
| A sound or music | The `.ogg` in `audio/`. The mix is `audio/bus_layout.tres` |
| The look of the interface | `ui/theme.tres`, icons in `ui/icons` |
| A card picture | `clients/lumen/public/art`, then `node tools/sync.mjs`. Both versions use it |
| The portraits to choose from | `clients/lumen/src/portraits.json`, then `node tools/portraits.mjs` there and `node tools/sync.mjs` here. Both versions use it |
| The app icon | `app/icon.svg`, then `godot --headless --path . --script res://tools/icons.gd` |

Models and sounds were exported from the web version, see [tools/export](tools/export/README.md).
Running an export again overwrites a file that you replaced by hand.

## Layout

| Path | Contents |
|---|---|
| `core/` | Contracts between the modules |
| `rust/` | The extension: match host, computer players, hidden information |
| `game/` | Main scene, match flow, table, input, storage |
| `stage/` | Camera, light, post-processing, quality tiers |
| `cards/`, `vfx/`, `battlefields/`, `companions/`, `audio/`, `ui/` | One module each |
| `app/` | App icons |
| `lab/`, `tests/`, `tools/` | Benches, tests and tools. Not part of the app |
| `shared/` | Card data and pictures of the web version, copied by `tools/sync.mjs`. Not committed |

[DESIGN.md](DESIGN.md) holds the architecture, conventions and budgets. All cards, names, pictures and
sounds are original.

## Web or native?

Both versions use the same rules engine and look alike, so you can compare how they are made.

| | [Web version](../lumen/README.md), Three.js | This version, Godot |
|---|---|---|
| Players get it | From a link. Touch screens work too | By a download for each system. No phone build is set up |
| Size | About 10 MB to download | About 165 MB to download, 255 MB on disk. Godot is a sixth of it |
| Updates | The next visit has them | You ship a new build, or build an updater |
| Trust | The browser isolates it | Without paid certificates, Windows and macOS warn about it |
| Rules engine | WebAssembly in a worker | A native library on a thread of its own |
| Hardware | WebGL 2, nearly everywhere | Vulkan, Direct3D 12 or Metal for this renderer |
| Rendering | What WebGL 2 can do | Also compute shaders, volumetric fog and particles that live on the graphics card |
| Changing a look | Edit TypeScript or a shader, and the page reloads | Move a slider in the inspector. Artists need no code |
| Who can work on it | Web developers with 3D knowledge | A game team: artists, animators, sound designers and programmers |
| Reviewing changes | All of it is readable code | Scenes are text but long, and models and sounds are binary files |
| Interface and accessibility | HTML: screen readers, zoom, translation and text selection come with the browser | Godot's own controls. Their screen reader support is young, and nobody has tested it here |
| Automatic tests | Playwright plays the real page in three browsers | Headless tests of modules. Pictures need a virtual display and are slow |
| Tools to build it | Node.js, Rust, wasm-bindgen | Godot and its templates (1.3 GB to download), Rust, Node.js, and a computer or runner for each system |
| Repository | Small: models and sounds are made by code at run time | Up to 65 MB of assets are committed |

**Take the web version** when people should play within seconds of a click, on any device, or when a
small team of programmers makes the whole game.

**Take the native version** when you sell or install a desktop game, when artists and sound designers
own its content, or when you want effects beyond WebGL 2.

Godot can also export to the web, but not this project as it is: the Forward+ renderer, compute
shaders and the threads of the extension don't work there without a rewrite.

If you only need rules and have your own engine, neither client is the place to start. Use the
bindings for [WebAssembly](../../bindings/wasm-js/README.md) or [.NET](../../bindings/dotnet/README.md),
or the Rust crates.
