// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Color, Mesh, MeshStandardMaterial, PlaneGeometry, Vector3 } from "three";
import { createCards, manaGlyph, setHaloPatterns } from "../cards";
import type { CardFace, CardObject, CardStatus, CardStyle, Halo, ManaColor, Rarity } from "../contracts";
import type { Lab } from "./main";

type Row = [string, string, string, string, number | null, number | null, Rarity, string?, string?];
/** Showcase cards (DESIGN.md) with rules text long enough to test the type. */
const ROWS: Row[] = [
  ["ixaru", "Ixaru, the Rooted Sun", "{4}{G}{W}", "Legendary Creature — Titan", 7, 7, "mythic", "Vigilance, trample, indestructible", "The oldest temple was built around him, and then it was built out of him."],
  ["dawnpetal_scout", "Dawnpetal Scout", "{W}", "Creature — Scout", 1, 2, "common", "Vigilance", "First light, first eyes."],
  ["mossveil_caller", "Mossveil Caller", "{1}{G}", "Creature — Druid", 2, 2, "common", "When Mossveil Caller enters, create a 1/1 green Canopy Sprout creature token.", "She hums, and the moss remembers the tune."],
  ["gilded_antlerking", "Gilded Antlerking", "{2}{G}{W}", "Creature — Elk Noble", 4, 4, "rare", "Vigilance, lifelink"],
  ["verdant_surge", "Verdant Surge", "{G}", "Instant", null, null, "common", "Target creature gets +3/+3 until end of turn.", "The jungle does not ask twice."],
  ["sunken_sanctum", "Sunken Sanctum", "{2}{W}", "Enchantment", null, null, "rare", "Creatures you control get +1/+1."],
  ["gravewarden_acolyte", "Gravewarden Acolyte", "{B}", "Creature — Cleric", 1, 1, "common", "Deathtouch", "He digs with great tenderness."],
  ["countess_orsolya", "Countess Orsolya Vane", "{3}{W}{B}", "Legendary Creature — Vampire Noble", 4, 4, "mythic", "Flying, lifelink", "“You were invited. You simply did not read the whole invitation.”"],
  ["cathedral_gargoyle", "Cathedral Gargoyle", "{3}{W}", "Creature — Gargoyle", 2, 4, "rare", "Flying, indestructible"],
  ["last_bell", "The Last Bell", "{3}{W}{B}", "Sorcery", null, null, "mythic", "Destroy all creatures.", "It has rung twice before. Nobody is left who heard it."],
  ["gutterspark_runner", "Gutterspark Runner", "{R}", "Creature — Courier", 1, 1, "common", "Haste"],
  ["chrome_ronin", "Chrome Ronin", "{1}{R}", "Creature — Warrior", 2, 2, "uncommon", "First strike"],
  ["overvolt", "Overvolt", "{R}", "Instant", null, null, "common", "Overvolt deals 3 damage to any target."],
  ["kaida_nine", "Kaida-9, Storm Circuit", "{3}{U}{R}", "Legendary Creature — Ghost Pilot", 5, 4, "mythic", "Flying, haste\nWhen Kaida-9 enters, it deals 3 damage to any target.", "Nine times deleted. Nine times back online."],
  ["shardling", "Shardling", "{U}", "Creature — Elemental", 1, 1, "common", "Flying"],
  ["facet_golem", "Facet Golem", "{3}", "Artifact Creature — Golem", 3, 3, "common", "", "It was carved from a silence so deep that it still listens for the first sound."],
  ["hollow_leviathan", "Hollow Leviathan", "{4}{U}", "Creature — Leviathan", 5, 5, "rare", "Hexproof"],
  ["lucid_reservoir", "Lucid Reservoir", "{2}", "Artifact", null, null, "common", "{T}: Add {C}."],
  ["nyxaltis", "Nyxaltis, the Unlit Star", "{4}{U}{B}", "Legendary Creature — Eldritch Star", 6, 6, "mythic", "Flying, hexproof", "Astronomers mark it on their charts with a hole."],
  ["sprout", "Canopy Sprout", "", "Token Creature — Plant", 1, 1, "common", ""],
  ["bat", "Belfry Bat", "", "Token Creature — Bat", 1, 1, "common", "Flying"],
  ["drone", "Scrap Drone", "", "Token Artifact Creature — Drone", 1, 1, "common", "Flying"],
  ["sunfield", "Sunfield", "", "Basic Land — Plains", null, null, "common", "{T}: Add {W}."],
  ["tidemere", "Tidemere", "", "Basic Land — Island", null, null, "common", "{T}: Add {U}."],
  ["duskfen", "Duskfen", "", "Basic Land — Swamp", null, null, "common", "{T}: Add {B}."],
  ["emberpeak", "Emberpeak", "", "Basic Land — Mountain", null, null, "common", "{T}: Add {R}."],
  ["greenhollow", "Greenhollow", "", "Basic Land — Forest", null, null, "common", "{T}: Add {G}."],
  ["lab_epic", "Archivist of the Seventeenth Unfinished Library", "{2/W}{X}{12}{U}{B}", "Legendary Artifact Creature — Shapeshifter Wizard Advisor", 12, 13, "rare",
    "Flash, ward {2}\nWhen Archivist of the Seventeenth Unfinished Library enters, look at the top five cards of your library. Put two of them into your hand and the rest on the bottom in a random order.\n{2}{U}, {T}: Return target creature to its owner's hand. If it had a counter on it, draw a card. (Tokens cease to exist.)\nAt the beginning of your end step, untap each land you control.", "A very long flavor text that should leave first."],
  ["lab_blank", "Nameless Thing", "{1}{G}", "Creature — Beast", 3, 2, "common", "Trample"],
  ["lab_storm", "Borrowed Lightning", "{U}{R}", "Instant", null, null, "uncommon", "Draw a card, then discard a card."],
  ["lab_idol", "Idol of Small Hours", "{3}", "Artifact", null, null, "uncommon", "{T}: Add one mana of any color."],
  ["lab_pact", "Pact of Paper Kings", "{1}{W}{B}", "Enchantment", null, null, "rare", "Whenever a creature dies, you gain 1 life."],
];
const LANDS: Record<string, ManaColor> = { sunfield: "W", tidemere: "U", duskfen: "B", emberpeak: "R", greenhollow: "G" };
const TOKENS: Record<string, ManaColor[]> = { sprout: ["G"], bat: ["B"], drone: [] };
export function sample(slug: string, style: CardStyle = "standard", foil = false): CardFace {
  const [art, name, cost, typeLine, power, toughness, rarity, text = "", flavor] = ROWS.find((r) => r[0] === slug) ?? ROWS[0];
  const token = art in TOKENS;
  return {
    id: "lumen." + art, name, cost, typeLine, power, toughness, basePower: power, baseToughness: toughness, rarity, text, flavor, art, style, foil, token,
    colors: token ? TOKENS[art] : (["W", "U", "B", "R", "G"] as ManaColor[]).filter((c) => cost.includes(c)),
    types: typeLine.split(" — ")[0].toUpperCase().split(" ").filter((t) => !["LEGENDARY", "BASIC", "TOKEN"].includes(t)),
    landColors: LANDS[art] ? [LANDS[art]] : [],
  };
}

