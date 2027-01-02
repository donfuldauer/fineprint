// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { Answer, Integer, PendingChoice, Target } from "@fineprint/wasm";
import type { Halo } from "../contracts";
import { UNKNOWN } from "../game/reading";
import type { Decision, DecisionContext, TriggerInfo } from "./contract";
import { attrs, button, el, picture, plural, rich, segmented, words } from "./dom";
import { sortable, stepper } from "./fields";
import { icon } from "./icons";
import { objectKey, Panel, playerKey, range, Selection, targetKey, type Context, type Link } from "./panel";
import { castWay, costText, happening, purpose, verdictText } from "./reasons";
import { cardOption, passLabel } from "./words";

type Of<K extends PendingChoice["choiceType"]> = Extract<PendingChoice, { choiceType: K }>;
const record = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const integer = (v: unknown): v is Integer => typeof v === "bigint" || Number.isSafeInteger(v);
const count = (n: number) => BigInt(n);

/** Ids inside a text of the engine become names. */
const named = (text: string, ctx: Context) => text
  .replace(/\b(?:OBJ_|object )(\d+)\b/g, (_, n: string) => ctx.label("OBJ_" + n))
  .replace(/\b(?:PLAYER_|player )(\d+)\b/g, (_, n: string) => ctx.label("PLAYER_" + n));

export function createDecision(q: PendingChoice, context: DecisionContext): Decision {
  const ctx = context as Context;
  switch (q.choiceType) {
    case "PRIORITY_ACTION": return priority(q, ctx);
    case "CHOOSE_MODES": return modes(q, ctx);
    case "CHOOSE_COSTS_AND_X": return costs(q, ctx);
    case "CHOOSE_TARGETS": return targets(q, ctx);
    case "DIVIDE_VALUE": return divide(q, ctx);
    case "PAY_MANA_AND_COSTS": return pay(q, ctx);
    case "DECLARE_ATTACKERS": return attackers(q, ctx);
    case "DECLARE_BLOCKERS": return blockers(q, ctx);
    case "ORDER_SIMULTANEOUS_TRIGGERS": return triggers(q, ctx);
    case "CHOOSE_OPTIONAL_TRIGGER": return optional(q, ctx);
    case "CHOOSE_REPLACEMENT_EFFECT": return replacement(q, ctx);
    case "SELECT_OBJECTS_FROM_ZONE": return select(q, ctx);
    case "ORDER_CARDS": return orderCards(q, ctx);
    case "CHOOSE_PLAYER": return choosePlayer(q, ctx);
    case "CHOOSE_OPTION_OR_VALUE": return value(q, ctx);
    case "CHOOSE_CARD_NAME": return cardName(q, ctx);
    case "CHOOSE_UNTAP_SET": return untap(q, ctx);
    case "SHORTCUT_RESPONSE": return shortcut(q, ctx);
    case "MULLIGAN_DECISION": return mulligan(q, ctx);
    case "PREGAME_ACTION": return pregame(q, ctx);
    default: {
      q satisfies never;
      throw new Error("Unknown choice type");
    }
  }
}

/** Says which spell or ability is asking, and what it does unless the panel tells that itself. */
function origin(p: Panel, text = true) {
  const { q, ctx } = p, source = q.reason.source;
  const name = ctx.about?.name ?? ctx.casting ?? (source === null ? null : ctx.label(objectKey(source)));
  if (q.reason.cr?.startsWith("Subgame ")) p.head.append(el("p", "from", q.reason.cr.split(" · ")[0]));
  if (name && name !== UNKNOWN) p.head.append(el("p", "from", name));
  if (text && ctx.about?.text) p.head.append(el("p", "says", rich(ctx.about.text, ctx.manaGlyph, 14)));
}

/** Selection list for cards or permanents, as rows on the dock or as large cards in a sheet. */
function objectList(p: Panel, sel: Selection<Integer>, label: string, sub?: (id: Integer) => string, numbered = false) {
  const keys = sel.items.map(objectKey), names = p.names(keys);
  const wide = p.layout === "wide";
  const box = p.list(label, wide ? "cards" : "list");
  box.style.setProperty("--n", String(keys.length));
  const press = (i: number) => {
    const did = sel.toggle(i);
    if (did === "full") return p.fail(range(sel.min, sel.max) + ". Put one back first.");
    p.ctx.sound.sfx(did === "added" ? "card.lift" : "ui.toggle", { gain: 0.6 });
    p.changed();
  };
  const nodes = keys.map((key, i) => {
    const spec = { key, label: names.get(key)!, sub: sub?.(sel.items[i]), press: () => press(i) };
    const node = wide ? p.card(spec) : p.row(spec);
    node.style.setProperty("--i", String(i));
    box.append(node);
    return node;
  });
  if (wide && keys.length > 14) {
    const input = attrs(el("input"), { type: "search", placeholder: "Find a card", "aria-label": "Find a card" });
    input.oninput = () => nodes.forEach((n, i) => { n.hidden = !names.get(keys[i])!.toLowerCase().includes(input.value.trim().toLowerCase()); });
    box.before(el("label", "lx-input find", icon("search"), input));
  }
  p.watch(() => nodes.forEach((n, i) => p.mark(n, sel.order(i), numbered)));
  p.onPick = (key) => {
    const i = keys.indexOf(key);
    if (i < 0) return false;
    press(i);
    return true;
  };
  p.readHalos = () => keys.map((k, i): [string, Halo] => [k, sel.order(i) ? "selected" : "target"]);
  p.readBadges = () => (numbered ? sel.chosen.map((i, n): [string, number] => [keys[i], n + 1]) : []);
}

/* ---------------------------------------------------------------- priority */

function priority(q: Of<"PRIORITY_ACTION">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Your move");
  const actions = q.payload.actions.filter((a) => a !== "passPriority");
  const of = (a: Answer) => {
    if (typeof a === "string") return null;
    if ("playLand" in a) return a.playLand.object;
    if ("initiateCast" in a) return a.initiateCast.object;
    if ("activate" in a) return a.activate.object;
    if ("specialAction" in a) return a.specialAction.object;
    return null;
  };
  const keyOf = (a: Answer) => { const id = of(a); return id === null ? null : objectKey(id); };
  const names = p.names(actions.flatMap((a) => keyOf(a) ?? []));
  const byKey = new Map<string, Answer[]>();
  const describe = (a: Answer): [string, string] => {
    if (typeof a === "string") return [words(a), ""];
    const name = names.get(keyOf(a) ?? "") ?? "";
    // The table can hold two cards of one name, so only a card with two sides leaves out the number.
    const side = (index: Integer) => ctx.side?.(keyOf(a)!, Number(index)) ?? (index ? name + " (side " + (Number(index) + 1) + ")" : name);
    if ("playLand" in a) return ["Play " + side(a.playLand.face_index), "Land for the turn"];
    if ("initiateCast" in a) {
      const c = a.initiateCast;
      return ["Cast " + side(c.face_index), castWay(c.cast_mode) ?? ctx.cost?.(c.cast_mode, keyOf(a)!)[0] ?? words(c.cast_mode)];
    }
    if ("activate" in a) return [name, ctx.ability(objectKey(a.activate.object), a.activate.ability_id)];
    // Its object is the permission, not a card.
    if ("specialAction" in a && a.specialAction.kind === "PLAY_FROM_OUTSIDE") return ["Play a card from outside the game", ""];
    const door = "specialAction" in a ? ["UNLOCK_LEFT", "UNLOCK_RIGHT"].indexOf(a.specialAction.kind) : -1;
    if (door >= 0) return ["Unlock " + side(door), ""];
    if ("specialAction" in a) return [words(a.specialAction.kind), name];
    return [words(Object.keys(a)[0]), ""];
  };
  const box = p.list("Actions");
  const rows = actions.map((a) => {
    const key = keyOf(a), [label, sub] = describe(a), face = key ? ctx.face(key) : null;
    if (key) byKey.set(key, [...(byKey.get(key) ?? []), a]);
    const node = p.row({
      key: key ?? undefined, label, sub: sub && rich(sub, ctx.manaGlyph, 13), instant: true, press: () => p.send(a),
      end: typeof a !== "string" && "initiateCast" in a && face?.cost ? rich(face.cost, ctx.manaGlyph, 16) : undefined,
      icon: icon("activated"),
    });
    box.append(node);
    return { node, key };
  });
  let open = false, only: string | null = null;
  const more = button("lx-button more", () => { open = !open; only = null; p.changed(); }, icon("log"), el("span"));
  if (actions.length) p.foot.prepend(more);
  if (ctx.passTurn) {
    const rest = button("lx-button more", ctx.passTurn, icon("skip"), el("span", "", "Pass until end of turn"));
    rest.title = "Stops earlier when an opponent acts or you have a choice to make";
    p.foot.prepend(rest);
  }
  const close = button("lx-button", () => { open = false; only = null; p.changed(); }, "Close");
  close.dataset.sfx = "back";
  p.extras.append(close);
  p.watch(() => {
    p.sheet.hidden = !open && !only;
    p.title.textContent = only ? names.get(only) ?? "Choose an action" : "Your move";
    for (const r of rows) r.node.hidden = only !== null && r.key !== only;
    more.lastElementChild!.textContent = plural(actions.length, "action");
    more.setAttribute("aria-expanded", String(open));
  });
  if (!q.payload.canPass) { open = true; p.changed(); }
  p.main(() => {
    if (only) return { text: "Choose one", ready: false };
    if (!q.payload.canPass) return { text: "Choose an action", ready: false };
    if (ctx.stack > 0) return { text: "Resolve", hint: ctx.stack > 1 ? "Top of " + ctx.stack + " on the stack" : "Let it happen", ready: true };
    const [text, hint] = passLabel(ctx.step, ctx.mine);
    return { text, hint, ready: true };
  }, () => p.send("passPriority"));
  p.onPick = (key) => {
    const found = byKey.get(key);
    if (!found) return false;
    if (found.length === 1) p.send(found[0]);
    else { only = only === key ? null : key; p.changed(); }
    return true;
  };
  p.readHalos = () => [...byKey.keys()].map((k): [string, Halo] => [k, only === k ? "selected" : "playable"]);
  return p;
}

