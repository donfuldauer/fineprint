// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import "@fontsource-variable/manrope/index.css";
import "@fontsource/spectral/latin-500.css";
import "./style.css";
import init, {
  RulesEngine,
  type Deck,
  type Format,
  type Integer,
} from "@fineprint/wasm";
import { button, el, field, select, title } from "./ui";
import { landscape } from "./art";
import { play } from "./table";

type Listing = { name: string; description: string; deck: Deck };
export type Pack = {
  decks: Listing[];
  byFormat?: Record<string, Listing[]>;
  formatId?: string;
  cards?: Record<string, { name?: string; description?: string }>;
};
const app = document.querySelector("main")!;
const status = document.querySelector("#status")!;
const info = (text: string) => {
  status.textContent = text;
};

async function load(path: string) {
  const response = await fetch(import.meta.env.BASE_URL + "demo/" + path);
  if (!response.ok)
    throw new Error(
      "Demo unavailable. Build the demo database or import your own.",
    );
  return response;
}

function validatePack(value: unknown): Pack {
  const data = value as Pack;
  if (
    !Array.isArray(data?.decks) ||
    !data.decks.length ||
    data.decks.length > 100
  )
    throw new Error("Choose a deck file with a decks array.");
  for (const group of [data.decks, ...Object.values(data.byFormat ?? {})]) {
    if (!Array.isArray(group) || !group.length || group.length > 100)
      throw new Error("Invalid format deck list.");
    for (const listing of group) {
      if (
        typeof listing?.name !== "string" ||
        !Array.isArray(listing.deck?.main) ||
        !Array.isArray(listing.deck?.sideboard)
      )
        throw new Error(
          "Each named deck must include main and sideboard lists.",
        );
    }
  }
  return data;
}

const demo = async () => ({
  db: new Uint8Array(await (await load("demo.fpdb")).arrayBuffer()),
  pack: validatePack(await (await load("decks.json")).json()),
  label: "Demo collection",
});

type Collection = Awaited<ReturnType<typeof demo>>;

function importPanel(
  onLoad: (data: Collection) => void,
  report: (err: unknown) => void,
) {
  const section = el("details", "imports");
  const db = el("input"),
    decks = el("input");
  db.type = decks.type = "file";
  db.accept = ".fpdb";
  decks.accept = ".json";
  const submit = button("Load collection", async () => {
    try {
      const file = db.files?.item(0),
        list = decks.files?.item(0);
      if (!file || !list)
        throw new Error("Select both a .fpdb and a decks.json file.");
      if (file.size > 128 * 1024 * 1024 || list.size > 1024 * 1024)
        throw new Error(
          "Use a database under 128 MB and a deck file under 1 MB.",
        );
      const collection = {
        db: new Uint8Array(await file.arrayBuffer()),
        pack: validatePack(JSON.parse(await list.text())),
        label: file.name,
      };
      if (section.isConnected) onLoad(collection);
    } catch (err) {
      report(err);
    }
  });
  section.append(
    el("summary", "", "Import a collection"),
    el("p", "hint", "Local files stay in this browser."),
    field("Card database (.fpdb)", db),
    field("Deck lists (.json)", decks),
    submit,
    button("Restore demo", async () => {
      try {
        const collection = await demo();
        if (section.isConnected) onLoad(collection);
      } catch (err) {
        report(err);
      }
    }),
  );
  return section;
}

