// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Every screen of the UI with stand-in data from the showcase table.
//   m=ui&id=home|play|gallery|cosmetics|settings|help|error        menus, with &own for imported cards
//   m=ui&id=hud|hud2|hud4|hud7|spectate|emotes|log|inspect|banner|toast|pause|concede|zone|detail|handoff|sideboard
//   m=ui&id=gameover[&won=0|draw][&match]   m=ui&id=decision:<TYPE>[&v=<variant>]   m=ui&id=selftest
// Add &real to use the finished card painter instead of the stand-in.
import type { Answer, PendingChoice } from "@fineprint/wasm";
import type { CardFace, Cards, ManaColor, Rarity } from "../contracts";
import { faceArt } from "../portraits";
import type { DecisionContext, Hud, HudState, MenuScreen, MenuState, SeatState, UiDeps } from "../ui/contract";
import { createDecision, createHud, createMenus } from "../ui/index";
import { icon, ICON_NAMES } from "../ui/icons";
import { el, HUES, hue } from "../ui/dom";
import { placePicture } from "../ui/vistas";
import type { Lab } from "./main";

type Row = [id: string, name: string, cost: string, type: string, pt: string, text: string, rarity: string, flavor?: string];
const SETS: Record<string, { name: string; colors: ManaColor[]; hero: string; blurb: string; cards: Row[] }> = {
  ziggurat: { name: "Canopy Ascendant", colors: ["G", "W"], hero: "ixaru", blurb: "Grow a wide green host, then let the sun titan lead it.", cards: [
    ["dawnpetal_scout", "Dawnpetal Scout", "{W}", "Creature — Scout", "1/2", "Vigilance", "common"],
    ["bramblehide_cub", "Bramblehide Cub", "{G}", "Creature — Beast", "2/1", "", "common", "It has not learned to hide yet. It has not needed to."],
    ["mossveil_caller", "Mossveil Caller", "{1}{G}", "Creature — Druid", "2/2", "When Mossveil Caller enters, create a 1/1 green Canopy Sprout.", "common"],
    ["sunspire_lancer", "Sunspire Lancer", "{1}{W}", "Creature — Knight", "2/2", "Lifelink", "uncommon"],
    ["ziggurat_warden", "Ziggurat Warden", "{2}{W}", "Creature — Soldier", "2/4", "Vigilance", "uncommon"],
    ["gilded_antlerking", "Gilded Antlerking", "{2}{G}{W}", "Creature — Elk", "4/4", "Vigilance, lifelink", "rare"],
    ["vinebound_colossus", "Vinebound Colossus", "{3}{G}", "Creature — Golem", "4/4", "Trample", "uncommon"],
    ["verdant_surge", "Verdant Surge", "{G}", "Instant", "", "Target creature gets +3/+3 until end of turn.", "common"],
    ["chorus_of_sprouts", "Chorus of Sprouts", "{2}{G}", "Sorcery", "", "Create two 1/1 green Canopy Sprouts.", "common"],
    ["sunken_sanctum", "Sunken Sanctum", "{2}{W}", "Enchantment", "", "Creatures you control get +1/+1.", "rare"],
    ["ixaru", "Ixaru, the Rooted Sun", "{4}{G}{W}", "Legendary Creature — Titan", "7/7", "Vigilance, trample, indestructible", "mythic", "The oldest temple on the river has legs."],
  ] },
  vesper: { name: "Vesper Court", colors: ["W", "B"], hero: "countess_orsolya", blurb: "Trade politely, drain slowly, and ring the last bell.", cards: [
    ["gravewarden_acolyte", "Gravewarden Acolyte", "{B}", "Creature — Cleric", "1/1", "Deathtouch", "common"],
    ["candlelit_sentry", "Candlelit Sentry", "{W}", "Creature — Soldier", "1/3", "", "common"],
    ["vesper_duelist", "Vesper Duelist", "{1}{W}", "Creature — Knight", "2/1", "First strike", "common"],
    ["belfry_keeper", "Belfry Keeper", "{2}{W}", "Creature — Cleric", "2/2", "When Belfry Keeper enters, create a 1/1 black Belfry Bat with flying.", "uncommon"],
    ["sanguine_courtier", "Sanguine Courtier", "{2}{B}", "Creature — Vampire", "3/2", "Lifelink", "uncommon"],
    ["cathedral_gargoyle", "Cathedral Gargoyle", "{3}{W}", "Creature — Gargoyle", "2/4", "Flying, indestructible", "rare"],
    ["mourning_moth", "Mourning Moth", "{1}{B}", "Creature — Insect", "1/2", "Flying", "common"],
    ["rite_of_ashen_roses", "Rite of Ashen Roses", "{2}{B}", "Sorcery", "", "Destroy target creature.", "uncommon"],
    ["vigil_for_the_fallen", "Vigil for the Fallen", "{1}{B}", "Sorcery", "", "Draw two cards. You lose 2 life.", "common"],
    ["last_bell", "The Last Bell", "{3}{W}{B}", "Sorcery", "", "Destroy all creatures.", "mythic"],
    ["countess_orsolya", "Countess Orsolya Vane", "{3}{W}{B}", "Legendary Creature — Vampire", "4/4", "Flying, lifelink", "mythic", "She has outlived every guest list."],
  ] },
  neon: { name: "Neon Static", colors: ["U", "R"], hero: "kaida_nine", blurb: "Fast sparks, stolen signals, and one very loud finish.", cards: [
    ["gutterspark_runner", "Gutterspark Runner", "{R}", "Creature — Rogue", "1/1", "Haste", "common"],
    ["holo_courier", "Holo Courier", "{U}", "Creature — Illusion", "1/1", "Flying", "common"],
    ["chrome_ronin", "Chrome Ronin", "{1}{R}", "Creature — Warrior", "2/2", "First strike", "uncommon"],
    ["signal_thief", "Signal Thief", "{2}{U}", "Creature — Rogue", "2/2", "When Signal Thief enters, draw a card.", "common"],
    ["skyrail_enforcer", "Skyrail Enforcer", "{3}{R}", "Creature — Warrior", "4/3", "Haste", "uncommon"],
    ["drone_wrangler", "Drone Wrangler", "{1}{U}", "Creature — Artificer", "1/2", "When Drone Wrangler enters, create a 1/1 Scrap Drone with flying.", "common"],
    ["overvolt", "Overvolt", "{R}", "Instant", "", "Overvolt deals 3 damage to any target.", "common"],
    ["chain_blackout", "Chain Blackout", "{2}{R}", "Sorcery", "", "Chain Blackout deals 2 damage to each creature.", "rare"],
    ["null_route", "Null Route", "{1}{U}", "Instant", "", "Counter target spell.", "uncommon"],
    ["midnight_download", "Midnight Download", "{2}{U}", "Sorcery", "", "Draw two cards.", "common"],
    ["kaida_nine", "Kaida-9, Storm Circuit", "{3}{U}{R}", "Legendary Creature — Android", "5/4", "Flying, haste\nWhen Kaida-9 enters, it deals 3 damage to any target.", "mythic"],
  ] },
  meridian: { name: "Shattered Meridian", colors: ["U", "B"], hero: "nyxaltis", blurb: "Bend every rule of light until the table goes dark.", cards: [
    ["shardling", "Shardling", "{U}", "Creature — Elemental", "1/1", "Flying", "common"],
    ["voidglass_stalker", "Voidglass Stalker", "{1}{B}", "Creature — Horror", "2/1", "Deathtouch", "common"],
    ["facet_golem", "Facet Golem", "{3}", "Artifact Creature — Golem", "3/3", "", "common"],
    ["meridian_oracle", "Meridian Oracle", "{2}{U}", "Creature — Wizard", "1/3", "When Meridian Oracle enters, draw a card.", "uncommon"],
    ["umbral_refractor", "Umbral Refractor", "{2}{B}", "Creature — Wizard", "2/2", "When Umbral Refractor enters, each opponent loses 2 life and you gain 2 life.", "uncommon"],
    ["hollow_leviathan", "Hollow Leviathan", "{4}{U}", "Creature — Leviathan", "5/5", "Hexproof", "rare"],
    ["entropy_lance", "Entropy Lance", "{1}{B}", "Instant", "", "Target creature gets -3/-3 until end of turn.", "common"],
    ["refract", "Refract", "{1}{U}", "Instant", "", "Return target creature to its owner's hand.", "common"],
    ["lucid_reservoir", "Lucid Reservoir", "{2}", "Artifact", "", "{T}: Add {C}.", "common"],
    ["meridian_collapse", "Meridian Collapse", "{4}{B}", "Sorcery", "", "Exile all creatures.", "mythic"],
    ["nyxaltis", "Nyxaltis, the Unlit Star", "{4}{U}{B}", "Legendary Creature — Dragon", "6/6", "Flying, hexproof", "mythic", "Where it passes, noon forgets itself."],
  ] },
};
const LANDS: [string, string, ManaColor, string][] = [
  ["sunfield", "Sunfield", "W", "Plains"], ["tidemere", "Tidemere", "U", "Island"], ["duskfen", "Duskfen", "B", "Swamp"], ["emberpeak", "Emberpeak", "R", "Mountain"], ["greenhollow", "Greenhollow", "G", "Forest"],
];
const FACES: CardFace[] = [
  ...Object.values(SETS).flatMap((s) => s.cards).map(([id, name, cost, typeLine, pt, text, rarity, flavor]): CardFace => ({
    id: "lumen." + id, name, cost, typeLine, text, flavor, art: id, rarity: rarity as Rarity, style: "standard", foil: rarity === "mythic",
    colors: (["W", "U", "B", "R", "G"] as const).filter((c) => cost.includes(c)),
    types: typeLine.split(" — ")[0].toUpperCase().split(" ").filter((t) => t !== "LEGENDARY"),
    power: pt ? Number(pt.split("/")[0]) : null, toughness: pt ? Number(pt.split("/")[1]) : null,
  })),
  ...LANDS.map(([id, name, c, type]): CardFace => ({
    id: "lumen." + id, name, cost: "", colors: [], types: ["LAND"], typeLine: "Land — " + type, text: `{T}: Add {${c}}.`,
    power: null, toughness: null, rarity: "common", art: id, style: "borderless", foil: false, landColors: [c],
  })),
];
const face = (id: string) => FACES.find((f) => f.art === id)!;