/* ----------------------------------------------------- casting and paying */

function modes(q: Of<"CHOOSE_MODES">, ctx: Context) {
  const p = new Panel(q, ctx, "wide", q.min === q.max && BigInt(q.min) === 1n ? "Choose one" : range(q.min, q.max));
  const { repeatsAllowed, modeCosts } = q.payload, labels = ctx.modes ?? q.payload.labels;
  const face = q.reason.source === null ? null : ctx.face(objectKey(q.reason.source));
  // The picture tells what the card says.
  origin(p, !face);
  const side = face ? el("div", "source", picture(ctx.portrait, face, 260)) : null;
  const box = attrs(el("div", "modes"), { role: "group", "aria-label": "Modes" });
  p.body.append(el("div", "split", side, box));
  const chosen: number[] = [];
  const limit = () => chosen.length >= q.max;
  const rows = labels.map((text, i) => {
    const r = p.row({
      label: text, node: rich(text, ctx.manaGlyph, 17), icon: icon("spell"), face: null,
      sub: modeCosts[i] ? el("span", "", "Extra cost ", rich(costText(modeCosts[i]), ctx.manaGlyph, 14)) : undefined,
      press: () => {
        const at = chosen.indexOf(i);
        if (!repeatsAllowed && at >= 0) chosen.splice(at, 1);
        else if (BigInt(q.max) === 1n) chosen.splice(0, 1, i);
        else if (limit()) return p.fail(range(q.min, q.max) + ".");
        else chosen.push(i);
        p.changed();
      },
    });
    r.classList.add("lx-glass");
    r.style.setProperty("--i", String(i));
    box.append(r);
    return r;
  });
  if (repeatsAllowed) {
    const tally = p.note("");
    tally.setAttribute("aria-live", "polite");
    const undo = p.extra("Undo last", () => { chosen.pop(); p.changed(); });
    p.watch(() => {
      undo.disabled = !chosen.length;
      tally.textContent = chosen.length ? "In order: " + chosen.map((i) => labels[i]).join(", then ") : "The same option can be chosen more than once.";
    });
  }
  p.watch(() => rows.forEach((r, i) => {
    const times = chosen.filter((x) => x === i).length;
    p.mark(r, repeatsAllowed ? times : chosen.indexOf(i) + 1, repeatsAllowed || BigInt(q.max) !== 1n);
  }));
  p.main(() => ({
    text: chosen.length || BigInt(q.min) === 0n ? "Confirm" : "Choose an option",
    hint: BigInt(q.max) > 1n ? chosen.length + " of " + q.max : "", ready: chosen.length >= q.min && chosen.length <= q.max,
  }), () => p.send({ selectModes: { modes: [...chosen] } }));
  return p;
}

function costs(q: Of<"CHOOSE_COSTS_AND_X">, ctx: Context) {
  const { alternativeCosts, additionalCosts, xRange, symbolSlots, harmonizeCandidates } = q.payload;
  const only = !alternativeCosts.length && !xRange && !symbolSlots.length && !harmonizeCandidates.length && additionalCosts.length === 1;
  // The panel starts from the engine's own answer: some casts need one of the other costs.
  const own = q.defaultOnTimeout, start = typeof own === "object" && "configureCosts" in own ? own.configureCosts : null;
  let alternative = start?.alternative ?? null, harmonize = start?.harmonize ?? null;
  // A cast that was started for another cost has no way back to the regular one.
  const regular = alternative === null ? ["Regular cost"] : [], skip = regular.length, ways = alternativeCosts.length && alternativeCosts.length + skip;
  const p = new Panel(q, ctx, "dock", xRange && ways < 2 && !additionalCosts.length ? "Choose X"
    : only ? "Pay the extra cost?" : ways > 1 ? "How do you want to pay?" : "Set the cost");
  origin(p);
  let x: bigint | null = xRange ? BigInt(start?.x ?? xRange[0]) : null;
  const added = new Selection(additionalCosts.map((_, i) => i), 0, additionalCosts.length);
  added.chosen.push(...(start?.additional ?? []));
  const symbols = symbolSlots.map((_, i) => start?.symbol_options[i] ?? 0);
  const say = (label: string) => ctx.cost?.(label) ?? [label];
  // One choice out of several, drawn as rows that work like a radio group.
  const single = (label: string, items: { text: string; key?: string }[], at: number, pick: (i: number) => void) => {
    p.body.append(el("h3", "", label));
    const box = p.list(label);
    const rows = items.map((item, i) => {
      const r = p.row({ key: item.key, label: item.text, node: rich(costText(item.text), ctx.manaGlyph, 16), press: () => { at = i; pick(i); p.changed(); } });
      box.append(r);
      return r;
    });
    p.watch(() => rows.forEach((r, i) => p.mark(r, i === at ? 1 : 0, false)));
  };
  if (ways > 1)
    single("Pay with", [...regular, ...alternativeCosts.map((c) => say(c)[0])].map((text) => ({ text })), alternative ?? 0, (i) => { alternative = i < skip ? null : i - skip; });
  // "This, or else that" is one choice out of two.
  const either = additionalCosts.map((c) => say(c).length > 1);
  either.forEach((two, i) => {
    if (two) single("Pay with", say(additionalCosts[i]).map((text) => ({ text })), added.order(i) ? 0 : 1, (at) => { if (!at !== !!added.order(i)) added.toggle(i); });
  });
  if (either.includes(false)) {
    p.body.append(el("h3", "", "Add"));
    const box = p.list("Additional costs");
    const rows = additionalCosts.flatMap((label, i) => {
      if (either[i]) return [];
      const text = say(label)[0], r = p.row({ label: text, node: rich(costText(text), ctx.manaGlyph, 16), press: () => { added.toggle(i); p.changed(); } });
      box.append(r);
      return [{ r, i }];
    });
    p.watch(() => rows.forEach(({ r, i }) => p.mark(r, added.order(i), false)));
  }
  if (xRange) {
    const [low, high] = xRange;
    const s = stepper("Value of X", low, high, x ?? low, (v) => { x = v; p.changed(); });
    const row = el("div", "xrow", el("b", "big", "X"), s.element);
    p.body.append(row);
    if (BigInt(high) - BigInt(low) <= 60n && BigInt(high) > BigInt(low)) {
      const slider = attrs(el("input"), { type: "range", min: String(low), max: String(high), step: 1, "aria-label": "Value of X" });
      slider.value = String(low);
      slider.oninput = () => s.set(BigInt(slider.value));
      p.body.append(slider);
      p.watch(() => {
        if (x !== null) slider.value = String(x);
        slider.style.setProperty("--at", (100 * Number(BigInt(slider.value) - BigInt(low))) / Number(BigInt(high) - BigInt(low)) + "%");
      });
    } else p.note("From " + low + " to " + high);
  }
  symbolSlots.forEach((choices, i) => {
    const line = segmented("Symbol " + (i + 1), choices.map((c, value) => {
      const m = /^\{?([^{}\s]{1,3})\}?$/.exec(c);
      return { value, text: m ? "" : costText(c), node: m ? rich("{" + m[1] + "}", ctx.manaGlyph, 20) : undefined };
    }), symbols[i], (v) => { symbols[i] = v; p.changed(); });
    choices.forEach((c, k) => line.children[k].setAttribute("aria-label", costText(c)));
    p.body.append(el("div", "field", el("span", "", symbolSlots.length > 1 ? "Symbol " + (i + 1) : "Pay with"), line));
  });
  if (harmonizeCandidates.length) {
    const keys = harmonizeCandidates.map(objectKey), names = p.names(keys);
    single("Help from", [{ text: "None" }, ...keys.map((key) => ({ text: names.get(key)!, key }))], harmonize === null ? 0 : keys.indexOf(objectKey(harmonize)) + 1, (i) => { harmonize = i ? harmonizeCandidates[i - 1] : null; });
    p.readHalos = () => keys.map((k, i): [string, Halo] => [k, harmonize === harmonizeCandidates[i] ? "selected" : "target"]);
  }
  const extra = () => (only && !either[0] ? (added.chosen.length ? "Cast with it" : "Cast without it") : "Confirm cost");
  p.main(() => ({ text: xRange ? (x === null ? "Enter a value" : "X is " + x) : extra(), ready: !xRange || x !== null }),
    () => p.send({ configureCosts: { alternative, additional: added.values, x, symbol_options: [...symbols], harmonize } }));
  return p;
}

