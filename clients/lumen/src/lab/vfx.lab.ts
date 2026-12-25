// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { CanvasTexture, Mesh, MeshStandardMaterial, PlaneGeometry, RepeatWrapping, SRGBColorSpace, Vector3 } from "three";
import "@fontsource-variable/cinzel";
import type { ArrowStyle, Battlefield, BattlefieldId, BattlefieldInfo, BurstKind, CardFace, CardObject, ManaColor } from "../contracts";
import { createCards } from "../cards";
import { createVfx } from "../vfx";
import type { Lab } from "./main";

/*
 * m=vfx&id=<what>            what is played at t = 0.1
 *   burst&kind=  impact&power=  bolt&c=R  arrive&c=G[&big]  signature&sig=titan[&theirs]  sweep&sweep=bell
 *   destroy&c=B  banish  mana  numbers  arrows  victory&won=1|0|draw  shock  idle
 * &bf=vesper   on a real battlefield      &x=&z= target      &info   draw statistics      &still  reduced motion
 */
const FACES: Record<string, [string, string, ManaColor[], number]> = {
  ixaru: ["Ixaru, the Rooted Sun", "{4}{G}{W}", ["W", "G"], 7], countess_orsolya: ["Countess Orsolya Vane", "{3}{W}{B}", ["W", "B"], 4],
  kaida_nine: ["Kaida-9, Storm Circuit", "{3}{U}{R}", ["U", "R"], 5], nyxaltis: ["Nyxaltis, the Unlit Star", "{4}{U}{B}", ["U", "B"], 6],
  vinebound_colossus: ["Vinebound Colossus", "{3}{G}", ["G"], 4], candlelit_sentry: ["Candlelit Sentry", "{W}", ["W"], 1],
  sanguine_courtier: ["Sanguine Courtier", "{2}{B}", ["B"], 3], skyrail_enforcer: ["Skyrail Enforcer", "{3}{R}", ["R"], 4],
  holo_courier: ["Holo Courier", "{U}", ["U"], 1], facet_golem: ["Facet Golem", "{3}", [], 3],
};
const BY_COLOR: Record<string, string> = { W: "candlelit_sentry", U: "holo_courier", B: "sanguine_courtier", R: "skyrail_enforcer", G: "vinebound_colossus", C: "facet_golem" };
const BY_SIGNATURE: Record<string, string> = { titan: "ixaru", spectral: "countess_orsolya", storm: "kaida_nine", eclipse: "nyxaltis" };
const fields = import.meta.glob<{ info: BattlefieldInfo }>(["../battlefields/*.ts", "!../battlefields/index.ts"]);

function table(lab: Lab) {
  const c = document.createElement("canvas"), S = 1024;
  c.width = c.height = S;
  const g = c.getContext("2d")!;
  g.fillStyle = "#3d3a44";
  g.fillRect(0, 0, S, S);
  let seed = 7;
  const r = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  for (let i = 0; i < 8; i++) for (let j = 0; j < 8; j++) {
    const v = 52 + r() * 14;
    g.fillStyle = `rgb(${v},${v * 0.95},${v * 1.1})`;
    g.fillRect(i * 128 + 3 + (j % 2) * 64, j * 128 + 3, 122, 122);
  }
  for (let i = 0; i < 5000; i++) {
    g.fillStyle = `rgba(${r() < 0.5 ? "0,0,0" : "255,240,220"},${r() * 0.07})`;
    g.fillRect(r() * S, r() * S, r() * 26, r() * 8);
  }
  const map = new CanvasTexture(c);
  map.colorSpace = SRGBColorSpace;
  map.wrapS = map.wrapT = RepeatWrapping;
  map.repeat.set(4, 4);
  const floor = new Mesh(new PlaneGeometry(50, 50), new MeshStandardMaterial({ map, roughness: 0.75 }));
  floor.rotation.x = -Math.PI / 2;
  floor.receiveShadow = true;
  lab.stage.scene.add(floor);
}