/* ------------------------------------------------------ stand-in pictures */

const seedOf = (s: string) => [...s].reduce((n, c) => (Math.imul(n, 31) + c.charCodeAt(0)) >>> 0, 7);
/** A painted figure in a landscape, different for every slug. Only for the lab. */
function paintArt(slug: string, w: number, h: number) {
  const f = face(slug), c = document.createElement("canvas"), p = c.getContext("2d")!;
  c.width = w; c.height = h;
  let s = seedOf(slug);
  const r = () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 4294967296);
  const cols = f ? (f.colors.length ? f.colors : f.landColors?.length ? f.landColors : ["C"]) : ["C"];
  const a = HUES[cols[0]], b = HUES[cols[1] ?? cols[0]];
  const g = p.createLinearGradient(0, 0, w * 0.3, h);
  g.addColorStop(0, "#141026"); g.addColorStop(0.35, b); g.addColorStop(0.6, a); g.addColorStop(1, "#0d0a14");
  p.fillStyle = g; p.fillRect(0, 0, w, h);
  p.fillStyle = "#0006"; p.fillRect(0, 0, w, h);
  const glow = p.createRadialGradient(w / 2, h * 0.34, 0, w / 2, h * 0.34, w * 0.6);
  glow.addColorStop(0, "#fff6da"); glow.addColorStop(0.3, a); glow.addColorStop(1, "transparent");
  p.globalAlpha = 0.85; p.fillStyle = glow; p.fillRect(0, 0, w, h); p.globalAlpha = 1;
  for (let k = 0; k < 4; k++) {
    p.fillStyle = `rgba(${18 + k * 5},${12 + k * 3},${30 - k * 4},${0.35 + k * 0.15})`;
    p.beginPath(); p.moveTo(0, h);
    for (let i = 0; i <= 9; i++) p.lineTo((i / 9) * w, h * (0.5 + k * 0.1) - r() * h * 0.16);
    p.lineTo(w, h); p.fill();
  }
  p.fillStyle = "#120d1a";
  const cx = w / 2, cy = h * 0.4, u = w * 0.13;
  p.beginPath(); p.arc(cx, cy - u * 1.1, u * 0.62, 0, 7); p.fill();
  p.beginPath(); p.moveTo(cx - u * (1.4 + r()), h * 0.86); p.quadraticCurveTo(cx - u, cy - u * 0.4, cx, cy - u * 0.8); p.quadraticCurveTo(cx + u, cy - u * 0.4, cx + u * (1.4 + r()), h * 0.86); p.fill();
  p.strokeStyle = "#fff3d0"; p.lineWidth = w * 0.006; p.beginPath(); p.arc(cx, cy - u * 1.1, u * 0.64, 3.6, 5.9); p.stroke();
  for (let i = 0; i < 40; i++) { p.fillStyle = `rgba(255,240,200,${r() * 0.8})`; p.beginPath(); p.arc(r() * w, r() * h, r() * w * 0.007, 0, 7); p.fill(); }
  return c;
}
const pictures = new Map<string, string>();
const mockArt = (slug: string) => pictures.get(slug) ?? (pictures.set(slug, paintArt(slug, 320, 448).toDataURL("image/jpeg", 0.85)), pictures.get(slug)!);