function targets(q: Of<"CHOOSE_TARGETS">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Choose a target");
  origin(p);
  const { slots, mayKeepIllegal } = q.payload;
  let lastTarget: (() => string | undefined) | undefined;
  const slotsOf = slots.map((s) => {
    const items = [...new Map((mayKeepIllegal ? [...s.legal, ...s.current] : s.legal).map((t) => [targetKey(t), t])).values()];
    const sel = new Selection(items, s.min, s.max), keys = items.map(targetKey);
    // A copied or redirected spell starts from the targets it already has.
    for (const t of s.current) { const i = keys.indexOf(targetKey(t)); if (i >= 0 && !sel.order(i) && sel.chosen.length < s.max) sel.chosen.push(i); }
    const groups = s.groups?.map((g) => new Set(g.map(targetKey)));
    const amounts = new Map(s.total?.values.map(({ target, value }) => [targetKey(target), BigInt(value)] as const));
    const used = () => sel.chosen.reduce((sum, i) => sum + (amounts.get(keys[i]) ?? 0n), 0n);
    const totalFits = () => !s.total || used() <= BigInt(s.total.max);
    const previous = lastTarget;
    lastTarget = () => keys[sel.chosen[0]];
    const fits = (i: number): boolean => {
      if (sel.order(i)) return true;
      if (s.previous) {
        const anchor = previous?.();
        if (!anchor) return false;
        if (s.previous === "DIFFERENT") return anchor !== keys[i];
        return !!groups?.some((g) => g.has(anchor) && g.has(keys[i]));
      }
      return !groups?.length || sel.max === 1 ||
        groups.some((g) => g.has(keys[i]) && sel.chosen.every((j) => g.has(keys[j]) !== !!s.distinctGroups));
    };
    const hint = s.group ? ({
      SHARED_CARD_TYPE: "Choose targets that share a card type.",
      SHARED_PERMANENT_TYPE: "Choose targets that share a permanent type.",
      SHARED_CREATURE_TYPE: "Choose targets that share a creature type.",
      SHARED_COLOR: "Choose targets that share a color.",
      SHARED_NAME: "Choose targets that share a name.",
      EQUAL_POWER: "Choose creatures with equal power.",
      EQUAL_TOUGHNESS: "Choose creatures with equal toughness.",
      EQUAL_MANA_VALUE: "Choose targets with equal mana value.",
      DIFFERENT_MANA_VALUES: "Choose targets with different mana values.",
    })[s.group] : s.previous === "DIFFERENT" ? "Choose a different target." :
      s.previous === "OWNED_BY" ? "Choose cards owned by the selected player." :
      s.previous === "CONTROLLED_BY" ? "Choose objects controlled by the selected player." :
      s.distinctGroups ? "Choose at most one target per opponent." : "Choose cards from one graveyard.";
    return { sel, keys, fits, hint, grouped: !!groups?.length, totalFits, used, amounts };
  });
  const names = p.names(slotsOf.flatMap((s) => s.keys));
  // A part of the spell that takes no target this time isn't shown.
  const used = slotsOf.filter((s) => s.keys.length || s.sel.max > 0), asked = used.length ? used : slotsOf;
  const several = asked.length > 1 || asked.some((s) => s.sel.max > 1);
  if (several) p.title.textContent = "Choose targets";
  const toggle = (slot: number, i: number) => {
    const s = slotsOf[slot];
    if (!s.fits(i)) return p.fail(s.hint);
    const did = s.sel.toggle(i);
    if (did !== "full" && slots[slot + 1]?.previous) slotsOf[slot + 1].sel.chosen.length = 0;
    if (did === "full") return p.fail("That is already the most targets you can choose.");
    ctx.sound.sfx("target", { gain: 0.7 });
    p.say((did === "added" ? "Targeting " : "No longer targeting ") + names.get(s.keys[i]));
    p.changed();
  };
  slotsOf.forEach((s, n) => {
    const at = asked.indexOf(s) + 1;
    if (!at) return;
    if (several) p.body.append(el("h3", "", (asked.length > 1 ? "Target " + at + " · " : "") + range(s.sel.min, s.sel.max).toLowerCase()));
    if (slots[n].previous || (s.grouped && s.sel.max > 1)) p.body.append(el("p", "lx-hint", s.hint));
    const total = slots[n].total;
    if (total) {
      const tally = el("p", "lx-hint", "");
      tally.setAttribute("aria-live", "polite");
      p.body.append(tally);
      p.watch(() => {
        tally.textContent = "Total " + words(total.metric).toLowerCase() + " " + s.used() + " of " + total.max +
          (s.totalFits() ? "" : " · Over the limit");
      });
    }
    const box = p.list("Target " + at);
    const rows = s.keys.map((key, i) => {
      const label = names.get(key)! + (s.amounts.has(key) ? " · " + s.amounts.get(key) : "");
      const r = p.row({ key, label, icon: icon(key.startsWith("PLAYER") ? "person" : "diamond"), press: () => toggle(n, i) });
      box.append(r);
      return r;
    });
    if (!rows.length) box.append(el("p", "lx-hint", "Nothing can be targeted here."));
    p.watch(() => rows.forEach((r, i) => {
      p.mark(r, s.sel.order(i), several);
      r.disabled = !s.fits(i);
    }));
  });
  p.foldable(slotsOf.reduce((n, s) => n + s.keys.length, 0));
  const chosen = () => slotsOf.flatMap((s) => s.sel.chosen.map((i) => s.keys[i]));
  p.main(() => {
    if (slotsOf.some((s) => !s.totalFits())) return { text: "Adjust targets", hint: "The selected total exceeds the limit", ready: false };
    const all = chosen(), ready = slotsOf.every((s) => s.sel.complete);
    if (!ready) return { text: several ? "Choose targets" : "Choose a target", hint: "On the table or in the list", ready };
    if (!all.length) return { text: "No targets", ready };
    return { text: "Confirm", hint: all.length === 1 ? names.get(all[0]) : all.length + " targets", ready };
  }, () => p.send({ selectTargets: { targets: slotsOf.map((s) => s.sel.values) } }));
  p.onPick = (key) => {
    // Undo first, then the first slot with room, then a single-target slot that can switch.
    const options = slotsOf.map((s, n) => ({ n, s, i: s.keys.indexOf(key) })).filter((o) => o.i >= 0);
    const hit = options.find((o) => o.s.sel.order(o.i)) ?? options.find((o) => o.s.fits(o.i) && o.s.sel.chosen.length < o.s.sel.max) ?? options.find((o) => o.s.fits(o.i));
    if (!hit) return false;
    toggle(hit.n, hit.i);
    return true;
  };
  p.readHalos = () => {
    const map = new Map<string, Halo>();
    for (const s of slotsOf) s.keys.forEach((k, i) => { if (s.sel.order(i)) map.set(k, "selected"); else if (s.fits(i) && !map.has(k)) map.set(k, "target"); });
    return map;
  };
  p.readBadges = () => (several ? chosen().map((k, i): [string, number] => [k, i + 1]) : []);
  p.readLinks = () => (q.reason.source === null ? [] : chosen().map((to): Link => ({ from: objectKey(q.reason.source!), to, style: "target" })));
  return p;
}