export async function run({ stage, params, ui, onStep }: Lab) {
  const id = params.get("id") ?? "hand", style = (params.get("style") ?? "standard") as CardStyle, foil = params.has("foil");
  setHaloPatterns(params.has("patterns"));
  const cards = createCards(stage);
  const floor = new Mesh(new PlaneGeometry(60, 60), new MeshStandardMaterial({ color: 0x3b4150, roughness: 0.85 }));
  floor.rotation.x = -Math.PI / 2;
  floor.receiveShadow = true;
  stage.scene.add(floor);
  const slugs = ROWS.map((r) => r[0]);
  await cards.preload(slugs.filter((s) => !s.startsWith("lab_")));

  /** Lies on the table. */
  const lay = (face: CardFace | null, x: number, z: number, status: Partial<CardStatus> = {}, mode: "card" | "tile" = "tile", scale = 1): CardObject => {
    const c = cards.create();
    c.setFace(face);
    c.setMode(mode, true);
    c.setStatus(status);
    c.group.position.set(x, 0.07, z);
    c.group.rotation.set(-Math.PI / 2, 0, status.tapped ? -Math.PI / 2 : 0);
    c.group.scale.setScalar(scale);
    stage.scene.add(c.group);
    return c;
  };
  /** Hangs square to the camera, `width` CSS pixels wide, centred at a screen position. */
  const hang = (given: CardFace | null, px: number, py: number, width: number, roll = 0, yaw = 0, pitch = 0): CardObject => {
    const c = cards.create(), { camera } = stage.rig, d = 8;
    const face = given && params.has("art") ? { ...given, art: params.get("art")! } : given;
    c.setFace(face);
    const unit = innerHeight / (2 * Math.tan((camera.fov * Math.PI) / 360) * d), k = width / unit;
    camera.add(c.group);
    c.group.position.set((px - innerWidth / 2) / unit, (innerHeight / 2 - py) / unit, -d);
    c.group.rotation.set(pitch, yaw, roll);
    c.group.scale.setScalar(k);
    return c;
  };
  const view = (x: number, y: number, z: number, tz = 0, fov = 30) =>
    stage.rig.move({ position: new Vector3(x, y, z), target: new Vector3(x, 0, tz), fov }, 0);
  const W = innerWidth, H = innerHeight;
  const unitSlugs = slugs.filter((s) => sample(s).power !== null && !(s in TOKENS) && !s.startsWith("lab_"));

  if (id === "hand") {
    const hand = ["dawnpetal_scout", "verdant_surge", "ixaru", "greenhollow", "countess_orsolya", "chrome_ronin", "shardling"];
    const lifted = 4, n = hand.length;
    const mid = (n - 1) / 2;
    hand.forEach((s, i) => {
      const k = i - mid, up = i === lifted;
      const c = hang(sample(s, style, foil), W / 2 + k * W * 0.118, H * (up ? 0.6 : 0.83) + k * k * H * 0.012, W * (up ? 0.235 : 0.17), up ? 0 : -k * 0.055);
      c.group.position.z += up ? 0.7 : i * 0.05;
      if (up) c.setPointer(0.5, 0.4);
      c.setStatus({ halo: i === 1 || i === 2 || up ? "playable" : "none" });
    });
    ["mossveil_caller", "gilded_antlerking", "bat"].forEach((s, i) => lay(sample(s, style), -2 + i * 2, -1));
  } else if (id === "one") {
    // One large card. ?card=ixaru&style=glass&px=.6&py=.3
    const c = hang(sample(params.get("card") ?? "ixaru", style, foil), W / 2, H / 2, H * 0.66);
    if (params.has("px")) c.setPointer(Number(params.get("px")), Number(params.get("py") ?? 0));
  } else if (id === "styles") {
    (["standard", "borderless", "comic", "glass", "retro"] as CardStyle[]).forEach((s, i) =>
      hang(sample(params.get("card") ?? ["ixaru", "countess_orsolya", "kaida_nine", "nyxaltis", "gilded_antlerking"][i], s, foil), W * (0.1 + i * 0.2), H / 2, W * 0.183));
  } else if (id === "spells" || id === "lands" || id === "missing" || id === "tokens") {
    const set = { spells: ["last_bell", "overvolt", "sunken_sanctum", "lucid_reservoir", "lab_epic"], lands: Object.keys(LANDS),
      missing: ["lab_blank", "lab_storm", "lab_idol", "lab_pact", "lab_epic"], tokens: ["sprout", "bat", "drone", "facet_golem", "sprout"] }[id];
    set.forEach((s, i) => hang(sample(s, params.has("style") ? style : (["standard", "borderless", "comic", "glass", "retro"] as CardStyle[])[params.has("mix") ? i : 0], foil), W * (0.1 + i * 0.2), H / 2, W * 0.183));
  } else if (id === "foil") {
    [-0.5, -0.25, 0, 0.25, 0.5].forEach((a, i) => hang(sample(["ixaru", "countess_orsolya", "nyxaltis", "kaida_nine", "tidemere"][i], params.has("style") ? style : "borderless", true), W * (0.1 + i * 0.2), H / 2, W * 0.183, 0, a, a * 0.5));
  } else if (id === "depth") {
    // The same card from five angles: the window effect.
    [-0.7, -0.35, 0, 0.35, 0.7].forEach((a, i) => hang(sample(params.get("card") ?? "ixaru", style, foil), W * (0.1 + i * 0.2), H / 2, W * 0.183, 0, a));
  } else if (id === "tiles") {
    view(0, 9.5, 7);
    const buffed = { ...sample("dawnpetal_scout"), power: 4, toughness: 5 };
    const row = [sample("ixaru"), sample("countess_orsolya", "borderless"), sample("kaida_nine", "comic"), sample("nyxaltis", "glass"), sample("gilded_antlerking", "retro"), sample("facet_golem", "standard", true)];
    row.forEach((f, i) => lay(f, -3.1 + i * 1.24, -1.4));
    [buffed, sample("sprout"), sample("bat"), sample("drone"), sample("lucid_reservoir"), sample("sunken_sanctum")].forEach((f, i) => lay(f, -3.1 + i * 1.24, 0,
      i === 0 ? { counters: { "+1/+1": 3 }, keywords: ["VIGILANCE"] } : i === 4 ? { counters: { charge: 4 } } : {}));
    Object.keys(LANDS).forEach((s, i) => lay(sample(s, i === 4 ? "glass" : i === 2 ? "borderless" : "standard"), -2.6 + i * 1.3, 1.4, { tapped: i === 1 }));
  } else if (id === "statuses") {
    view(0, 10, 7.2);
    const all: [string, Partial<CardStatus>, CardStyle?][] = [
      ["mourning", { keywords: ["FLYING"] }], ["gravewarden_acolyte", { keywords: ["DEATHTOUCH"] }], ["gilded_antlerking", { keywords: ["LIFELINK"] }],
      ["mossveil_caller", { summoningSick: true }], ["cathedral_gargoyle", { keywords: ["INDESTRUCTIBLE"] }], ["hollow_leviathan", { keywords: ["HEXPROOF"] }],
      ["chrome_ronin", { keywords: ["FIRST_STRIKE"] }], ["chrome_ronin", { keywords: ["DOUBLE_STRIKE"] }], ["lab_blank", { keywords: ["TRAMPLE"] }],
      ["gutterspark_runner", { keywords: ["HASTE"] }], ["dawnpetal_scout", { keywords: ["VIGILANCE"] }], ["facet_golem", { keywords: ["MENACE"] }],
      ["facet_golem", { damage: 1 }], ["ixaru", { damage: 5 }], ["countess_orsolya", { keywords: ["FLYING", "LIFELINK"], summoningSick: true }],
      ["ixaru", { keywords: ["VIGILANCE", "TRAMPLE", "INDESTRUCTIBLE"], damage: 3 }], ["gravewarden_acolyte", { keywords: ["DEATHTOUCH", "MENACE", "FIRST_STRIKE", "LIFELINK", "HASTE"] }], ["dawnpetal_scout", { keywords: ["REACH", "DEFENDER", "WARD"] }],
    ];
    all.forEach(([s, st, y], i) => lay(sample(s === "mourning" ? "countess_orsolya" : s, y ?? style), -3.9 + (i % 6) * 1.56, -1.75 + Math.floor(i / 6) * 1.65, st));
  } else if (id === "close") {
    // Three large tiles. ?kw=FIRST_STRIKE;TRAMPLE,MENACE;sick
    view(0, 4.2, 3.1);
    (params.get("kw") ?? "FIRST_STRIKE;INDESTRUCTIBLE;DEATHTOUCH").split(";").forEach((k, i) => lay(sample(["chrome_ronin", "cathedral_gargoyle", "gravewarden_acolyte"][i % 3], style), -1.7 + i * 1.7, 0,
      { keywords: k.split(","), summoningSick: k.includes("sick"), damage: k.includes("hurt") ? 1 : 0 }));
  } else if (id === "states") {
    view(0, 10, 7.2);
    (["none", "playable", "target", "selected", "attacking", "blocking", "source", "danger"] as Halo[]).forEach((halo, i) => {
      lay(sample(unitSlugs[i + 1], style), -3.9 + (i % 4) * 1.6, i < 4 ? -1.7 : 0, { halo, badge: halo === "selected" ? 1 : halo === "blocking" ? 2 : 0 });
    });
    lay(sample("gilded_antlerking", style), 2.7, -1.6, { halo: "playable" }, "card");
    lay(sample("nyxaltis", style), 4.1, -1.6, { halo: "selected", badge: 3 }, "card");
    lay(sample("chrome_ronin", style), -3.7, 1.7, { tapped: true });
    lay(null, -1.9, 1.7, {}, "tile");
    lay(sample("chrome_ronin", style), -0.3, 1.7, { faceDown: true }, "tile");
    lay({ ...sample("shardling", style), power: 0 }, 1.3, 1.7);
    lay({ ...sample("facet_golem", style), power: 13, toughness: 12 }, 2.9, 1.7);
  } else if (id === "dissolve") {
    const some = [0, 0.25, 0.45, 0.65, 0.85].map((k, i) => {
      const c = hang(sample(["ixaru", "countess_orsolya", "nyxaltis", "kaida_nine", "last_bell"][i], style), W * (0.1 + i * 0.2), H / 2, W * 0.18);
      if (i) c.setDissolve(k, new Color(["#ff6a2a", "#ff6a2a", "#a06cff", "#ff4a1f", "#5fce6b"][i])); else c.setFlash(0.7);
      return c;
    });
    if (params.has("play")) onStep((t) => some.forEach((c) => c.setDissolve((t * 0.5) % 1.2)));
  } else if (id === "morph") {
    view(0, 7.5, 5.5);
    const row = ["ixaru", "countess_orsolya", "sprout", "greenhollow"].map((s, i) => lay(sample(s, style), -2.2 + i * 1.5, 0, {}, "card"));
    // Down at 0.5 s, 90 ms apart, so one picture shows several stages.
    onStep((t) => row.forEach((c, i) => c.setMode(t % 3 > 0.5 + i * 0.09 ? "tile" : "card")));
  } else if (id === "board") {
    // A crowded table from the real camera. Prints cost on the console.
    const kw: Record<string, string[]> = {};
    for (const s of unitSlugs) kw[s] = sample(s).text.split(/[\n,]/).map((x) => x.trim().toUpperCase().replace(/ /g, "_")).filter((x) => /^[A-Z_]+$/.test(x));
    for (let i = 0; i < 7; i++) lay(sample(unitSlugs[i]), -3.9 + i * 1.3, 2.0, { keywords: kw[unitSlugs[i]], summoningSick: i === 5, halo: i < 2 ? "playable" : "none" });
    for (let i = 0; i < 7; i++) lay(sample(unitSlugs[(i + 6) % unitSlugs.length]), -3.9 + i * 1.3, -1.7, { keywords: kw[unitSlugs[(i + 6) % unitSlugs.length]], damage: i === 3 ? 1 : 0, halo: i === 2 ? "target" : "none" });
    for (let i = 0; i < 8; i++) lay(sample(Object.keys(LANDS)[i % 2 ? 4 : 0]), -4.2 + i * 1.2, 4.3, { tapped: i > 5 });
    for (let i = 0; i < 8; i++) lay(sample(Object.keys(LANDS)[i % 2 ? 1 : 2]), -4.2 + i * 1.2, -3.9);
    const n = 7;
    for (let i = 0; i < n; i++) {
      const k = i - (n - 1) / 2;
      const c = hang(sample(slugs[i * 3]), W / 2 + k * W * 0.066, H * 0.97 + k * k * 3, W * 0.1, -k * 0.045);
      c.group.position.z += i * 0.05;
      c.setStatus({ halo: i % 2 ? "playable" : "none" });
    }
  } else if (id === "many") {
    for (let i = 0; i < 60; i++) lay(sample(slugs[i % slugs.length]), -6.6 + (i % 12) * 1.2, -2.6 + Math.floor(i / 12) * 1.2);
  } else if (id === "churn") {
    // Leak check: the second and third count must match.
    const count = () => { const { geometries, textures } = stage.renderer.info.memory; return `${geometries} geometries, ${textures} textures, ${stage.renderer.info.programs?.length} programs`; };
    let held: CardObject[] = [];
    [0.1, 0.5, 0.9, 1.3].forEach((at, round) => onStep((t) => {
      if (Math.abs(t - at) > 0.004) return;
      stage.draw();
      console.warn(`churn ${round}: ${count()}`);
      held.forEach((c) => c.dispose());
      held = round < 3 ? slugs.slice(0, 24).map((s, i) => lay(sample(s, i % 5 === 3 ? "glass" : "standard"), -4 + (i % 8), -2 + Math.floor(i / 8) * 1.2, { damage: i % 2 }, i % 3 ? "tile" : "card")) : [];
    }));
  } else if (id === "portraits") {
    ui.style.cssText += ";background:#10131a;display:flex;flex-wrap:wrap;gap:10px;padding:14px;align-content:flex-start;overflow:auto";
    const start = performance.now();
    const styles: CardStyle[] = ["standard", "borderless", "comic", "glass", "retro"];
    const count = Number(params.get("n") ?? 15);
    await Promise.all(Array.from({ length: count }, (_, i) => cards.portrait(sample(slugs[(i * 7) % slugs.length], styles[i % 5], i % 7 === 6), 210).then((c) => { c.style.cssText = "width:210px;height:294px"; ui.append(c); })));
    console.warn(`portraits: ${count} in ${Math.round(performance.now() - start)} ms`);
  } else if (id === "glyphs") {
    ui.style.cssText += ";background:#1a1e28;display:flex;flex-wrap:wrap;gap:18px;padding:30px;align-content:flex-start";
    for (const size of [96, 40, 20]) for (const s of ["W", "U", "B", "R", "G", "C", "T", "X", "0", "2", "12", "W/U", "2/W"]) ui.append(manaGlyph(s, size));
  } else throw new Error("Unknown id " + id);

  if (params.has("info")) {
    onStep((t) => {
      if (Math.abs(t - 0.5) > 0.004) return;
      stage.draw();
      const { calls, triangles } = stage.renderer.info.render;
      console.warn(`info: ${calls} calls, ${triangles} triangles, ${stage.renderer.info.programs?.length} programs, ${stage.renderer.info.memory.textures} textures`);
    });
  }
}