function mockPortrait(f: CardFace, width: number): Promise<HTMLCanvasElement> {
  const c = document.createElement("canvas"), p = c.getContext("2d")!, u = width / 200;
  c.width = width; c.height = Math.round(width * 1.4);
  p.scale(u, u);
  const tint = hue(f.colors.length ? f.colors : f.landColors ?? []), full = f.style !== "standard";
  p.fillStyle = "#100d14"; p.beginPath(); p.roundRect(0, 0, 200, 280, 9); p.fill();
  p.fillStyle = tint; p.globalAlpha = 0.55; p.beginPath(); p.roundRect(6, 6, 188, 268, 6); p.fill(); p.globalAlpha = 1;
  p.save(); p.beginPath(); if (full) p.roundRect(4, 4, 192, 272, 8); else p.rect(13, 31, 174, 122); p.clip();
  const art = paintArt(f.art, 320, 448);
  if (full) p.drawImage(art, 4, 4, 192, 272); else p.drawImage(art, 0, 40, 320, 224, 13, 31, 174, 122);
  p.restore();
  p.fillStyle = full ? "#0f0c14cc" : "#efe5d2"; p.fillRect(11, 11, 178, 19); p.fillRect(13, 154, 174, 14); p.fillRect(13, 170, 174, 92);
  const ink = full ? "#f7ecd8" : "#201812";
  p.fillStyle = ink; p.font = "600 10.500px 'Cinzel Variable', serif"; p.fillText(f.name, 16, 24, 118);
  const cost = [...f.cost.matchAll(/\{(\w)\}/g)].map((m) => m[1]);
  cost.forEach((s, i) => { p.fillStyle = HUES[s] ?? HUES.C; p.beginPath(); p.arc(181 - (cost.length - 1 - i) * 12, 20.500, 5.300, 0, 7); p.fill(); p.fillStyle = "#1b1410"; p.font = "700 7.500px sans-serif"; p.textAlign = "center"; p.fillText(s, 181 - (cost.length - 1 - i) * 12, 23.300); p.textAlign = "left"; });
  p.fillStyle = ink; p.font = "600 8px 'Spectral', serif"; p.fillText(f.typeLine, 16, 164, 160);
  p.font = "400 9.500px 'Spectral', serif";
  let y = 184;
  for (const line of f.text.split("\n")) {
    let run = "";
    for (const w of line.split(" ")) { if (p.measureText(run + w).width > 162) { p.fillText(run, 18, y); y += 11.500; run = ""; } run += w + " "; }
    p.fillText(run, 18, y); y += 13;
  }
  if (f.power !== null) { p.fillStyle = tint; p.fillRect(152, 252, 34, 17); p.fillStyle = "#15100c"; p.font = "700 12px 'Cinzel Variable', serif"; p.textAlign = "center"; p.fillText(f.power + "/" + f.toughness, 169, 265); }
  return Promise.resolve(c);
}
const NS = "http://www.w3.org/2000/svg";
const GLYPH: Record<string, string> = {
  W: "M12 5v3M12 16v3M5 12h3M16 12h3M7 7l2 2M15 15l2 2M17 7l-2 2M9 15l-2 2M12 9.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5Z", U: "M5 10q3.500-3.500 7 0t7 0M5 14.500q3.500-3.500 7 0t7 0",
  B: "M16 15.500A5.500 5.500 0 1 1 11.500 6.500 5 5 0 0 0 16 15.500Z", R: "M12 5c.5 3 4.500 4.500 4.500 8.500a4.500 4.500 0 0 1-9 0C7.500 11 10.500 9 12 5Z", G: "M6.500 17.500C6 10 10 6.500 18 6c0 8-4 12-10 10M6.500 17.500 13 11", C: "M12 6l5 6-5 6-5-6Z", T: "M8 7h8M12 7v7M8.500 14.500a4 4 0 1 0 7 0",
};
function mockGlyph(symbol: string, size: number) {
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24"); svg.setAttribute("width", String(size)); svg.setAttribute("height", String(size));
  const add = (tag: string, a: Record<string, string>) => { const n = document.createElementNS(NS, tag); for (const [k, v] of Object.entries(a)) n.setAttribute(k, v); svg.append(n); return n; };
  add("circle", { cx: "12", cy: "12", r: "11.200", fill: HUES[symbol] ?? HUES.C, stroke: "#1a120c", "stroke-width": "1.200" });
  if (GLYPH[symbol]) add("path", { d: GLYPH[symbol], fill: "none", stroke: "#20160f", "stroke-width": "1.900", "stroke-linecap": "round" });
  else add("text", { x: "12", y: "16.800", "text-anchor": "middle", "font-size": "13", "font-weight": "800", fill: "#20160f" }).textContent = symbol;
  return svg;
}

/* --------------------------------------------------------------- mock table */

const OBJECTS: Record<number, string> = {
  1: "ixaru", 2: "sunspire_lancer", 3: "bramblehide_cub", 4: "bramblehide_cub", 5: "greenhollow", 6: "verdant_surge", 7: "mossveil_caller", 8: "gilded_antlerking", 9: "sunfield",
  21: "sanguine_courtier", 22: "vesper_duelist", 23: "cathedral_gargoyle", 24: "mourning_moth", 31: "overvolt", 32: "kaida_nine", 33: "umbral_refractor", 41: "sunken_sanctum", 42: "ziggurat_warden", 43: "chorus_of_sprouts", 44: "vinebound_colossus",
};
const players = ["", "Wren", "Countess", "Kaida", "Oracle", "Tamsin", "Bram", "Ivo", "Sol"];
const heroes = ["", "ixaru", "countess_orsolya", "kaida_nine", "nyxaltis", "sunspire_lancer", "chrome_ronin", "meridian_oracle", "belfry_keeper"];
const labelOf = (id: string) => (id.startsWith("PLAYER_") ? players[Number(id.slice(7))] ?? "Player" : face(OBJECTS[Number(id.slice(4))])?.name ?? "Card");