function divide(q: Of<"DIVIDE_VALUE">, ctx: Context) {
  const { total, recipients } = q.payload;
  const p = new Panel(q, ctx, "dock", "Divide " + total);
  origin(p);
  const keys = recipients.map(([t]) => targetKey(t)), names = p.names(keys);
  const box = p.list("Recipients", "list divide");
  const fields = recipients.map(([, min], i) => {
    const start = recipients.length === 1 ? total : min;
    const s = stepper(names.get(keys[i])!, min, total, start, () => p.changed());
    const face = ctx.face(keys[i]);
    box.append(el("div", "lx-share", p.thumb(keys[i], face) ?? el("span", "thumb glyph", icon("person")),
      el("span", "text", el("b", "", names.get(keys[i])), BigInt(min) > 0n && el("small", "", "At least " + min)), s.element));
    return s;
  });
  const left = () => fields.reduce<bigint | null>((sum, f) => (sum === null || f.value === null ? null : sum - f.value), BigInt(total));
  p.watch(() => { const l = left(); for (const f of fields) f.more.disabled = l === null || l <= 0n; });
  p.main(() => {
    const l = left();
    if (l === null) return { text: "Check the numbers", ready: false };
    if (l > 0n) return { text: l + " left to assign", ready: false };
    if (l < 0n) return { text: -l + " too many", ready: false };
    return { text: "Assign " + total, ready: true };
  }, () => p.send({ submitDivision: { assignments: recipients.map(([t], i): [Target, Integer] => [t, fields[i].value!]) } }));
  p.onPick = (key) => {
    const f = fields[keys.indexOf(key)];
    if (!f) return false;
    const l = left();
    if (l !== null && l > 0n && f.value !== null) { f.set(f.value + 1n); ctx.sound.sfx("target", { gain: 0.6 }); }
    else p.fail("Nothing left to assign. Lower another number first.");
    return true;
  };
  p.readHalos = () => keys.map((k, i): [string, Halo] => [k, (fields[i].value ?? 0n) > 0n ? "selected" : "target"]);
  p.readBadges = () => keys.map((k, i): [string, number] => [k, Number(fields[i].value ?? 0n)]);
  p.readLinks = () => (q.reason.source === null ? [] : keys.filter((_, i) => (fields[i].value ?? 0n) > 0n).map((to): Link => ({ from: objectKey(q.reason.source!), to, style: "target" })));
  return p;
}

function pay(q: Of<"PAY_MANA_AND_COSTS">, ctx: Context) {
  const { lockedTotal, methods, autoPay, optional: mayDecline, cancellable } = q.payload;
  const p = new Panel(q, ctx, "dock", "");
  origin(p, mayDecline);
  // "{0}, DISCARD" is a price without mana.
  const free = /^\{0\}, /.test(lockedTotal), price = costText(lockedTotal.replace(/^\{0\}, /, ""));
  const manaAbilities = free ? [] : q.payload.manaAbilities;
  const deed = /^[a-z]/.test(price) ? price[0].toUpperCase() + price.slice(1) : "Pay " + price;
  p.title.append(rich(deed + (mayDecline ? "?" : ""), ctx.manaGlyph, 22));
  const chosen = methods.map(([, ids]) => new Selection(ids, 0, ids.length));
  const mana = new Selection(manaAbilities, 0, manaAbilities.length);
  const manaKeys = manaAbilities.map(([id]) => objectKey(id));
  const names = p.names([...manaKeys, ...methods.flatMap(([, ids]) => ids.map(objectKey))]);
  methods.forEach(([text, ids], m) => {
    p.body.append(el("h3", "", costText(text)));
    const box = p.list(costText(text));
    const rows = ids.map((id, i) => {
      const r = p.row({ key: objectKey(id), label: names.get(objectKey(id))!, press: () => { chosen[m].toggle(i); p.changed(); } });
      box.append(r);
      return r;
    });
    p.watch(() => rows.forEach((r, i) => p.mark(r, chosen[m].order(i), false)));
  });
  if (manaAbilities.length) {
    p.body.append(el("h3", "", "Mana sources, in order"));
    const box = p.list("Mana sources");
    const rows = manaAbilities.map(([, ability], i) => {
      const r = p.row({
        key: manaKeys[i], label: names.get(manaKeys[i])!, sub: rich(ctx.ability(manaKeys[i], ability), ctx.manaGlyph, 13),
        press: () => { mana.toggle(i); ctx.sound.sfx("card.tap", { gain: 0.6 }); p.changed(); },
      });
      box.append(r);
      return r;
    });
    p.watch(() => rows.forEach((r, i) => p.mark(r, mana.order(i), true)));
    const clear = p.extra("Clear", () => { mana.chosen.length = 0; p.changed(); });
    p.watch(() => { clear.hidden = !mana.chosen.length; });
  }
  const picked = () => mana.chosen.length + chosen.reduce((n, s) => n + s.chosen.length, 0);
  const { preview } = ctx;
  const known = p.names(preview?.sources ?? []);
  if (preview?.sources.length) {
    const say = p.note("Taps " + preview.sources.map((k) => known.get(k)).join(", ") + ".");
    p.watch(() => { say.hidden = picked() > 0; });
  }
  const auto = (): Answer => ({ payCosts: { auto_pay: true, methods: [], mana_abilities: [] } });
  const manual = (): Answer => ({
    payCosts: {
      auto_pay: false,
      methods: chosen.map((s, i): [number, Integer[]] => [i, s.values]).filter(([, ids]) => ids.length),
      mana_abilities: mana.values,
    },
  });
  const usesAuto = () => autoPay && !picked();
  // The shown taps are the main button. Without them the engine finds its own.
  const usesPreview = () => !!preview && !picked();
  if ((autoPay || preview) && !free) {
    const other = p.extra("", () => p.send(usesPreview() || usesAuto() ? manual() : preview?.answer ?? auto()));
    p.watch(() => { other.textContent = usesPreview() || usesAuto() ? "Use mana pool only" : "Pay for me"; });
  }
  if (mayDecline) p.extra("Decline", () => p.send("declineOptionalPayment"), "back");
  if (cancellable && !ctx.cancel) p.extra("Cancel", () => p.send("cancelAndRollback"), "back");
  p.foldable(manaAbilities.length + methods.reduce((n, [, ids]) => n + ids.length, 0));
  p.main(() => free && !picked() && (autoPay || preview) ? { text: deed, ready: true } : usesPreview() ? { text: "Pay", hint: preview!.sources.length ? "Taps " + plural(preview!.sources.length, "source") : "", ready: true } : usesAuto()
    ? { text: "Pay for me", hint: "Taps the sources for you", ready: true }
    : { text: "Pay", hint: picked() ? plural(picked(), "source") + " chosen" : "From your mana pool", ready: true },
  () => p.send(usesPreview() ? preview!.answer : usesAuto() ? auto() : manual()));
  p.onPick = (key) => {
    const at = manaKeys.flatMap((k, i) => (k === key ? [i] : []));
    if (at.length) {
      // Repeated clicks walk through the abilities of one source, then let go of it.
      const now = at.findIndex((i) => mana.order(i));
      if (now >= 0) mana.toggle(at[now]);
      if (now + 1 < at.length) mana.toggle(at[now + 1]);
      ctx.sound.sfx("card.tap", { gain: 0.6 });
      p.changed();
      return true;
    }
    for (const [m, [, ids]] of methods.entries()) {
      const i = ids.findIndex((id) => objectKey(id) === key);
      if (i >= 0) { chosen[m].toggle(i); p.changed(); return true; }
    }
    return false;
  };
  p.readHalos = () => {
    const map = new Map<string, Halo>();
    manaKeys.forEach((k, i) => { if (mana.order(i)) map.set(k, "selected"); else if (!map.has(k)) map.set(k, "playable"); });
    if (!picked()) for (const k of preview?.sources ?? []) map.set(k, "target");
    methods.forEach(([, ids], m) => ids.forEach((id, i) => { const k = objectKey(id); if (chosen[m].order(i)) map.set(k, "selected"); else if (!map.has(k)) map.set(k, "playable"); }));
    return map;
  };
  p.readBadges = () => mana.chosen.map((i, n): [string, number] => [manaKeys[i], n + 1]);
  return p;
}