function lobby(engine: RulesEngine, collection: Collection, formats: Format[]) {
  const { pack } = collection;
  const panel = el("section", "panel");
  const message = el("p", "error");
  message.role = "alert";
  const seed = el("input");
  seed.inputMode = "numeric";
  seed.id = "seed";
  const seedLabel = el("label", "", "Seed");
  seedLabel.htmlFor = seed.id;
  seed.value = "42";
  seed.title = "Use the same seed and decks to replay a deal.";
  const shuffle = button(
    "⤨",
    () => {
      seed.value = String(crypto.getRandomValues(new Uint32Array(1))[0]);
    },
    "shuffle",
  );
  shuffle.setAttribute("aria-label", "Randomize seed");
  shuffle.title = "Deal a different opening hand";
  const mode = select(
    formats.map((f) => title(f.formatId)),
    Math.max(
      0,
      formats.findIndex((f) => f.formatId === pack.formatId),
    ),
  );
  const seats = el("div", "seats");
  const count = select([]);
  const choices: { human: boolean; deck: number }[] = [];
  const streamlined = el("input");
  streamlined.type = "checkbox";
  const help = el("small");
  help.id = "flow-help";
  streamlined.setAttribute("aria-describedby", help.id);
  const flowSetting = el("div", "flow-setting",
    el("label", "", streamlined, "Streamlined play"), help,
  );
  let preferFlow = true;
  streamlined.onchange = () => { preferFlow = streamlined.checked; };
  function refreshFlow() {
    const eligible = choices.length > 1 && choices.filter((c) => c.human).length === 1;
    streamlined.disabled = !eligible;
    streamlined.checked = eligible && preferFlow;
    help.textContent = eligible
      ? "Auto-tap for spells on click. Pass automatically when you have no actions or only basic mana taps."
      : "Available when one human plays against bots.";
  }
  const art = el("div", "duel");
  const intro = el(
    "section",
    "intro",
    el("div", "eyebrow", "Local table"),
    el("h1", "", "Deal a new game"),
    art,
    el(
      "p",
      "introCopy",
      "Play a friend on this device, take on a bot or watch a match unfold.",
    ),
  );
  const quickStart = el(
    "details", "quick-start",
    el("summary", "", "How to play your first turn"),
    el("ol", "",
      el("li", "", "For a practice match, keep the default seats and press Start game. Use the shuffle button for a different deal."),
      el("li", "", "Hover over cards or tap the little i for details. Keep your opening hand or take a mulligan."),
      el("li", "", "Pass priority until a land lights up. Drag it onto your battlefield or tap the card to play it."),
      el("li", "", "Tap a lit spell to cast it, then confirm any targets or cancel. Dragging a spell always tries to pay automatically. For manual payment, turn off Auto-tap on click and tap the spell."),
      el("li", "", "Pass priority to let the other players respond. Auto-pass can skip pauses when all you can do is tap for mana."),
    ),
  );
  const guide = el("p", "mode-guide");
  const descriptions: Record<string, string> = {
    "two-headed-giant": "Adjacent seats share a turn and life total. Choose a controller for each hand.",
    archenemy: "Seat 1 uses the scheme deck. The other seats take their turns together.",
    planechase: "Inspect the current plane in Command. Roll the planar die from your available actions.",
    commander: "Cast your leader from Command. The table tracks commander damage separately.",
    brawl: "Choose a commander deck and follow your leader in the Command zone.",
    oathbreaker: "Your leader and signature spell begin in Command.",
    multiplayer: "Every seat plays independently. Other players can respond during your turn.",
    vanguard: "Your avatar adjusts your starting resources and stays in Command.",
    conspiracy: "Choose your agendas before the opening hand. Pass the device for hidden choices.",
    ante: "Cards at stake are visible to the table. Only the local game is affected.",
    unset: "Open Attractions and follow the visit and sector prompts.",
    digital: "Play with generated cards and private choices on this device.",
    subgame: "A nested game can temporarily take over the table. Finish it to resume the original game.",
  };
  let pool = pack.decks;
  let defaultDecks: number[] = [];
  function showDecks() {
    art.replaceChildren();
    for (const [i, choice] of choices.slice(0, 4).entries()) {
      const deck = pool[choice.deck];
      const card = el(
        "div",
        "cover",
        landscape(deck.name, choice.deck % 2 === 0 ? "R" : "G"),
        el(
          "div",
          "coverText",
          el("span", "eyebrow", "Seat 0" + (i + 1)),
          el("strong", "", deck.name),
        ),
      );
      art.append(card);
    }
    art.classList.toggle("party", choices.length > 2);
    if (choices.length > 1)
      art.append(
        el(
          "span",
          "versus",
          choices.length === 2 ? "vs" : String(choices.length),
        ),
      );
  }
  function showSeats() {
    const n = Number(count.value) + formats[mode.selectedIndex].players.min;
    seats.replaceChildren();
    choices.length = Math.min(choices.length, n);
    for (let i = 0; i < n; i++) {
      const current = (choices[i] ??= {
        human: i === 0,
        deck: defaultDecks[i] ?? i % pool.length,
      });
      const who = el("div", "segmented");
      who.setAttribute("aria-label", "Player " + (i + 1) + " control");
      who.role = "group";
      function update(human: boolean) {
        current.human = human;
        refreshFlow();
        who.children[0].setAttribute("aria-pressed", String(human));
        who.children[1].setAttribute("aria-pressed", String(!human));
      }
      who.append(
        button("Human", () => update(true)),
        button("Bot", () => update(false)),
      );
      update(current.human);
      const decks = select(
        pool.map((x) => x.name),
        current.deck,
      );
      decks.setAttribute("aria-label", "Player " + (i + 1) + " deck");
      const caption = el(
        "small",
        "",
        String(pool[current.deck].description ?? ""),
      );
      decks.onchange = () => {
        current.deck = decks.selectedIndex;
        caption.textContent = String(pool[current.deck].description ?? "");
        showDecks();
      };
      seats.append(
        el(
          "section",
          "seat",
          el(
            "div",
            "row",
            el(
              "strong",
              "",
              el("b", "medal", String(i + 1)),
              "Player " +
                (i + 1) +
                (formats[mode.selectedIndex].formatId === "two-headed-giant"
                  ? " · Team " + (Math.floor(i / 2) + 1)
                  : formats[mode.selectedIndex].formatId === "archenemy"
                    ? i === 0 ? " · Archenemy" : " · Coalition"
                    : ""),
            ),
            who,
          ),
          decks,
          caption,
        ),
      );
    }
    showDecks();
  }
  function formatChanged() {
    const currentFormat = formats[mode.selectedIndex];
    const { min, max } = currentFormat.players;
    guide.textContent = descriptions[currentFormat.formatId] ??
      "Pass the device between human seats, or set all seats to Bot to watch.";
    const listings = pack.byFormat?.[currentFormat.formatId] ?? pack.decks;
    pool = listings.filter(
      (listing, i) =>
        listings.findIndex(
          (x) =>
            x.name === listing.name &&
            JSON.stringify(x.deck) === JSON.stringify(listing.deck),
        ) === i,
    );
    // The native reference uses the original deck order, including repeated
    // listings and the separate command deck on the first Archenemy seat.
    defaultDecks = listings.map((listing) =>
      pool.findIndex((entry) =>
        entry.name === listing.name &&
        JSON.stringify(entry.deck) === JSON.stringify(listing.deck)),
    );
    choices.forEach((choice, i) => {
      choice.deck = defaultDecks[i] ?? i % pool.length;
    });
    count.replaceChildren();
    for (let i = min; i <= max; i++)
      count.add(new Option(String(i), String(i - min)));
    count.disabled = min === max;
    count.selectedIndex = Math.max(min, Math.min(max, listings.length)) - min;
    showSeats();
  }
  mode.onchange = formatChanged;
  count.onchange = showSeats;
  formatChanged();
  const start = button(
    "Start game   →",
    () => {
      try {
        if (
          !/^\d{1,20}$/.test(seed.value) ||
          BigInt(seed.value) > 0xffffffffffffffffn
        )
          throw new Error("Enter an unsigned 64-bit seed.");
        // The packaged synthetic decks have no accompanying external ban list.
        const format = { ...formats[mode.selectedIndex], banlistRef: null };
        const decks = choices.map(({ deck }, i) => {
          const selected = pool[deck].deck;
          if (format.formatId !== "archenemy") return selected;
          // The first seat holds the scheme deck even after a main deck swap.
          const schemes = pool.find((x) => x.deck.commandZone?.length);
          return {
            ...selected,
            commandZone: i === 0 ? schemes?.deck.commandZone : [],
          };
        });
        decks.forEach((deck, i) => {
          const result = engine.validateDeck(deck, format);
          if (!result.valid)
            throw new Error(
              "Player " +
                (i + 1) +
                " has an invalid deck. " +
                JSON.stringify(result.errors, (_k, v) =>
                  typeof v === "bigint" ? String(v) : v,
                ),
            );
        });
        const value: Integer = BigInt(seed.value);
        const session = engine.createMatch(
          { format, decks, startingPlayer: null },
          value,
        );
        const players = engine.getPlayers(session);
        const humans = new Set(players.filter((_, i) => choices[i].human));
        window.scrollTo(0, 0);
        play({
          app,
          database: collection.db,
          engine,
          session,
          humans,
          streamlined: streamlined.checked,
          players,
          seed: value,
          format: format.formatId,
          info,
          pack,
          restart: () => open(collection),
        });
      } catch (err) {
        message.textContent = String(err);
      }
    },
    "primary start",
  );
  panel.append(
    el(
      "div",
      "row",
      el("h2", "", "Match setup"),
      el("small", "", collection.label),
    ),
    el(
      "div",
      "settings",
      field("Format", mode),
      field("Players", count),
      el("div", "field", seedLabel, el("div", "seed", seed, shuffle)),
    ),
    guide,
    seats,
    flowSetting,
    message,
    start,
    quickStart,
    importPanel(open, (e) => {
      message.textContent = String(e);
    }),
  );
  app.className = "lobby";
  delete app.dataset.viewer;
  delete app.dataset.format;
  app.replaceChildren(intro, panel);
}

let current: RulesEngine | undefined;
function open(collection: Collection) {
  const engine = new RulesEngine();
  try {
    const result = engine.registerCardDatabase(collection.db);
    if (result.rejected.length) throw new Error(result.rejected[0].reason);
    const formats = engine.getFormats();
    if (!formats.length) throw new Error("No playable formats in this engine.");
    lobby(engine, collection, formats);
    current?.free();
    current = engine;
    info("●   Engine ready");
  } catch (error) {
    engine.free();
    throw error;
  }
}

async function boot() {
  await init();
  try {
    open(await demo());
  } catch (err) {
    info("Engine ready");
    const note = el("p", "error", String(err));
    const imports = importPanel(open, (e) => {
      note.textContent = String(e);
    });
    imports.open = true;
    app.replaceChildren(
      el(
        "section",
        "panel fallback",
        el("h2", "", "Bring a collection"),
        note,
        imports,
      ),
    );
  }
}
boot().catch((err) => {
  info("Loading failed");
  app.replaceChildren(el("p", "error", String(err)));
});