const verdict = (legal: boolean) => ({ legal, failures: [], redacted: false, invalidChoice: false });
function context(deps: UiDeps, send: (a: Answer) => void, change: Partial<DecisionContext> = {}): DecisionContext {
  return {
    label: labelOf, face: (id) => face(OBJECTS[Number(id.replace("OBJ_", ""))]) ?? null, portrait: deps.portrait, manaGlyph: deps.manaGlyph, sound: deps.sound,
    avatar: (id) => deps.artUrl(faceArt(heroes[Number(id.slice(7))] ?? "")),
    ability: (object) => (face(OBJECTS[Number(object.slice(4))])?.landColors?.length ? "Add {" + face(OBJECTS[Number(object.slice(4))]).landColors![0] + "}" : "Tap: add one mana"),
    trigger: () => null, effect: (name) => ({ name, text: "" }), cardNames: () => FACES.map((f) => f.name),
    legal: async () => verdict(true), canMulligan: true, casting: null, stack: 0, step: "PRECOMBAT_MAIN", mine: true, send, ...change,
  };
}
type Kind = PendingChoice["choiceType"];
type Sample = { payload: unknown; min?: number; max?: number; source?: number; options?: Record<string, unknown>; ctx?: Partial<DecisionContext> };
const foe = { player: 2 };
const SAMPLES: Record<Kind, Sample> = {
  PRIORITY_ACTION: { payload: { canPass: true, canProposeShortcut: false, actions: ["passPriority", { playLand: { object: 5, face_index: 0 } }, { initiateCast: { object: 7, face_index: 0, cast_mode: "normal" } }, { initiateCast: { object: 6, face_index: 0, cast_mode: "normal" } }, { activate: { object: 9, ability_id: "a0" } }, { activate: { object: 9, ability_id: "a1" } }] } },
  CHOOSE_MODES: { source: 43, min: 1, max: 2, payload: { labels: ["Create two 1/1 green Canopy Sprouts.", "Target creature gets +3/+3 until end of turn.", "Draw a card, then you gain 2 life."], repeatsAllowed: false, modeCosts: ["", "{1}{G}", ""] } },
  CHOOSE_COSTS_AND_X: { source: 31, payload: { alternativeCosts: ["{2}{R}"], additionalCosts: ["Boost {1}"], xRange: [0, 6], symbolSlots: [["R", "U"]], harmonizeCandidates: [] } },
  CHOOSE_TARGETS: { source: 31, ctx: { casting: "Overvolt", cancel: () => {} }, payload: { slots: [{ min: 1, max: 1, legal: [{ object: 21 }, { object: 22 }, { object: 23 }, foe], current: [] }], mayKeepIllegal: false } },
  DIVIDE_VALUE: { source: 32, payload: { total: 5, recipients: [[{ object: 21 }, 1], [{ object: 22 }, 1], [foe, 0]] } },
  PAY_MANA_AND_COSTS: { source: 7, ctx: { casting: "Mossveil Caller", cancel: () => {} }, payload: { lockedTotal: "{1}{G}", methods: [], manaAbilities: [[5, "a0"], [9, "a0"], [41, "a0"]], autoPay: true, optional: false, cancellable: true } },
  DECLARE_ATTACKERS: { payload: { maxRequirements: 0, attackers: [[1, [foe]], [2, [foe]], [3, [foe]], [4, [foe]]] } },
  DECLARE_BLOCKERS: { payload: { blockers: [[2, [21, 22], 1], [3, [21, 22, 23], 1], [8, [21, 22, 23], 2]] } },
  ORDER_SIMULTANEOUS_TRIGGERS: { payload: { triggers: ["Mossveil Caller: create a 1/1 Canopy Sprout.", "Umbral Refractor: each opponent loses 2 life and you gain 2 life.", "Signal Thief: draw a card."] } },
  CHOOSE_OPTIONAL_TRIGGER: { source: 7, payload: { description: "When Mossveil Caller enters, you may pay {1}. If you do, create a 1/1 Canopy Sprout." } },
  CHOOSE_REPLACEMENT_EFFECT: { source: 1, payload: { event: "Ixaru, the Rooted Sun would leave the battlefield.", effects: ["Exile it instead.", "Return it to its owner's hand instead."] } },
  SELECT_OBJECTS_FROM_ZONE: { source: 43, min: 0, max: 2, payload: { candidates: [2, 3, 7, 8, 42, 44] } },
  ORDER_CARDS: { source: 43, payload: { cards: [6, 7, 8, 5], destinations: ["Top", "Bottom"] } },
  CHOOSE_PLAYER: { source: 33, payload: { players: [1, 2, 3] } },
  CHOOSE_OPTION_OR_VALUE: { source: 41, payload: { optionType: "COLOR", allowed: ["White", "Blue", "Black", "Red", "Green"] } },
  CHOOSE_CARD_NAME: { source: 33, payload: {} },
  CHOOSE_UNTAP_SET: { min: 0, max: 2, payload: { permanents: [5, 9, 2] } },
  SHORTCUT_RESPONSE: { payload: { sequence: ["Pass priority", "Resolve Mossveil Caller", "Pass priority", "Go to combat"] }, options: { enumerated: ["yes", { number: 1 }, { number: 3 }] } },
  MULLIGAN_DECISION: { payload: { hand: [5, 9, 2, 3, 7, 6, 8], mulligansTaken: 0, toBottom: 0 } },
  PREGAME_ACTION: { min: 0, max: 1, payload: { eligible: [1, 8] } },
};
const VARIANTS: Record<string, Partial<Sample>> = {
  "MULLIGAN_DECISION:bottom": { payload: { hand: [5, 9, 2, 3, 7, 6, 8], mulligansTaken: 2, toBottom: 2 } },
  "PRIORITY_ACTION:stack": { ctx: { stack: 2 } },
  "CHOOSE_MODES:repeat": { payload: { labels: ["Create a Canopy Sprout.", "You gain 2 life."], repeatsAllowed: true, modeCosts: [] } },
  "CHOOSE_OPTION_OR_VALUE:number": { max: 12, payload: { optionType: "NUMBER", allowed: null } },
  "DECLARE_ATTACKERS:many": { payload: { maxRequirements: 0, attackers: [[1, [foe, { player: 3 }]], [2, [foe, { player: 3 }]]] } },
  "SELECT_OBJECTS_FROM_ZONE:power": { min: 1, max: 3, payload: { candidates: [2, 3, 8] }, options: { validator: { rule: { totalPower: { minimum: 5, powers: [[2, 2], [3, 2], [8, 4]] } } } } },
};
function request(kind: Kind, sample: Sample): PendingChoice {
  return {
    choiceType: kind, payload: sample.payload, requestId: 7, chooser: 1, reason: { cr: "", source: sample.source ?? null }, min: sample.min ?? 0, max: sample.max ?? 4,
    hidden: false, revealTo: [], defaultOnTimeout: "passPriority", options: sample.options ?? {},
  } as unknown as PendingChoice;
}

const seat = (n: number, change: Partial<SeatState> = {}): SeatState => ({
  id: "PLAYER_" + n, name: players[n], avatar: heroes[n], mine: n === 1, human: n === 1, life: 20 - n * 2 + (n === 1 ? 1 : 0), hand: 7 - (n % 4), library: 46 - n, graveyard: n % 3 ? 3 : 0, exile: 0, command: 0,
  mana: [], counters: {}, active: n === 1, priority: n === 1, lost: false, halo: "none", ...change,
});
const table = (foes: number, change: Partial<HudState> = {}): HudState => ({
  seats: [seat(1, { mana: [{ color: "G", amount: 2 }, { color: "W", amount: 1, restricted: true }], exile: 1, marks: ["Lands 1/1", "No hand limit"] }), ...Array.from({ length: foes }, (_, i) => seat(i + 2, i === 1 ? { life: 4, counters: { POISON: 3 } } : i === 4 ? { lost: true, life: 0 } : {}))],
  turn: 7, mine: true, step: "PRECOMBAT_MAIN", dayNight: "NIGHT", stack: [], status: "", spectating: false, hands: true, paused: false, canConcede: true, series: false, autoPass: true,
  log: [
    { id: 1, text: "The match begins. Wren takes the first turn.", tone: "system" }, { id: 2, text: "Wren plays Greenhollow.", tone: "mine" }, { id: 3, text: "Wren casts Bramblehide Cub for {G}.", tone: "mine" },
    { id: 4, text: "Countess casts Sanguine Courtier for {2}{B}.", tone: "theirs" }, { id: 5, text: "Sanguine Courtier attacks Wren. Wren loses 3 life.", tone: "theirs" }, { id: 6, text: "Wren casts Gilded Antlerking for {2}{G}{W}.", tone: "mine" },
  ], ...change,
});
const STACK: HudState["stack"] = [
  { key: "a", title: "Null Route", kind: "spell", controller: "Countess", mine: false, face: face("null_route"), targets: ["Overvolt"] },
  { key: "b", title: "Overvolt", kind: "spell", controller: "Wren", mine: true, face: face("overvolt"), targets: ["Sanguine Courtier"] },
  { key: "c", title: "Umbral Refractor", kind: "triggered", controller: "Countess", mine: false, face: face("umbral_refractor"), text: face("umbral_refractor")!.text, targets: [] },
];

/* ------------------------------------------------------------------- lab */