/* ------------------------------------------------------------------ combat */

function attackers(q: Of<"DECLARE_ATTACKERS">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Attack");
  const list = q.payload.attackers, keys = list.map(([id]) => objectKey(id));
  const goals = [...new Map(list.flatMap(([, ts]) => ts.map((t) => [targetKey(t), t] as const))).keys()];
  const names = p.names([...keys, ...goals]);
  /** Index of the attacked player or permanent for each creature, or -1 to hold back. */
  const at: number[] = list.map(() => -1);
  let aim: string | null = goals.length === 1 ? goals[0] : null, last = -1;
  const best = (i: number) => {
    const wanted = list[i][1].findIndex((t) => targetKey(t) === aim);
    return wanted >= 0 ? wanted : list[i][1].length ? 0 : -1;
  };
  const toggle = (i: number) => {
    at[i] = at[i] >= 0 ? -1 : best(i);
    last = at[i] >= 0 ? i : -1;
    ctx.sound.sfx(at[i] >= 0 ? "attack.declare" : "ui.toggle", { gain: 0.7 });
    p.say(names.get(keys[i]) + (at[i] >= 0 ? " attacks " + names.get(targetKey(list[i][1][at[i]])) : " holds back"));
    p.changed();
  };
  if (goals.length > 1) p.note("Choose a creature, then whom it attacks.");
  else if (list.length) p.note("Choose creatures on the table or in the list.");
  else p.note("None of your creatures can attack.");
  const box = p.list("Attackers");
  const rows = list.map(([, ts], i) => {
    const row = p.row({ key: keys[i], label: names.get(keys[i])!, press: () => toggle(i) });
    const chips = ts.length > 1 ? attrs(el("div", "chips"), { role: "group", "aria-label": "Whom " + names.get(keys[i]) + " attacks" }) : null;
    const buttons = chips ? ts.map((t, k) => {
      const b = button("chip", () => { at[i] = at[i] === k ? -1 : k; aim = targetKey(t); last = i; p.changed(); }, names.get(targetKey(t)));
      chips.append(b);
      return b;
    }) : [];
    box.append(el("div", "pair", row, chips));
    return { row, buttons };
  });
  p.watch(() => rows.forEach(({ row, buttons }, i) => {
    p.mark(row, at[i] >= 0 ? 1 : 0, false);
    buttons.forEach((b, k) => b.setAttribute("aria-pressed", String(at[i] === k)));
  }));
  if (list.length > 1) {
    const all = p.extra("All attack", () => { list.forEach((_, i) => { if (at[i] < 0) at[i] = best(i); }); ctx.sound.sfx("attack.declare"); p.changed(); });
    const none = p.extra("Hold back", () => { at.fill(-1); last = -1; p.changed(); });
    p.watch(() => { all.disabled = at.every((a) => a >= 0); none.disabled = at.every((a) => a < 0); });
  }
  if (list.length) p.foldable(Math.max(6, list.length));
  const answer = (): Answer => ({ submitAttackers: { attacks: list.flatMap(([id, ts], i): [Integer, Target][] => (at[i] >= 0 ? [[id, ts[at[i]]]] : [])) } });
  p.check(answer, "This attack breaks a rule. Another creature may have to attack.");
  p.main(() => {
    const n = at.filter((a) => a >= 0).length;
    return n ? { text: "Attack with " + n, hint: goals.length === 1 ? names.get(goals[0]) : undefined, ready: true } : { text: "No attack", hint: "Skip combat", ready: true };
  }, () => p.send(answer()));
  p.onPick = (key) => {
    const i = keys.indexOf(key);
    if (i >= 0 && list[i][1].length) { toggle(i); return true; }
    if (!goals.includes(key)) return false;
    aim = key;
    if (last >= 0) {
      const k = list[last][1].findIndex((t) => targetKey(t) === key);
      if (k >= 0) at[last] = k;
    }
    p.changed();
    return true;
  };
  p.readHalos = () => [
    ...(goals.length > 1 ? goals.map((g): [string, Halo] => [g, g === aim ? "selected" : "target"]) : []),
    ...keys.flatMap((k, i): [string, Halo][] => (list[i][1].length ? [[k, at[i] >= 0 ? "attacking" : "playable"]] : [])),
  ];
  p.readLinks = () => list.flatMap(([, ts], i): Link[] => (at[i] >= 0 ? [{ from: keys[i], to: targetKey(ts[at[i]]), style: "attack" }] : []));
  return p;
}

