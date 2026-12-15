# Fine Print web table

The Vite app uses the local `@fineprint/wasm` npm package. Build from the repository root with Node 24, npm and the repository's Rust toolchain.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked --version 0.2.130
npm ci --ignore-scripts --prefix bindings/wasm-js
npm run build --prefix bindings/wasm-js
cargo xtask demo-db
cd clients/web
npm ci --ignore-scripts
npm run demo
npm run build
npm run preview
```

Choose a format and assign each seat to a human or bot. The engine supplies the format names and player counts. The synthetic decks do not use an external ban list. A single human sees their own hand. Games with multiple humans pause behind a handoff screen whenever the chooser changes. Pass the device before pressing **Show my hand**. Bot-only matches show a spectator view and run at high speed by default. Use **Watch turns** to slow playback. All bot seats share one seeded decision stream. The engine’s demo policy prioritizes playing lands, casting spells and attacking. It receives the match seed and uses its bitwise complement for choices, matching the demo deck sweep.

With one human against bots, **Streamlined play** starts enabled. It passes priority when your only options are passing or basic mana taps, and handles ordinary spell payments after you make your choices. Turn it off at setup to start with manual priority and payment. Shared-device matches start with both preferences off for everyone.

### Playing at the table

- Hover over a card or focus it with Tab for a preview. Click its **ⓘ**, right-click or press **I** while focused for full details.
- At priority, tap a highlighted card to take its action. Play a land by tapping it in hand or dragging it onto your own battlefield. Tap a land on the battlefield to activate its offered ability. When several actions are available, choose one in the picker.
- Drag a highlighted spell onto your own battlefield to request automatic mana payment. Choose any required modes and targets as usual. Once you finish those choices, the game can use your mana pool and tap sources to pay immediately. If there is no safe automatic payment, the payment panel stays open. To select sources yourself, uncheck **Auto-tap on click** and click or tap the spell instead.
- Tap a highlighted player or card to select it as a target, then use **Confirm targets**. During payment, tap highlighted mana sources in order and choose **Pay selected**, or use **Auto-pay** when offered. The decision panel shows the same selections.
- To attack, click an eligible creature. If several defenders are available, choose from the picker or use the panel. Press **Declare attackers** to commit.
- To block, drag a blocker onto a highlighted attacker, or tap the two creatures in either order. Press **Escape** or tap the first creature again to cancel the pick. You can also use the decision panel with a keyboard.
- Select a pair again to remove it. A blocker that can cover only one attacker switches when you choose a new one. Use **Undo block** to reverse the last change or **No blocks** to clear all assignments. Review the draft above **Declare blockers** and press that button to confirm, including when you want no blocks.
- Press **Space** to pass priority with the page focused. Press **Escape** to dismiss a preview or dialog, or to cancel a pending cast announcement. All decisions remain available in the panel.

When casting from priority, use **Cancel cast** while choosing modes, costs, targets or how to divide an effect. This returns you to the same priority decision. At payment, **Cancel** is available only when the engine allows it. Spells already cast cannot be taken back.

### Reading the board

Creatures face the center. Lands and other permanents have separate rows. An attached card appears as a strip under its host. Hover over either card or focus it with Tab to highlight the relationship. Open the details to see the names.

The stack lists pending spells and abilities from the top down. Each entry shows its controller and targets. Arrows point to visible targets. Hover over an entry or its destination to trace the connection. An unavailable target is labeled without guessing its identity.

During combat, matching numbers and arrows pair attackers with their blockers. Dashed lines show draft assignments. Solid lines show confirmed blocks. Each blocker counts once even when its badge lists several attacks. Hover over a participant or focus a combat summary row to highlight the group. An attacker that stays blocked after its blocker leaves is marked separately from unblocked attackers. In solo play the game pauses when a bot blocks, before damage. Use **Hold priority** to turn off automatic passes, then **Continue combat** to resume at the pending decision. Continuing never submits a choice. The combat report keeps the latest matchups, changes in life totals, marked damage and departures from the battlefield. The report and match log scroll independently of the board.

### Match preferences

These settings apply to your seat for this match.

- **Auto-tap on click** requests automatic mana payment for spells you start by click, tap, keyboard or the decision panel. You can change this setting while choosing targets without losing your selections. Dropping a spell always requests automatic payment.
- **Auto-pass when I have no actions** skips pauses when you can only pass or tap for basic mana. Other activated abilities still pause the game unless you also enable the next setting.
- **Auto-pass when only abilities are available** skips windows with at least one activated ability and no other action besides passing. This includes **all activated abilities**, even nonmana abilities.

The game still stops for lands you can play, spells you can cast, special actions and other decisions. During streamlined play, **Pause** stops automatic passes and bots until you press **Resume**. Press **Hold priority** to clear both auto-pass settings for the indicated seat. This leaves your payment preference unchanged. On a private passing screen, holding priority returns to handoff before the player sees their cards.

The engine classifies priority windows, recommends payments, and checks mulligans and card selections for the current decision. The table applies your preferences, displays selection totals and sends each accepted action through the same match session. When the engine offers no payment plan, choose your sources in the panel.

This is a trusted local table. Redaction protects what appears on screen. Anyone with developer access to the host device can inspect the engine's memory. The match log keeps the most recent 80 entries on screen and uses generic labels for private decisions. The final result includes the state hash.

**Import a collection** accepts an unsigned client-built `.fpdb` and a corresponding JSON file with `decks` containing one or more objects with `name`, `description` and `deck`. A deck has `main` and `sideboard` arrays of `{cardDefId,count}` entries. Use the generated `target/demo/decks.json` from the repository root as a sample. The optional `cards` map provides display names and descriptions by definition ID. Client files remain in browser memory. Keep them outside the public assets and repository.

## Verification

From `clients/web`, after the build above, run:

```sh
npm run parity
npx --no-install playwright install --with-deps chromium firefox webkit
npm test
```

`npm run parity` generates a separate synthetic test collection in the repository’s `target/client-matrix` directory. The native example runs a seed-42 bot game to completion for each registered format through the shared Rust binding. It records each final hash, decision count and outcome in `target/parity.json`. Playwright checks that the format picker matches the engine registry and that the built app reproduces every result in Chromium, Firefox and WebKit.

The browser starts Standard with the packaged demo, then imports `matrix.fpdb` and its matching `decks.json` through the collection picker for the remaining bot games. The native reference uses the same files. The test collection uses faster creatures to keep full-game checks practical. It stays outside the published app.

All human interactions and file-validation tests use the packaged demo. The tests play a land and exercise concession from every private seat in each default table. They also play both seats against a bot in a duel, pass priority from two human seats during a bot’s turn in multiplayer, check that handoffs hide private information, and import malformed and valid databases. All demo definitions are synthetic.

Choose Multiplayer for a free-for-all or select a Commander format. The
packaged collection selects four seats and the matching deck lists. Change
Players to choose a different supported count. Select Human or Bot separately
at every seat, then start. Pass the device before revealing each hand. The
board displays command-zone cards and tracks the active and priority seats.