export async function run(lab: Lab) {
  const { ui, params, sound } = lab, id = params.get("id") ?? "home";
  const fields = [["ziggurat", "Sunlit Ziggurat", "A jungle court at golden hour"], ["vesper", "Vesper Courtyard", "Candles, roses and one long shadow"], ["neon", "Neon Rooftops", "Rain, signs and a train that never stops"], ["meridian", "The Meridian", "Crystal drifting around a dark star"]]
    .map(([id, name, tagline]) => ({ id, name, tagline, load: () => Promise.reject(new Error("lab")) })) as unknown as UiDeps["battlefields"];
  let portrait: UiDeps["portrait"] = mockPortrait, manaGlyph: UiDeps["manaGlyph"] = mockGlyph;
  if (params.has("real")) {
    const load = import.meta.glob<{ createCards(ctx: unknown): Cards; manaGlyph: UiDeps["manaGlyph"] }>("../cards/index.ts")["../cards/index.ts"];
    const m = await load?.();
    if (m) { const cards = m.createCards(lab.stage); portrait = (f, w) => cards.portrait(f, w); manaGlyph = m.manaGlyph; }
  }
  const deps: UiDeps = {
    sound, battlefields: fields, portrait, manaGlyph,
    companions: [{ id: "ember", name: "Ember", tagline: "A fox kit who warms every seat" }, { id: "tock", name: "Tock", tagline: "Clockwork owl, keeper of turns" }, { id: "pip", name: "Pip", tagline: "A sprout with strong opinions" }, { id: "umbra", name: "Umbra", tagline: "A shadow that claps" }].map((c) => ({ ...c, load: () => Promise.reject(new Error("lab")) })) as unknown as UiDeps["companions"],
    sleeves: [["ember", "Emberfall", "Sparks climb a dark hearth"], ["umbral", "Umbral Drift", "Slow violet shadows"], ["prism", "Prism Foil", "Broken light"], ["gilded", "Gilded Sun", "Engraved brass"], ["tidal", "Tidal", "Deep water lines"], ["static", "Static", "A signal at midnight"]].map(([id, name, tagline]) => ({ id, name, tagline })) as UiDeps["sleeves"],
    artUrl: (slug) => (params.has("real") ? "./art/" + slug + ".webp" : mockArt(slug)),
  };
  // A painted backdrop stands in for the table.
  const back = placePicture((params.get("place") as "ziggurat") ?? "ziggurat", 640, 360);
  back.style.cssText = "position:fixed;inset:0;width:100%;height:100%;object-fit:cover;" + (/^(hud|decision|spect|emote|log|insp|banner|toast|pause|conc)/.test(id) ? "filter:blur(9px) brightness(.42) saturate(.8);transform:scale(1.1)" : "filter:blur(2px)");
  ui.append(back);
  document.querySelector("canvas#stage")!.setAttribute("style", "display:none");
  await Promise.all(["600 20px 'Cinzel Variable'", "400 20px Spectral", "italic 400 20px Spectral", "600 20px 'Manrope Variable'"].map((f) => document.fonts.load(f)));

  const decks = Object.entries(SETS).map(([id, s]) => ({ id, name: s.name, description: s.blurb, colors: s.colors, hero: s.hero, deck: { main: s.cards.map((c) => ({ cardDefId: "lumen." + c[0], count: 4 })), sideboard: [] } }));
  const state: MenuState = {
    decks, decksFor: () => ({ decks, defaults: [0, 1, 2, 3, 0, 1, 2, 3] }), cards: FACES, collection: params.has("own") ? "My Cards" : "Showcase set", aside: params.has("own") ? 12 : null, resumable: params.has("resume"),
    formats: [{ id: "core-duel", name: "Duel", blurb: "Two players, 20 life, 60 cards.", min: 2, max: 2, size: 60 }, { id: "core-free-for-all", name: "Free for all", blurb: "Everyone against everyone.", min: 3, max: 8, size: 60 }],
    loadout: { name: "Wren", battlefield: "auto", companion: "ember", avatar: "ixaru", sleeve: "gilded", styles: {}, foils: {}, deck: 0, bestOf: 1 },
    settings: { volumes: { master: 0.8, music: 0.6, effects: 0.8, ambience: 0.5 }, quality: "auto", reducedMotion: false, textScale: Number(params.get("scale") ?? 1), autoPass: true, autoTap: true, orderGraveyard: false, stopOwnSpell: false, stopEndStep: false, speed: 1, patternHalos: false },
  };
  if (["home", "play", "gallery", "cosmetics", "settings", "help", "error"].includes(id)) {
    const menus = createMenus(ui, deps, { start: (s) => console.log("start", s), resume() {}, loadout: (l) => menus.update({ ...state, loadout: l, cards: FACES.map((f) => ({ ...f, style: l.styles[f.id] ?? f.style, foil: l.foils[f.id] ?? f.foil })) }), settings: (s) => menus.update({ ...state, settings: s }), preview() {}, importCollection: () => menus.importing({ steps: ["Reading the files", "Checking the file", "Reading the cards", "Checking your decks"], current: 2, done: 12345, total: 36668, unit: "cards" }, ""), cancelImport: () => menus.importing(null, "That file is not a card database."), restoreCollection() {}, updateCollection() {} });
    menus.show(id === "error" ? "home" : (id as MenuScreen), state);
    if (id === "error") menus.error("The card database could not be read. The showcase set is still in use.");
    if (id === "gallery" && params.has("open")) ui.querySelector<HTMLButtonElement>(`[data-id="lumen.${params.get("open") || "ixaru"}"]`)?.click();
    return;
  }
  if (id === "icons") {
    ui.append(el("div", "lx", ...ICON_NAMES.map((n) => el("span", "", icon(n), " " + n + "  "))));
    (ui.lastElementChild as HTMLElement).style.cssText = "position:fixed;inset:0;background:#18141c;padding:2rem;display:grid;grid-template-columns:repeat(9,1fr);gap:1.4rem;font-size:1.3rem;";
    return;
  }
  if (id === "selftest") return selftest(ui, deps);

  const nothing = () => {};
  let now = table(id === "hud4" ? 3 : id === "hud7" ? 7 : id === "hud2" ? 2 : 1);
  const hud: Hud = createHud(ui, deps, { menu: nothing, concede: nothing, pause: nothing, autoPass: nothing, player: nothing, zone: nothing, stackHover: nothing, emote: nothing, reveal: nothing, rematch: nothing, leave: nothing, saveReplay: nothing });
  hud.show();
  hud.update(now);
  const press = (label: string) => ui.querySelector<HTMLButtonElement>(`[aria-label^="${label}"]`)?.click();
  const decide = (kind: Kind, extra: Partial<Sample> = {}) => {
    const sample = { ...SAMPLES[kind], ...extra }, d = createDecision(request(kind, sample), context(deps, (a) => console.log(a), { ...sample.ctx }));
    hud.decision(d);
    return d;
  };
  if (/^hud/.test(id)) {
    hud.update((now = { ...now, stack: params.has("nostack") ? [] : STACK }));
    decide("PRIORITY_ACTION", { ctx: { stack: params.has("nostack") ? 0 : 3 } });
  } else if (id.startsWith("decision:")) {
    const kind = id.slice(9) as Kind, variant = params.get("v");
    const steps: Partial<Record<Kind, [string, boolean]>> = { DECLARE_ATTACKERS: ["DECLARE_ATTACKERS", true], DECLARE_BLOCKERS: ["DECLARE_BLOCKERS", false] };
    hud.update({ ...now, step: steps[kind]?.[0] ?? now.step, mine: steps[kind]?.[1] ?? true });
    const d = decide(kind, variant ? VARIANTS[kind + ":" + variant] : {});
    for (const key of (params.get("pick") ?? "").split(",").filter(Boolean)) d.pick(key.startsWith("P") ? { player: key } : { object: "OBJ_" + key });
    for (const label of (params.get("press") ?? "").split(",").filter(Boolean)) [...d.element.querySelectorAll("button")].find((b) => b.textContent?.includes(label) || b.getAttribute("aria-label")?.includes(label))?.click();
  } else if (id === "spectate") hud.update({ ...now, spectating: true, hands: false, status: "Countess is thinking", stack: STACK.slice(1) });
  else if (id === "wait") hud.update({ ...now, mine: false, status: "Countess is thinking" });
  else if (id === "emotes") press("Emotes");
  else if (id === "log") press("Match log");
  else if (id === "pause") press("Match menu");
  else if (id === "concede") { press("Match menu"); [...ui.querySelectorAll<HTMLButtonElement>(".item")].at(-1)!.click(); }
  else if (id === "inspect") hud.inspect(face("kaida_nine"), { x: innerWidth * Number(params.get("x") ?? 0.5), y: innerHeight * Number(params.get("y") ?? 0.6) }, ["2 damage marked", "Attacks Wren"]);
  else if (id === "banner") { hud.banner("Your turn", "Turn 7", "mine"); document.getAnimations().forEach((a) => { a.pause(); a.currentTime = 800; }); }
  else if (id === "toast") { hud.toast("Wren gains 3 life"); hud.toast("That creature cannot attack this turn.", "error"); }
  else if (id === "zone") hud.zone("Countess’s graveyard", ["sanguine_courtier", "rite_of_ashen_roses", "mourning_moth", "duskfen", "vesper_duelist"].map(face));
  else if (id === "detail") hud.detail({ ...face(params.get("card") ?? "countess_orsolya"), power: 5, toughness: 5, basePower: 4, baseToughness: 4 }, ["Gets +1/+1 from Sunken Sanctum", "Attacking Wren"]);
  else if (id === "handoff") hud.handoff("Tamsin");
  else if (id === "sideboard") {
    const rows = (slugs: string[], count: number) => slugs.map((cardDefId) => ({ cardDefId, count }));
    const deck = { main: rows(["sanguine_courtier", "vesper_duelist", "mourning_moth", "rite_of_ashen_roses", "duskfen"], 4), sideboard: rows(["countess_orsolya", "kaida_nine"], 2) };
    hud.sideboard({
      player: "Wren", cover: params.has("cover"), title: "Before game 2", score: "Countess leads 1–0", action: "Start game 2", deck, original: deck, face,
      check: async () => ({ valid: true, errors: [], warnings: [], gaps: {} }), opponent: params.has("chance") ? null : "Countess", starts: "Chance decides who starts.", done: () => {}, leave: () => {},
    });
  }
  else if (id === "gameover") {
    const w = params.get("won");
    hud.gameOver({ won: w === "0" ? false : w === "draw" ? null : true, title: w === "0" ? "Defeat" : w === "draw" ? "Draw" : "Victory", reason: w === "0" ? "Your life total reached zero." : "Countess ran out of life on turn 9.", turns: 9, hash: "9f31c2d8a7e4b016", stats: [["Damage dealt", "24"], ["Spells cast", "11"], ["Biggest hit", "9"]], match: params.has("match") ? { score: "You lead 1–0", goesOn: true } : undefined });
  }
}