function blockers(q: Of<"DECLARE_BLOCKERS">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Block");
  const list = q.payload.blockers, keys = list.map(([id]) => objectKey(id));
  const foes = [...new Map(list.flatMap(([, ids]) => ids.map((id) => [objectKey(id), id] as const))).keys()];
  const names = p.names([...keys, ...foes]);
  let chosen: Integer[][] = list.map(() => []), held: string | null = null;
  const history: Integer[][][] = [];
  const edit = (next: Integer[][]) => {
    history.push(chosen);
    if (history.length > 80) history.shift();
    chosen = next;
    held = null;
    p.changed();
  };
  const pair = (i: number, foe: Integer) => {
    const now = chosen[i], cap = list[i][2], next = chosen.slice();
    if (now.includes(foe)) next[i] = now.filter((x) => x !== foe);
    else if (BigInt(cap) === 1n) next[i] = [foe];
    else if (now.length < cap) next[i] = [...now, foe];
    else return p.fail(names.get(keys[i]) + " cannot block another creature.");
    ctx.sound.sfx(next[i].length > now.length || next[i].includes(foe) ? "block" : "ui.toggle", { gain: 0.7 });
    edit(next);
  };
  const hint = p.note("");
  p.watch(() => {
    hint.textContent = !list.length ? "None of your creatures can block."
      : held ? names.get(held) + (keys.includes(held) ? " blocks which attacker?" : " is blocked by which creature?")
      : "Choose a blocker and an attacker, in either order.";
  });
  const box = p.list("Blockers");
  const rows = list.map(([, ids, cap], i) => {
    const face = ctx.face(keys[i]);
    const chips = ids.map((foe) => {
      const b = button("chip", () => pair(i, foe), names.get(objectKey(foe)));
      b.setAttribute("aria-label", "Block " + names.get(objectKey(foe)) + " with " + names.get(keys[i]));
      return { b, foe };
    });
    box.append(el("div", "pair", el("div", "who", face && el("span", "thumb", picture(ctx.portrait, face, 90)),
      el("span", "text", el("b", "", names.get(keys[i])), BigInt(cap) > 1n && el("small", "", "Up to " + cap))),
      attrs(el("div", "chips", ...chips.map((c) => c.b)), { role: "group", "aria-label": names.get(keys[i])! + " blocks" })));
    return chips;
  });
  p.watch(() => rows.forEach((chips, i) => chips.forEach(({ b, foe }) => {
    const on = chosen[i].includes(foe);
    b.setAttribute("aria-pressed", String(on));
    b.disabled = !on && BigInt(list[i][2]) !== 1n && chosen[i].length >= list[i][2];
  })));
  if (list.length) {
    const undo = p.extra("Undo", () => { const back = history.pop(); if (back) { chosen = back; held = null; p.changed(); } });
    const clear = p.extra("Clear", () => edit(list.map(() => [])));
    p.watch(() => { undo.disabled = !history.length; clear.disabled = !chosen.some((c) => c.length); });
    p.foldable(Math.max(6, list.length));
  }
  const answer = (): Answer => ({ submitBlockers: { blocks: list.flatMap(([id], i): [Integer, Integer[]][] => (chosen[i].length ? [[id, chosen[i]]] : [])) } });
  p.check(answer, "These blocks break a rule. Some attackers need two blockers.");
  p.main(() => {
    const n = chosen.filter((c) => c.length).length;
    return n ? { text: "Block with " + n, ready: true } : { text: "No blocks", hint: "Take the damage", ready: true };
  }, () => p.send(answer()));
  const can = (a: string, b: string) => {
    const i = keys.indexOf(a), foe = i < 0 ? undefined : list[i][1].find((id) => objectKey(id) === b);
    return foe === undefined ? null : { i, foe };
  };
  p.onPick = (key) => {
    if (held === key) { held = null; p.changed(); return true; }
    const match = held && (can(held, key) ?? can(key, held));
    if (match) { pair(match.i, match.foe); return true; }
    if (!keys.includes(key) && !foes.includes(key)) return false;
    held = key;
    ctx.sound.sfx("card.lift", { gain: 0.6 });
    p.changed();
    return true;
  };
  p.readHalos = () => {
    const map = new Map<string, Halo>();
    keys.forEach((k, i) => { if (chosen[i].length) map.set(k, "blocking"); else if (list[i][1].length) map.set(k, "playable"); });
    for (const f of foes) map.set(f, "danger");
    if (held) {
      for (const k of [...keys, ...foes]) if (can(held, k) ?? can(k, held)) map.set(k, "target");
      map.set(held, "selected");
    }
    return map;
  };
  p.readBadges = () => {
    const out: [string, number][] = [];
    foes.filter((f) => chosen.some((c) => c.some((id) => objectKey(id) === f))).forEach((f, n) => {
      out.push([f, n + 1]);
      keys.forEach((k, i) => { if (chosen[i].some((id) => objectKey(id) === f)) out.push([k, n + 1]); });
    });
    return out;
  };
  p.readLinks = () => keys.flatMap((from, i) => chosen[i].map((id): Link => ({ from, to: objectKey(id), style: "block" })));
  return p;
}

/* ---------------------------------------------------------------- ordering */

function mover(p: Panel, label: string, name: "left" | "right" | "up" | "down", run: () => void) {
  const b = button("lx-round small", run, icon(name));
  b.setAttribute("aria-label", label);
  return b;
}

function triggers(q: Of<"ORDER_SIMULTANEOUS_TRIGGERS">, ctx: Context) {
  const p = new Panel(q, ctx, "wide", "Order your triggers");
  p.note("Top resolves first. Drag a row or use the arrows.");
  const box = p.list("Triggers", "order");
  const infos = q.payload.triggers.map((label): TriggerInfo => ctx.trigger(label) ?? { name: label, text: "", face: null, about: [] });
  // The engine puts the first of its order on the stack first, so its last one resolves first.
  // The rows show the resolving order, which is the other way round.
  const items = infos.map((_, i) => i).reverse();
  const nodes = infos.map(({ name, text, face, about }, i) => {
    const differs = about.map((n) => "for " + n).join(", ");
    const full = [name, text, differs].filter(Boolean).join(": ");
    const first = el("span", "tag", "Resolves first");
    const up = mover(p, "Move up: " + full, "up", () => sort.step(i, -1)), down = mover(p, "Move down: " + full, "down", () => sort.step(i, 1));
    const n = attrs(el("div", "lx-trigger lx-glass", el("i", "place"), face && el("span", "thumb", picture(ctx.portrait, face, 90)),
      el("span", "text", el("b", "", rich(name, ctx.manaGlyph, 16), differs && el("em", "", " " + differs)), text && el("small", "", rich(text, ctx.manaGlyph, 14))),
      first, up, down), { tabindex: 0, role: "group", "aria-label": full });
    return { n, up, down, first };
  });
  const lanes = [{ box, items }];
  const sort = sortable(lanes, (i) => nodes[i].n, true, () => { ctx.sound.sfx("ui.toggle"); p.changed(); });
  p.watch(() => items.forEach((id, at) => {
    const { n, up, down, first } = nodes[id];
    n.querySelector(".place")!.textContent = String(at + 1);
    first.hidden = at > 0;
    up.disabled = at === 0;
    down.disabled = at === items.length - 1;
  }));
  p.main(() => ({ text: "Confirm order", ready: true }), () => p.send({ orderTriggers: { order: [...items].reverse() } }));
  return p;
}

function orderCards(q: Of<"ORDER_CARDS">, ctx: Context) {
  const { cards, destinations } = q.payload;
  const p = new Panel(q, ctx, "wide", destinations.length > 1 ? "Place these cards" : "Arrange these cards");
  origin(p);
  const about = { Top: ["Top of the library", "The first card is drawn first"], Bottom: ["Bottom of the library", "In this order"], Graveyard: ["Graveyard", ""] };
  const keys = new Map(cards.map((id) => [id, objectKey(id)])), names = p.names([...keys.values()]);
  const lanes = destinations.map((d, i) => {
    const box = attrs(el("div", "lane-cards"), { role: "group", "aria-label": about[d][0] });
    box.style.setProperty("--n", String(cards.length));
    p.body.append(el("div", "lane", el("h3", "", about[d][0]), about[d][1] ? el("small", "", about[d][1]) : null, box));
    return { box, items: i ? [] : [...cards] };
  });
  const short = { Top: "Top", Bottom: "Bottom", Graveyard: "Graveyard" };
  const nodes = new Map(cards.map((id) => {
    const name = names.get(keys.get(id)!)!;
    const left = mover(p, "Move earlier: " + name, "left", () => sort.step(id, -1)), right = mover(p, "Move later: " + name, "right", () => sort.step(id, 1));
    const go = destinations.map((d, i) => {
      const b = button("chip", () => sort.move(id, i, lanes[i].items.length), short[d]);
      b.setAttribute("aria-label", "Put " + name + " in: " + about[d][0]);
      return b;
    });
    const n = attrs(el("div", "lx-place", picture(ctx.portrait, ctx.face(keys.get(id)!), 200), el("i", "mark"),
      el("div", "tools", left, right, ...(destinations.length > 1 ? go : []))), { tabindex: 0, role: "group", "aria-label": name });
    return [id, { n, left, right, go }];
  }));
  const sort = sortable(lanes, (id) => nodes.get(id)!.n, false, () => { ctx.sound.sfx("card.lift", { gain: 0.6 }); p.changed(); });
  p.watch(() => lanes.forEach(({ items }, lane) => items.forEach((id, at) => {
    const { n, left, right, go } = nodes.get(id)!;
    n.querySelector(".mark")!.textContent = String(at + 1);
    left.disabled = at === 0;
    right.disabled = at === items.length - 1;
    go.forEach((b, i) => { b.hidden = i === lane; });
  })));
  const lane = (d: "Top" | "Bottom" | "Graveyard") => [...(lanes[destinations.indexOf(d)]?.items ?? [])];
  p.main(() => ({ text: "Confirm", hint: destinations.length > 1 ? destinations.map((d) => lane(d).length + " " + short[d].toLowerCase()).join(" · ") : "", ready: destinations.length > 0 }),
    () => p.send({ submitOrdering: { top: lane("Top"), bottom: lane("Bottom"), graveyard: lane("Graveyard") } }));
  return p;
}

/* ----------------------------------------------------------- short answers */