export async function run(lab: Lab) {
  const { stage, params, sound, onStep, ui } = lab, id = params.get("id") ?? "signature", num = (k: string, d: number) => Number(params.get(k) ?? d);
  const field = params.get("bf") as BattlefieldId | null;
  let place: Battlefield | null = null;
  if (field && fields[`../battlefields/${field}.ts`]) {
    place = await (await fields[`../battlefields/${field}.ts`]()).info.load(stage, sound);
    stage.scene.add(place.group);
    stage.setMood(place.mood);
    stage.add(place);
  } else table(lab);
  const vfx = stage.add(createVfx(stage, sound));
  await document.fonts.load('900 100px "Cinzel Variable"');
  const cards = createCards(stage);
  const c = params.get("c") ?? "G", colors = (c === "C" ? [] : c.split("")) as ManaColor[], sig = params.get("sig") ?? "titan";
  const hero = id === "signature" ? (BY_SIGNATURE[sig] ?? "vinebound_colossus") : (BY_COLOR[c[0]] ?? "facet_golem");
  await cards.preload([hero, ...(params.has("lean") ? [] : Object.values(BY_COLOR))]).catch(() => undefined);
  const lay = (slug: string, x: number, z: number): CardObject => {
    const [name, cost, cs, power] = FACES[slug], o = stage.add(cards.create());
    const face: CardFace = { id: "lumen." + slug, name, cost, colors: cs, types: ["CREATURE"], typeLine: "Creature", text: "", power, toughness: power, rarity: "rare", art: slug, style: "standard", foil: false };
    o.setFace(face);
    o.setMode("tile", true);
    o.group.position.set(x, 0.09, z);
    o.group.rotation.x = -Math.PI / 2;
    stage.scene.add(o.group);
    return o;
  };
  if (!params.has("lean")) {
    const row = Object.values(BY_COLOR);
    row.slice(0, 5).forEach((s, i) => lay(s, (i - 2) * 2.6 + (i > 1 ? 1.3 : -1.3), i === 4 ? 2 : i % 2 ? 2 : 2));
    row.slice(1, 5).forEach((s, i) => lay(s, (i - 1.5) * 2.2, -1.9));
  }
  const at = new Vector3(num("x", id === "signature" || id === "arrive" ? 0 : 0), 0.09, num("z", 2));
  const mine = !params.has("theirs");
  if (!mine) at.z = -1.9;
  const main = ["arrive", "signature", "destroy", "banish", "idle"].includes(id) ? lay(hero, at.x, at.z) : null;
  if (main && ["arrive", "signature"].includes(id)) {
    main.group.position.set(at.x + 1.5, 2, at.z + 2.5);
    if (id === "arrive" && !params.has("far")) main.group.position.copy(at);
  }
  const from = new Vector3(num("fx", -5), 0.2, num("fz", 3.6)), to = new Vector3(num("tx", 3.3), 0.2, num("tz", -1.9));
  const resolved: string[] = [];
  const note = (p: Promise<void>) => void p.then(() => resolved.push(stage.time.toFixed(2)));
  const play: Record<string, () => void> = {
    burst: () => ((params.get("kind")?.split(",") ?? ["spark", "ember", "petal", "shard", "smoke", "dust", "holy", "toxic", "frost", "arcane", "blood", "leaf", "coin", "confetti"]) as BurstKind[])
      .forEach((k, i, all) => vfx.burst(k, all.length < 2 ? at : new Vector3(((i % 5) - 2) * 3.2, 0.3, Math.floor(i / 5) * 3.4 - 3), { power: num("power", 1) })),
    impact: () => vfx.impact(new Vector3(0, 0.2, 0), new Vector3(0.3, 0, -1), num("power", 5)),
    bolt: () => note(vfx.bolt(from, to, { colors, power: num("power", 3) })),
    arrive: () => note(vfx.arrive(main!, at, colors, params.has("big"))),
    signature: () => note(vfx.signature(sig, main!, at, mine)),
    sweep: () => note(vfx.sweep(params.get("sweep") ?? undefined, new Vector3(0, 0, 0))),
    destroy: () => note(vfx.destroy(main!, colors)),
    banish: () => note(vfx.banish(main!)),
    mana: () => (["W", "U", "B", "R", "G", "C"] as const).forEach((k, i) => vfx.mana(new Vector3(i * 1.6 - 4, 0.1, 4.6), new Vector3(0, 0.6, 1), k)),
    numbers: () => {
      vfx.number(new Vector3(-3.9, 0.3, -1.9), "-3", "damage");
      vfx.number(new Vector3(0, 0.3, 0), "-12", "damage");
      vfx.number(new Vector3(3.9, 0.3, 2), "+4", "heal");
      vfx.number(new Vector3(-3.9, 0.3, 2), "+3/+3", "buff");
      vfx.number(new Vector3(3.9, 0.3, -1.9), "Countered", "neutral");
    },
    arrows: () => (["target", "attack", "block", "stack"] as ArrowStyle[]).forEach((s, i) => {
      const a = vfx.arrow(s);
      a.set(new Vector3([-3.9, -1.3, 1.3, 8][i], 0.2, [2, 2, 2, -3][i]), new Vector3([-3.3, -1.1, 3.3, 3.9][i], 0.2, [-1.9, -1.9, -1.9, 2][i]));
      if (params.has("release")) onStep((t) => t > num("release", 1) && a.release());
    }),
    victory: () => vfx.victory(params.get("won") === "draw" ? null : params.get("won") !== "0"),
    shock: () => vfx.shockwave(new Vector3(0, 0, 0), { radius: num("r", 5) }),
    idle: () => undefined,
  };
  let next = 0.1;
  const label = document.createElement("div");
  label.style.cssText = "position:absolute;left:12px;top:10px;font:13px/1.5 monospace;color:#cfe;white-space:pre";
  if (params.has("info")) ui.append(label);
  // Compile and first upload happen before the pictures start.
  onStep((t) => {
    if (t >= next) {
      next = params.has("loop") ? t + num("loop", 4) : Infinity;
      play[id]?.();
    }
    const { render, memory } = stage.renderer.info;
    if (params.has("info")) label.textContent = `t ${t.toFixed(2)}  calls ${render.calls}  tris ${render.triangles}  geo ${memory.geometries} tex ${memory.textures}\nresolved ${resolved.join(" ")}  heard ${lab.sound.heard.join(" ")}`;
  });
}