/* -------------------------------------------------------------- selftest */

async function selftest(ui: HTMLElement, deps: UiDeps) {
  const out = el("pre", "lx");
  out.style.cssText = "position:fixed;inset:0;margin:0;padding:12px;background:#111;color:#cfe;font:12px/1.35 monospace;overflow:auto;columns:2";
  ui.append(out);
  const pen = el("div");
  pen.style.cssText = "position:fixed;left:-3000px;width:900px;height:700px";
  ui.append(pen);
  let failed = 0, passed = 0;
  const text = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === "bigint" ? x + "n" : x)) ?? String(v);
  const check = (name: string, got: unknown, want: unknown) => {
    const ok = text(got) === text(want);
    if (ok) passed++; else failed++;
    out.append((ok ? "PASS " : "FAIL ") + name + (ok ? "" : " got " + text(got) + " want " + text(want)) + "\n");
    if (!ok) console.error("FAIL " + name + " got " + text(got) + " want " + text(want));
  };
  const settle = () => new Promise((r) => setTimeout(r));
  const make = (kind: Kind, change: Partial<Sample> = {}) => {
    const sample = { ...SAMPLES[kind], ...change }, sent: Answer[] = [];
    const d = createDecision(request(kind, sample), context(deps, (a) => sent.push(a), sample.ctx));
    pen.append(d.element);
    const press = (label: string, nth = 0) => {
      const all = [...d.element.querySelectorAll("button")].filter((b) => (b.getAttribute("aria-label") ?? b.textContent ?? "").includes(label));
      if (!all[nth]) throw new Error(kind + ": no button " + label);
      all[nth].click();
    };
    return { d, sent, press, main: () => d.element.querySelector<HTMLButtonElement>(".lx-primary")!.click(), label: () => d.element.querySelector(".lx-primary b")!.textContent };
  };
  const test = async (name: string, fn: () => void | Promise<void>) => { try { await fn(); } catch (e) { check(name, String(e), "no error"); } };
  const O = (n: number) => ({ object: "OBJ_" + n });

  await test("priority", () => {
    let t = make("PRIORITY_ACTION"); check("priority label", t.label(), "To combat"); check("priority confirm", t.d.confirm(), true); check("priority pass", t.sent, ["passPriority"]);
    t = make("PRIORITY_ACTION"); check("priority pick", t.d.pick(O(5)), true); check("priority land", t.sent, [{ playLand: { object: 5, face_index: 0 } }]);
    t = make("PRIORITY_ACTION"); t.d.pick(O(9)); check("priority ambiguous waits", t.sent, []); check("priority no pass while choosing", t.d.confirm(), false); t.press("Sunfield", 1); check("priority second ability", t.sent, [{ activate: { object: 9, ability_id: "a1" } }]);
    t = make("PRIORITY_ACTION", { ctx: { stack: 1 } }); check("priority resolve", t.label(), "Resolve"); check("priority foreign", t.d.pick(O(23)), false); check("priority halos", t.d.halos().get("OBJ_7"), "playable");
    t = make("PRIORITY_ACTION", { payload: { canPass: false, canProposeShortcut: false, actions: [{ specialAction: { kind: "TURN_FACE_UP", object: 2 } }] } }); check("priority cannot pass", t.d.confirm(), false); t.press("Turn face up"); check("priority special", t.sent, [{ specialAction: { kind: "TURN_FACE_UP", object: 2 } }]);
    t = make("PRIORITY_ACTION", { payload: { canPass: true, canProposeShortcut: false, actions: [{ specialAction: { kind: "PLAY_FROM_OUTSIDE", object: 990 } }] } }); t.press("Play a card from outside the game"); check("priority outside", t.sent, [{ specialAction: { kind: "PLAY_FROM_OUTSIDE", object: 990 } }]);
  });
  await test("modes", () => {
    let t = make("CHOOSE_MODES"); check("modes incomplete", t.d.confirm(), false); t.press("Draw a card"); t.press("Create two"); t.main(); check("modes ordered", t.sent, [{ selectModes: { modes: [2, 0] } }]);
    t = make("CHOOSE_MODES", VARIANTS["CHOOSE_MODES:repeat"]); t.press("Create a"); t.press("Create a"); t.press("gain 2"); t.press("Undo"); t.press("gain 2"); t.press("Undo"); t.press("Create a", 0); t.main(); check("modes repeat", t.sent, [{ selectModes: { modes: [0, 0] } }]);
  });
  await test("costs", () => {
    let t = make("CHOOSE_COSTS_AND_X"); t.press("More: Value of X"); t.press("More: Value of X"); t.press("Boost"); t.press("U"); t.main();
    check("costs", t.sent, [{ configureCosts: { alternative: null, additional: [0], x: 2n, symbol_options: [1], harmonize: null } }]);
    t = make("CHOOSE_COSTS_AND_X", { payload: { alternativeCosts: ["Free"], additionalCosts: [], xRange: null, symbolSlots: [], harmonizeCandidates: [2n, 3n] } }); t.press("Free"); t.press("Bramblehide Cub"); t.main();
    check("costs alternative and help", t.sent, [{ configureCosts: { alternative: 0, additional: [], x: null, symbol_options: [], harmonize: 3n } }]);
    t = make("CHOOSE_COSTS_AND_X"); const input = t.d.element.querySelector<HTMLInputElement>("[role=spinbutton]")!; input.value = "99"; input.dispatchEvent(new Event("input")); check("costs out of range", t.d.confirm(), false);
  });
  await test("targets", () => {
    let t = make("CHOOSE_TARGETS"); check("targets incomplete", t.d.confirm(), false); check("targets pick player", t.d.pick({ player: "PLAYER_2" }), true); check("targets halo", t.d.halos().get("PLAYER_2"), "selected"); check("targets link", t.d.links(), [{ from: "OBJ_31", to: "PLAYER_2", style: "target" }]);
    t.d.pick(O(22)); check("targets switches", t.d.halos().get("PLAYER_2"), "target"); t.main(); check("targets answer", t.sent, [{ selectTargets: { targets: [[{ object: 22 }]] } }]);
    t = make("CHOOSE_TARGETS", { payload: { slots: [{ min: 1, max: 1, legal: [{ object: 21 }, { object: 22 }], current: [] }, { min: 0, max: 2, legal: [{ object: 21 }, { object: 22 }, foe], current: [] }], mayKeepIllegal: false } });
    t.d.pick(O(21)); t.d.pick(O(22)); t.d.pick({ player: "PLAYER_2" }); check("targets badges", [...t.d.badges()], [["OBJ_21", 1], ["OBJ_22", 2], ["PLAYER_2", 3]]); t.d.pick(O(22)); t.main(); check("targets slots and undo", t.sent, [{ selectTargets: { targets: [[{ object: 21 }], [foe]] } }]);
    t = make("CHOOSE_TARGETS", { payload: { slots: [{ min: 1, max: 1, legal: [{ object: 21 }], current: [{ object: 22 }] }], mayKeepIllegal: true } }); t.main(); check("targets keeps current", t.sent, [{ selectTargets: { targets: [[{ object: 22 }]] } }]);
    t = make("CHOOSE_TARGETS", { payload: { slots: [{ min: 1, max: 1, legal: [{ object: 9007199254740993n }], current: [] }], mayKeepIllegal: false } }); t.d.pick({ object: "OBJ_9007199254740993" }); t.main(); check("targets bigint", t.sent, [{ selectTargets: { targets: [[{ object: 9007199254740993n }]] } }]);
  });
  await test("divide", () => {
    let t = make("DIVIDE_VALUE"); check("divide incomplete", t.d.confirm(), false); t.d.pick({ player: "PLAYER_2" }); t.d.pick({ player: "PLAYER_2" }); t.press("More: Vesper"); check("divide badges", t.d.badges().get("PLAYER_2"), 2); t.main();
    check("divide", t.sent, [{ submitDivision: { assignments: [[{ object: 21 }, 1n], [{ object: 22 }, 2n], [foe, 2n]] } }]);
    t = make("DIVIDE_VALUE", { payload: { total: 3, recipients: [[foe, 1]] } }); t.main(); check("divide single", t.sent, [{ submitDivision: { assignments: [[foe, 3n]] } }]);
  });
  await test("pay", () => {
    let t = make("PAY_MANA_AND_COSTS"); t.main(); check("pay auto", t.sent, [{ payCosts: { auto_pay: true, methods: [], mana_abilities: [] } }]);
    t = make("PAY_MANA_AND_COSTS"); t.d.pick(O(9)); t.d.pick(O(5)); check("pay order", [...t.d.badges()], [["OBJ_9", 1], ["OBJ_5", 2]]); t.main(); check("pay manual", t.sent, [{ payCosts: { auto_pay: false, methods: [], mana_abilities: [[9, "a0"], [5, "a0"]] } }]);
    const full = { lockedTotal: "{2}, TAP_SOURCE", methods: [["Tap a creature", [2, 3]]], manaAbilities: [[5, "x"], [5, "y"]], autoPay: false, optional: true, cancellable: true };
    t = make("PAY_MANA_AND_COSTS", { payload: full, ctx: {} }); t.d.pick(O(5)); t.d.pick(O(5)); t.d.pick(O(3)); t.main(); check("pay methods and second ability", t.sent, [{ payCosts: { auto_pay: false, methods: [[0, [3]]], mana_abilities: [[5, "y"]] } }]);
    t = make("PAY_MANA_AND_COSTS", { payload: full, ctx: {} }); t.press("Decline"); check("pay decline", t.sent, ["declineOptionalPayment"]);
    t = make("PAY_MANA_AND_COSTS", { payload: full, ctx: {} }); t.press("Cancel"); check("pay cancel", t.sent, ["cancelAndRollback"]);
    t = make("PAY_MANA_AND_COSTS"); t.press("Use mana pool"); check("pay from pool", t.sent, [{ payCosts: { auto_pay: false, methods: [], mana_abilities: [] } }]);
  });
  await test("attack", () => {
    let t = make("DECLARE_ATTACKERS"); check("attack none label", t.label(), "No attack"); t.d.pick(O(1)); t.d.pick(O(3)); check("attack label", t.label(), "Attack with 2"); check("attack halo", t.d.halos().get("OBJ_1"), "attacking"); t.main(); check("attack", t.sent, [{ submitAttackers: { attacks: [[1, foe], [3, foe]] } }]);
    t = make("DECLARE_ATTACKERS"); t.press("All attack"); t.press("Hold back"); t.main(); check("attack held", t.sent, [{ submitAttackers: { attacks: [] } }]);
    t = make("DECLARE_ATTACKERS", VARIANTS["DECLARE_ATTACKERS:many"]); t.d.pick(O(1)); t.d.pick({ player: "PLAYER_3" }); t.d.pick(O(2)); t.press("Countess", 1); t.main(); check("attack split", t.sent, [{ submitAttackers: { attacks: [[1, { player: 3 }], [2, foe]] } }]);
  });
  await test("block", () => {
    let t = make("DECLARE_BLOCKERS"); check("block none", t.label(), "No blocks"); t.d.pick(O(2)); check("block candidate halo", t.d.halos().get("OBJ_22"), "target"); t.d.pick(O(21)); t.d.pick(O(22)); t.d.pick(O(8)); t.press("Block Cathedral Gargoyle with Gilded"); check("block links", t.d.links().length, 3); check("block badges", [...t.d.badges()], [["OBJ_21", 1], ["OBJ_2", 1], ["OBJ_22", 2], ["OBJ_8", 3], ["OBJ_23", 3]]);
    t.main(); check("block", t.sent, [{ submitBlockers: { blocks: [[2, [21]], [8, [22, 23]]] } }]);
    t = make("DECLARE_BLOCKERS"); t.d.pick(O(2)); t.d.pick(O(21)); t.d.pick(O(2)); t.d.pick(O(22)); t.press("Undo"); t.main(); check("block switch and undo", t.sent, [{ submitBlockers: { blocks: [[2, [21]]] } }]);
    t = make("DECLARE_BLOCKERS"); check("block no pair", [t.d.pick(O(2)), t.d.pick(O(23)), t.d.links().length], [true, true, 0]); t.d.confirm(); check("block empty", t.sent, [{ submitBlockers: { blocks: [] } }]);
  });
  await test("order", () => {
    let t = make("ORDER_SIMULTANEOUS_TRIGGERS"); t.press("Move up: Mossveil"); t.main(); check("triggers", t.sent, [{ orderTriggers: { order: [1, 0, 2] } }]);
    t = make("ORDER_SIMULTANEOUS_TRIGGERS"); t.d.element.querySelectorAll<HTMLElement>(".lx-trigger")[1].dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true })); t.main(); check("triggers by key", t.sent, [{ orderTriggers: { order: [0, 2, 1] } }]);
    t = make("ORDER_CARDS"); t.press("Move later: Verdant"); t.press("Put Gilded Antlerking in: Bottom"); t.main(); check("cards", t.sent, [{ submitOrdering: { top: [7, 6, 5], bottom: [8], graveyard: [] } }]);
    t = make("ORDER_CARDS", { payload: { cards: [6, 7], destinations: ["Graveyard", "Top"] } }); t.press("Put Verdant Surge in: Top"); t.main(); check("cards to top", t.sent, [{ submitOrdering: { top: [6], bottom: [], graveyard: [7] } }]);
  });
  await test("short", () => {
    let t = make("CHOOSE_OPTIONAL_TRIGGER"); t.main(); check("optional yes", t.sent, ["yes"]); t = make("CHOOSE_OPTIONAL_TRIGGER"); t.press("No"); check("optional no", t.sent, ["no"]);
    t = make("CHOOSE_OPTIONAL_TRIGGER", { options: { enumerated: ["no"] } }); t.main(); check("optional only no", t.sent, ["no"]);
    t = make("CHOOSE_REPLACEMENT_EFFECT"); check("replacement no confirm", t.d.confirm(), false); t.press("Return it"); check("replacement", t.sent, [{ selectReplacement: { index: 1 } }]);
    t = make("CHOOSE_PLAYER"); t.d.pick({ player: "PLAYER_3" }); check("player", t.sent, [{ submitPlayer: { player: 3 } }]);
    t = make("CHOOSE_OPTION_OR_VALUE"); t.press("Red"); check("option", t.sent, [{ submitChoiceValue: { value: { text: "Red" } } }]);
    t = make("CHOOSE_OPTION_OR_VALUE", { min: 1, max: 99, payload: { optionType: "NUMBER", allowed: null } }); t.press("More"); t.main(); check("number", t.sent, [{ submitChoiceValue: { value: { number: 2n } } }]);
    t = make("CHOOSE_CARD_NAME"); check("name empty", t.d.confirm(), false); const i = t.d.element.querySelector("input")!; i.value = "Facet Golem"; i.dispatchEvent(new Event("input")); t.main(); check("name", t.sent, [{ submitCardName: { name: "Facet Golem" } }]);
    t = make("SHORTCUT_RESPONSE"); check("shortcut choices", t.d.element.querySelectorAll(".lx-option").length, 2); t.press("Go to combat"); check("shortcut keeps positions", t.sent, [{ shorten: { at_index: 3 } }]); t = make("SHORTCUT_RESPONSE"); t.main(); check("shortcut accept", t.sent, ["accept"]);
  });
  await test("objects", async () => {
    let t = make("SELECT_OBJECTS_FROM_ZONE"); t.d.pick(O(8)); t.press("Bramblehide"); t.press("Ziggurat"); check("select limit", t.d.halos().get("OBJ_42"), "target"); t.main(); check("select", t.sent, [{ submitObjectSelection: { objects: [8, 3] } }]);
    let ok = false; const power = { ...VARIANTS["SELECT_OBJECTS_FROM_ZONE:power"], ctx: { legal: async () => verdict(ok) } };
    t = make("SELECT_OBJECTS_FROM_ZONE", power); t.d.pick(O(8)); t.d.pick(O(2)); t.main(); await settle(); check("power refused", t.sent, []); check("power says why", t.d.element.querySelector("[role=alert]")!.textContent, "Total power must be at least 5."); ok = true; t.main(); await settle(); check("power accepted", t.sent, [{ submitObjectSelection: { objects: [8, 2] } }]);
    t = make("SELECT_OBJECTS_FROM_ZONE", { ...power, options: { validator: { rule: { totalPower: { minimum: 1, powers: [[2, 1]] } } } } }); check("power malformed", [t.d.confirm(), t.d.pick(O(2))], [false, false]);
    t = make("CHOOSE_UNTAP_SET", { min: 0, max: 3 }); t.d.pick(O(9)); t.main(); check("untap", t.sent, [{ submitSet: { objects: [5, 2] } }]);
    t = make("MULLIGAN_DECISION"); t.main(); check("keep", t.sent, [{ keepHand: { bottom: [] } }]); t = make("MULLIGAN_DECISION"); t.press("Mulligan"); check("mulligan", t.sent, ["takeMulligan"]);
    t = make("MULLIGAN_DECISION", { ...VARIANTS["MULLIGAN_DECISION:bottom"], ctx: { canMulligan: false } }); check("bottom incomplete", t.d.confirm(), false); t.d.pick(O(8)); t.d.pick(O(5)); check("bottom badges", [...t.d.badges()], [["OBJ_8", 1], ["OBJ_5", 2]]); t.main(); check("bottom", t.sent, [{ keepHand: { bottom: [8, 5] } }]); check("no mulligan offered", [...t.d.element.querySelectorAll("button")].some((b) => b.textContent === "Mulligan"), false);
    t = make("PREGAME_ACTION"); t.d.pick(O(1)); t.main(); check("pregame", t.sent, [{ submitPregame: { objects: [1] } }]); t = make("PREGAME_ACTION"); t.main(); check("pregame none", t.sent, [{ submitPregame: { objects: [] } }]);
  });
  await test("frame", () => {
    const t = make("CHOOSE_TARGETS"); let n = 0; t.d.onChange(() => n++); t.d.pick(O(21)); check("onChange fires", n > 0, true); t.main(); t.main(); check("no double send", t.sent.length, 1); t.d.dispose(); check("dead after dispose", [t.d.pick(O(22)), t.d.confirm()], [false, false]);
    const kinds = Object.keys(SAMPLES) as Kind[]; check("twenty kinds", kinds.length, 20);
    for (const k of kinds) { const x = make(k); check("labelled " + k, [...x.d.element.querySelectorAll("button, input")].every((b) => (b.getAttribute("aria-label") ?? b.textContent ?? "").trim() !== ""), true); }
  });
  out.prepend(`${failed ? "FAILED " + failed : "ALL PASS"} (${passed} checks)\n`);
  console.warn(failed ? "selftest failed " + failed : "selftest ok " + passed);
}