function optional(q: Of<"CHOOSE_OPTIONAL_TRIGGER">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Use this ability?");
  const { description } = q.payload, info = ctx.trigger(description), said = info ? "" : named(description, ctx);
  // A short description is the deed itself, such as "Pay 2 life".
  const deed = said.length > 0 && said.length <= 28 && !/[.?!]$/.test(said) ? said : "";
  origin(p, !info && (!said || !!deed));
  if (deed) p.title.textContent = deed + "?";
  else if (/701\.44a/.test(q.reason.cr ?? "")) {
    p.title.textContent = "Put the revealed card into the graveyard?";
    p.note("Otherwise it stays on top of the library.", "prose");
  } else if (info || said) p.note(info ? [info.name, info.text, ...info.about.map((n) => "for " + n)].filter(Boolean).join(": ") : said, "prose");
  const menu = q.options?.enumerated, yes = !Array.isArray(menu) || menu.includes("yes");
  if (yes) p.extra(deed ? "Don’t" : "No", () => p.send("no"), "back");
  p.main(() => ({ text: yes ? deed || "Yes" : "No", hint: yes ? "" : "It cannot be used now", ready: true }), () => p.send(yes ? "yes" : "no"));
  return p;
}

function replacement(q: Of<"CHOOSE_REPLACEMENT_EFFECT">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Which applies first?");
  origin(p);
  const { event, effects } = q.payload;
  p.note(/^[A-Z_]+$/.test(event) ? happening(event) : named(event, ctx), "prose");
  const box = p.list("Effects"), infos = effects.map((label) => ctx.effect(label));
  infos.forEach(({ name, text }, index) => {
    const twins = infos.filter((o) => o.name === name && o.text === text).length;
    const title = twins > 1 ? name + " · " + (index + 1) : name;
    box.append(p.row({
      label: title, node: rich(title, ctx.manaGlyph, 15), sub: text && rich(text, ctx.manaGlyph, 13), icon: icon("spell"), instant: true,
      press: () => p.send({ selectReplacement: { index } }),
    }));
  });
  p.noMain();
  return p;
}

function choosePlayer(q: Of<"CHOOSE_PLAYER">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Choose a player");
  origin(p);
  const ids = q.payload.players, keys = ids.map(playerKey), names = p.names(keys), box = p.list("Players");
  const go = (i: number) => p.send({ submitPlayer: { player: ids[i] } });
  keys.forEach((key, i) => box.append(p.row({ key, label: names.get(key)!, face: null, icon: icon("person"), instant: true, press: () => go(i) })));
  p.noMain();
  p.onPick = (key) => { const i = keys.indexOf(key); if (i >= 0) go(i); return i >= 0; };
  p.readHalos = () => keys.map((k): [string, Halo] => [k, "target"]);
  return p;
}

const COLOR_SYMBOL: Record<string, string> = { WHITE: "W", BLUE: "U", BLACK: "B", RED: "R", GREEN: "G", COLORLESS: "C", W: "W", U: "U", B: "B", R: "R", G: "G", C: "C" };
/** A kind that the engine only numbers. */
const NAMELESS = /^[A-Z][a-z]+\d{3}$/;
function value(q: Of<"CHOOSE_OPTION_OR_VALUE">, ctx: Context) {
  const { optionType, allowed } = q.payload, number = /^(number|value)$/i.test(optionType);
  const p = new Panel(q, ctx, "dock", number ? "Choose a number" : "Choose " + (/^[aeiou]/i.test(optionType) ? "an " : "a ") + words(optionType).toLowerCase());
  origin(p);
  if (!allowed) {
    let v: bigint | null = BigInt(q.min);
    const s = stepper("Value", q.min, q.max, q.min, (n) => { v = n; p.changed(); });
    p.note("From " + q.min + " to " + q.max);
    p.body.append(el("div", "xrow", s.element));
    p.main(() => ({ text: v === null ? "Enter a value" : "Choose " + v, ready: v !== null }), () => p.send({ submitChoiceValue: { value: { number: v! } } }));
    return p;
  }
  const colors = allowed.length > 0 && allowed.every((t) => COLOR_SYMBOL[t.toUpperCase()]);
  const box = p.list(words(optionType), colors ? "swatches" : "list");
  // No loaded card has a kind without a word of its own. It stays out of the list.
  const named = allowed.filter((text) => ctx.kinds?.[text] || !NAMELESS.test(text)), offered = named.length ? named : allowed;
  const spoken = (text: string) => ctx.kinds?.[text] ?? text;
  const rows = offered.map((text) => {
    const run = () => p.send({ submitChoiceValue: { value: { text } } });
    const listed = cardOption(text), face = listed && ctx.card?.(listed.id);
    const node = face ? p.row({ label: listed.name, sub: listed.about, face, instant: true, press: run }) : colors ? button("lx-swatch", run, ctx.manaGlyph(COLOR_SYMBOL[text.toUpperCase()], 40), el("span", "", words(text)))
      : p.row({ label: spoken(text), node: /^[A-Z_]+$/.test(text) ? words(text) : spoken(text), instant: true, icon: icon("diamond"), press: run });
    return node;
  });
  // Words of the cards stand where the alphabet puts them.
  const order = offered.map((text, i) => ({ text: spoken(text), node: rows[i] }));
  if (order.some(({ text }, i) => text !== offered[i])) order.sort((a, b) => a.text.localeCompare(b.text, "en"));
  box.append(...order.map((o) => o.node));
  if (rows.length > 8) {
    const input = attrs(el("input"), { type: "search", placeholder: "Search " + rows.length + " options", "aria-label": "Search options" });
    input.oninput = () => order.forEach(({ text, node }) => { node.hidden = !text.toLowerCase().includes(input.value.trim().toLowerCase()); });
    box.before(el("label", "lx-input", icon("search"), input));
  }
  p.noMain();
  return p;
}

function cardName(q: Of<"CHOOSE_CARD_NAME">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Name a card");
  origin(p);
  const input = attrs(el("input"), { type: "text", placeholder: "Search, or type any name", "aria-label": "Card name", autocomplete: "off", spellcheck: "false" });
  input.oninput = () => { sift(); p.changed(); };
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); p.confirm(); } });
  p.body.append(el("label", "lx-input", icon("search"), input));
  const all = [...new Set(ctx.cardNames())].sort((a, b) => a.localeCompare(b)), box = p.list("Matching cards");
  const SHOWN = 40;
  /** Names that begin with the text come first. A name outside the list stays allowed. */
  function sift() {
    const want = input.value.trim().toLowerCase();
    const fits = want ? all.filter((n) => n.toLowerCase().includes(want)) : all;
    fits.sort((a, b) => Number(b.toLowerCase().startsWith(want)) - Number(a.toLowerCase().startsWith(want)));
    box.replaceChildren(...fits.slice(0, SHOWN).map((label) => p.row({
      label, icon: icon("library"), instant: true, press: () => { input.value = label; sift(); p.changed(); input.focus(); },
    })));
    if (fits.length > SHOWN) box.append(el("p", "lx-hint", "And " + (fits.length - SHOWN) + " more. Type more letters."));
    else if (!fits.length) box.append(el("p", "lx-hint", "No loaded card has this name. You can still name it."));
  }
  sift();
  p.main(() => ({ text: "Name it", hint: input.value.trim() || "Type a name first", ready: input.value.trim() !== "" }), () => p.send({ submitCardName: { name: input.value.trim() } }));
  return p;
}

function shortcut(q: Of<"SHORTCUT_RESPONSE">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Shortcut proposed");
  p.note(q.payload.until === "END_OF_TURN" ? "Everyone passes until the end of the turn. Accept, or stop at a step to do something else there."
    : "Accept the whole sequence, or stop at a step to act there.");
  const menu = q.options?.enumerated, allowed = new Set<bigint>();
  if (Array.isArray(menu)) for (const entry of menu) if (record(entry) && integer(entry.number)) allowed.add(BigInt(entry.number));
  const box = p.list("Steps");
  // CR 733.2b. Positions refer to the original sequence, so a filtered list keeps its numbers.
  q.payload.sequence.forEach((text, at) => {
    if (menu !== undefined && !allowed.has(count(at))) return;
    // A step reads "player:choice" in the engine's own words.
    const m = /^\D*(\d+)\D*:(.+)$/.exec(text);
    const label = m ? ctx.label("PLAYER_" + m[1]) + ": " + named(/^\w+$/.test(m[2]) ? words(m[2]) : m[2], ctx) : named(text, ctx);
    box.append(p.row({ label: "Stop at " + label, sub: "Step " + (at + 1), icon: icon("flag"), instant: true, press: () => p.send({ shorten: { at_index: at } }) }));
  });
  p.foldable(box.children.length);
  p.main(() => ({ text: "Accept", hint: q.payload.until === "END_OF_TURN" ? "Until the end of the turn" : plural(q.payload.sequence.length, "step"), ready: true }), () => p.send("accept"));
  return p;
}

/* ------------------------------------------------------- choosing objects */

/** CR 702.194a. A malformed requirement must not turn into an ordinary choice by count. */
function powerRule(validator: unknown, candidates: Integer[]) {
  if (!record(validator) || !record(validator.rule) || !("totalPower" in validator.rule)) return undefined;
  const rule = validator.rule.totalPower;
  if (!record(rule) || !integer(rule.minimum) || !Array.isArray(rule.powers) || rule.powers.length !== candidates.length) return null;
  const powers = new Map<bigint, bigint>();
  for (const [i, id] of candidates.entries()) {
    const pair: unknown = rule.powers[i];
    if (!Array.isArray(pair) || pair.length !== 2 || !integer(pair[0]) || !integer(pair[1]) || BigInt(pair[0]) !== BigInt(id)
      || (i > 0 && candidates[i - 1] >= id)) return null;
    powers.set(BigInt(id), BigInt(pair[1]));
  }
  const power = (id: Integer) => powers.get(BigInt(id))!;
  return { minimum: BigInt(rule.minimum), power, total: (ids: Integer[]) => ids.reduce<bigint>((sum, id) => sum + power(id), 0n) };
}

function select(q: Of<"SELECT_OBJECTS_FROM_ZONE">, ctx: Context) {
  const { candidates } = q.payload;
  const onTable = candidates.length > 0 && candidates.every((id) => ctx.onTable?.(objectKey(id)));
  const rule = powerRule(q.options?.validator, candidates), noun = onTable ? "permanent" : "card";
  const p = new Panel(q, ctx, onTable ? "dock" : "wide", range(q.min, q.max, noun));
  origin(p);
  if (rule === null) {
    p.fail("Invalid power requirements.");
    p.noMain();
    return p;
  }
  if (rule) {
    p.title.textContent = "Choose creatures";
    p.note("Their total power must be at least " + rule.minimum + ".");
  }
  const cr = ctx.step === "CLEANUP" && ctx.mine ? "514.1" : q.reason.cr ?? "", searching = /701\.23a/.test(cr);
  const why = rule ? null : purpose(cr, range(q.min, q.max, noun), onTable ? "" : ctx.about?.text ?? "", candidates.length === 1);
  if (why) p.title.textContent = why.title;
  if (why?.note) p.note(why.note);
  // Copies of one card in a library are the same choice, so only as many are shown as can be taken.
  const copies = new Map<string, Integer[]>();
  for (const id of candidates) {
    const key = searching ? ctx.face(objectKey(id))?.id ?? objectKey(id) : objectKey(id);
    copies.set(key, [...copies.get(key) ?? [], id]);
  }
  const alike = new Map([...copies.values()].flatMap((ids) => ids.map((id) => [id, ids.length] as const)));
  const offered = [...copies.values()].flatMap((ids) => ids.slice(0, Math.max(1, Number(q.max))));
  if (searching) offered.sort((a, b) => ctx.label(objectKey(a)).localeCompare(ctx.label(objectKey(b))));
  const sel = new Selection(offered, q.min, q.max);
  if (candidates.length) objectList(p, sel, "Cards", rule ? (id) => "Power " + rule.power(id) : searching ? (id) => (alike.get(id)! > 1 ? alike.get(id) + " copies" : "") : undefined);
  else p.note("There is nothing to choose from.");
  if (ctx.beside?.length && !onTable) {
    p.body.append(el("h3", "", "You also see"));
    const names = p.names(ctx.beside), box = attrs(p.list("You also see", "cards beside"), { role: "list" });
    box.style.setProperty("--n", String(Math.max(ctx.beside.length, 6)));
    for (const key of ctx.beside)
      box.append(attrs(el("div", "lx-pickcard plain", picture(ctx.portrait, ctx.face(key), 170)), { role: "listitem", "aria-label": names.get(key)! }));
  }
  if (onTable) p.foldable(candidates.length);
  const answer = (): Answer => ({ submitObjectSelection: { objects: sel.values } });
  p.main(() => {
    const hint = rule ? "Total power " + rule.total(sel.values) + " of " + rule.minimum : BigInt(q.max) > 1n ? sel.chosen.length + " of " + q.max : "";
    if (!sel.complete) return { text: BigInt(q.min) === 1n && BigInt(q.max) === 1n ? "Choose a card" : "Choose " + sel.missing + " more", hint, ready: false };
    return { text: sel.chosen.length ? "Confirm" : "Choose none", hint, ready: true };
  }, () => {
    if (!rule) return p.send(answer());
    // The engine decides. The displayed total alone never authorizes the choice.
    const draft = answer();
    const refuse = (why = "") => p.fail(why || "Total power must be at least " + rule.minimum + ".");
    ctx.legal(draft).then((v) => (v.legal ? p.send(draft) : refuse(v.failures.length || v.redacted ? verdictText(v) : "")), () => refuse());
  });
  return p;
}

function untap(q: Of<"CHOOSE_UNTAP_SET">, ctx: Context) {
  const p = new Panel(q, ctx, "dock", "Choose what untaps");
  origin(p);
  const sel = new Selection(q.payload.permanents, q.min, q.max);
  if (sel.items.length <= q.max) sel.items.forEach((_, i) => sel.chosen.push(i));
  p.note(range(q.min, q.max) + ".");
  objectList(p, sel, "Permanents");
  p.foldable(sel.items.length);
  p.main(() => ({ text: sel.chosen.length ? "Untap " + sel.chosen.length : "Untap nothing", ready: sel.complete }), () => p.send({ submitSet: { objects: sel.values } }));
  return p;
}

function mulligan(q: Of<"MULLIGAN_DECISION">, ctx: Context) {
  const { hand, toBottom, mulligansTaken } = q.payload, down = toBottom > 0;
  const p = new Panel(q, ctx, "wide", "Your opening hand");
  p.note(down ? "Choose " + plural(toBottom, "card") + " to put on the bottom of your library, in order."
    : ctx.canMulligan ? "Keep these cards, or shuffle them away and draw again." : "These are your cards.");
  if (mulligansTaken > 0) p.note(plural(mulligansTaken, "mulligan") + " taken");
  const sel = new Selection(hand, toBottom, toBottom);
  if (down) objectList(p, sel, "Your hand", undefined, true);
  else {
    // Nothing to choose here, so the cards are pictures and not buttons.
    const names = p.names(hand.map(objectKey)), box = attrs(p.list("Your hand", "cards"), { role: "list" });
    box.style.setProperty("--n", String(hand.length));
    hand.forEach((id, i) => {
      const n = attrs(el("div", "lx-pickcard plain", picture(ctx.portrait, ctx.face(objectKey(id)), 230)), { role: "listitem", "aria-label": names.get(objectKey(id))! });
      n.style.setProperty("--i", String(i));
      box.append(n);
    });
  }
  if (ctx.canMulligan) p.extra("Mulligan", () => { ctx.sound.sfx("card.shuffle"); p.send("takeMulligan"); });
  p.main(() => ({ text: sel.complete ? "Keep hand" : "Choose " + sel.missing + " more", hint: down ? toBottom + " to the bottom" : plural(hand.length, "card"), ready: sel.complete }),
    () => p.send({ keepHand: { bottom: sel.values } }));
  return p;
}

function pregame(q: Of<"PREGAME_ACTION">, ctx: Context) {
  const p = new Panel(q, ctx, "wide", "Before the first turn");
  p.note(range(q.min, q.max, "card") + " to begin with, or continue without.");
  const sel = new Selection(q.payload.eligible, q.min, q.max);
  objectList(p, sel, "Eligible cards", undefined, BigInt(q.max) > 1n);
  p.main(() => ({ text: sel.chosen.length ? "Reveal " + sel.chosen.length : "Continue", ready: sel.complete }), () => p.send({ submitPregame: { objects: sel.values } }));
  return p;
}
