// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type {
  Answer,
  Integer,
  PendingChoice,
  Target,
  View,
} from "@fineprint/wasm";
import { button, el, field, name, player, seat, select, title, visible } from "./ui";

type Decision = (answer: Answer, autoTap?: boolean) => void;

// The rail and the table share buttons. Keep identifiers in their wire
// representation so duplicate names and large object IDs stay distinct.
function bindAction(control: HTMLButtonElement, answer: Answer) {
  if (answer === "passPriority") control.dataset.direct = "pass";
  if (typeof answer === "string") return;
  if ("playLand" in answer) bindObject(control, "play", answer.playLand.object);
  if ("initiateCast" in answer) bindObject(control, "cast", answer.initiateCast.object);
  if ("activate" in answer) {
    bindObject(control, "activate", answer.activate.object);
    control.title = "Activate this ability from the table or here.";
  }
  if ("specialAction" in answer) bindObject(control, "special", answer.specialAction.object);
}

function bindObject(
  control: HTMLButtonElement,
  action: "play" | "cast" | "activate" | "special" | "mana",
  id: Integer,
) {
  control.dataset.direct = action;
  control.dataset.object = "OBJ_" + id;
}

/** Expand simple mana symbols for display and preserve unfamiliar costs as written. */
export function manaLabel(cost: string) {
  const colors: Record<string, string> = {
    W: "white", U: "blue", B: "black", R: "red", G: "green", C: "colorless",
  };
  return cost.replace(/\{([WUBRGC]|[0-9]+)\}/g, (_, value: string, index: number) =>
    (cost[index - 1] === "}" ? " + " : "") +
    (colors[value] ? "1 " + colors[value] : value + " generic"),
  );
}

function numeric(min: Integer, max: Integer) {
  const input = el("input");
  // Use decimal text so large u64 values never round through Number.
  input.inputMode = "numeric";
  input.pattern = "-?[0-9]+";
  input.required = true;
  input.value = String(min);
  const read = () => {
    const n = BigInt(input.value);
    if (n < min || n > max)
      throw new Error("Choose a value between " + min + " and " + max + ".");
    return n;
  };
  return { input, read };
}

// Selection order matters for mulligans, target lists and some mana activations.
function subset<T>(
  form: HTMLElement,
  items: T[],
  describe: (value: T, i: number) => string,
  minimum: Integer,
  maximum: Integer,
  summary?: (items: T[]) => string,
  bind?: (control: HTMLButtonElement, value: T) => void,
  resetLabel?: string,
  selected: number[] = [],
) {
  const keys = [...selected];
  const list = el("div", "selection");
  const count = el("small");
  count.setAttribute("aria-live", "polite");
  const reset = resetLabel && button(resetLabel, () => {
    keys.length = 0;
    show();
  }, "quiet");
  const show = () => {
    if (reset) reset.disabled = !keys.length;
    count.textContent =
      keys.length +
      " selected · choose " +
      minimum +
      (minimum === maximum ? "" : "–" + maximum) +
      (summary ? " · " + summary(keys.map((i) => items[i])) : "");
    for (let i = 0; i < list.children.length; i++) {
      const index = keys.indexOf(i);
      list.children[i].setAttribute("aria-pressed", String(index !== -1));
      list.children[i].setAttribute(
        "data-order",
        index === -1 ? "" : String(index + 1),
      );
    }
  };
  items.forEach((item, i) => {
    const control = button(
      describe(item, i),
      () => {
        const index = keys.indexOf(i);
        if (index !== -1) keys.splice(index, 1);
        else if ((maximum === 1 || maximum === 1n) && keys.length) keys[0] = i;
        else if (keys.length < maximum) keys.push(i);
        show();
      },
      "option",
    );
    bind?.(control, item);
    list.append(control);
  });
  if (items.length) {
    form.append(list, count);
    if (reset) form.append(reset);
  }
  show();
  return () => {
    if (keys.length < minimum)
      throw new Error("Choose at least " + minimum + ".");
    return keys.map((i) => items[i]);
  };
}

function ordered<T>(
  form: HTMLElement,
  items: T[],
  describe: (value: T) => string,
  extra: (value: T) => HTMLElement = () => el("span"),
) {
  const rows = items.map((item) => ({ item, input: extra(item) }));
  const list = el("div", "ordering");
  function show() {
    list.replaceChildren();
    rows.forEach((row, i) => {
      const move = (to: number) => {
        rows.splice(i, 1);
        rows.splice(to, 0, row);
        show();
      };
      const up = button("↑", () => move(i - 1));
      const down = button("↓", () => move(i + 1));
      up.setAttribute("aria-label", "Move up");
      down.setAttribute("aria-label", "Move down");
      up.disabled = i === 0;
      down.disabled = i === rows.length - 1;
      list.append(
        el(
          "div",
          "ordered",
          el("span", "", describe(row.item)),
          row.input,
          up,
          down,
        ),
      );
    });
  }
  show();
  form.append(list);
  return () => rows.map((row) => row.item);
}

function label(answer: Answer, object: (id: Integer) => string) {
  if (typeof answer === "string") return title(answer);
  if ("playLand" in answer)
    return (
      "Play " +
      object(answer.playLand.object) +
      face(answer.playLand.face_index)
    );
  if ("initiateCast" in answer) {
    const cast = answer.initiateCast;
    return (
      "Cast " +
      object(cast.object) +
      face(cast.face_index) +
      " · " +
      title(cast.cast_mode)
    );
  }
  if ("activate" in answer)
    return (
      "Activate " +
      object(answer.activate.object) +
      " · " +
      answer.activate.ability_id
    );
  if ("specialAction" in answer)
    return (
      title(answer.specialAction.kind) +
      " · " +
      object(answer.specialAction.object)
    );
  return title(Object.keys(answer)[0]);
}

const face = (index: number) => (index ? " · Face " + (index + 1) : "");

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function integer(value: unknown): value is Integer {
  return typeof value === "bigint" || Number.isSafeInteger(value);
}

// CR 702.194a. A malformed contract must not turn into an ordinary
// count-only choice. Widen powers before adding signed values.
function powerRequirement(validator: unknown, candidates: Integer[]) {
  if (!record(validator) || !record(validator.rule) ||
      !("totalPower" in validator.rule)) return undefined;
  const rule = validator.rule.totalPower;
  if (!record(rule) || !integer(rule.minimum) || !Array.isArray(rule.powers)
      || rule.powers.length !== candidates.length) return null;
  const powers = new Map<bigint, bigint>();
  for (const [i, id] of candidates.entries()) {
    const pair: unknown = rule.powers[i];
    if (!Array.isArray(pair) || pair.length !== 2 ||
        !integer(pair[0]) || !integer(pair[1]) || BigInt(pair[0]) !== BigInt(id) ||
        (i > 0 && candidates[i - 1] >= id)) return null;
    powers.set(BigInt(id), BigInt(pair[1]));
  }
  const power = (id: Integer) => powers.get(BigInt(id))!;
  return {
    minimum: BigInt(rule.minimum),
    power,
    total: (ids: Integer[]) => ids.reduce<bigint>((sum, id) => sum + power(id), 0n),
  };
}

/** Render the chooser's rail. castName is the visible name from a local cast draft. */
export function decision(
  q: PendingChoice,
  view: View,
  send: Decision,
  labels?: Record<string, { name?: string }>,
  castName?: string,
  legal?: (answer: Answer) => boolean,
  canMulligan = false,
) {
  const cards = new Map(
    visible(view).map((c) => [
      c.objectId,
      (c.cardDefId && labels?.[c.cardDefId]?.name) || name(c),
    ]),
  );
  const object = (id: Integer) =>
    (cards.get("OBJ_" + id) || "Card") + " #" + id;
  const target = (item: Target) =>
    "object" in item ? object(item.object) : seat(item.player);
  const form = el("form", "decision");
  form.dataset.choice = q.choiceType;
  const note = (s: string) => form.append(el("p", "hint", s));
  const options = el("div", "actions");
  const error = el("p", "error");
  error.setAttribute("role", "alert");
  const action = (text: string, answer: Answer, cls = "") => {
    const control = button(text, () => {
      if (typeof answer !== "string" && "initiateCast" in answer &&
          control.dataset.autoTap === "true") send(answer, true);
      else send(answer);
    }, cls);
    bindAction(control, answer);
    if (answer === "passPriority") {
      control.setAttribute("aria-label", text);
      control.dataset.cue = view.zones.stack.length ? "Stack in play" : "Next";
    }
    options.append(control);
  };
  function confirm(text: string, read: () => Answer) {
    const ok = el("button", "primary", text);
    ok.type = "submit";
    options.prepend(ok);
    form.onsubmit = (e) => {
      e.preventDefault();
      try {
        send(read());
      } catch (err) {
        error.textContent = String(err);
      }
    };
  }
  const heading = el("h2", "", title(q.choiceType));
  form.append(
    el("div", "eyebrow", seat(q.chooser) + " · Your decision"),
    heading,
  );
  if (q.reason.cr?.startsWith("Subgame ")) note(q.reason.cr.split(" · ")[0]);
  if (castName) note(castName + (q.reason.source != null ? " #" + q.reason.source : ""));
  else if (q.reason.source != null) note(object(q.reason.source));
  switch (q.choiceType) {
    case "PRIORITY_ACTION": {
      heading.textContent = "Your priority";
      if (q.payload.canPass) action("Pass priority", "passPriority", "primary");
      for (const item of q.payload.actions) {
        if (item !== "passPriority" || !q.payload.canPass)
          action(label(item, object), item);
      }
      break;
    }
    case "MULLIGAN_DECISION": {
      heading.textContent = "Opening hand";
      const { hand, toBottom } = q.payload;
      if (toBottom > 0)
        note("Put " + toBottom + " on the bottom in selection order.");
      else note(canMulligan ? "Keep these cards or draw a new hand." : "Keep these cards.");
      const bottom =
        toBottom > 0
          ? subset(form, hand, object, toBottom, toBottom)
          : () => [];
      confirm("Keep hand", () => ({ keepHand: { bottom: bottom() } }));
      if (canMulligan) action("Take mulligan", "takeMulligan");
      break;
    }
    case "CHOOSE_MODES": {
      const { labels, repeatsAllowed, modeCosts } = q.payload;
      const mode = (i: number) =>
        labels[i] + (modeCosts[i] ? " · " + modeCosts[i] : "");
      const indices = labels.map((_, i) => i);
      if (repeatsAllowed) {
        const chosen: number[] = [];
        const tally = el("p", "hint");
        const show = () => {
          tally.textContent =
            chosen.map(mode).join(" → ") || "Choose in order.";
        };
        note("Choose " + q.min + "–" + q.max + ". Repeats allowed.");
        for (const i of indices)
          form.append(
            button(mode(i), () => {
              if (chosen.length < q.max) chosen.push(i);
              show();
            }),
          );
        form.append(
          tally,
          button("Undo last", () => {
            chosen.pop();
            show();
          }),
        );
        show();
        confirm("Choose modes", () => ({ selectModes: { modes: chosen } }));
      } else {
        const selected = subset(form, indices, mode, q.min, q.max);
        confirm("Choose modes", () => ({ selectModes: { modes: selected() } }));
      }
      break;
    }
    case "CHOOSE_COSTS_AND_X": {
      const p = q.payload;
      // Start from the engine's own answer: some casts need one of the alternative costs.
      const own = q.defaultOnTimeout;
      const start = typeof own === "object" && "configureCosts" in own ? own.configureCosts : null;
      const cost = select(["Regular cost", ...p.alternativeCosts], (start?.alternative ?? -1) + 1);
      if (p.alternativeCosts.length) form.append(field("Cost", cost));
      const additional = subset(
        form,
        p.additionalCosts.map((_, i) => i),
        (i) => p.additionalCosts[i],
        0,
        p.additionalCosts.length,
        undefined,
        undefined,
        undefined,
        start?.additional,
      );
      const x = p.xRange && numeric(...p.xRange);
      if (x && start && start.x !== null) x.input.value = String(start.x);
      if (x) form.append(field("X · " + p.xRange!.join("–"), x.input));
      const symbols = p.symbolSlots.map((choices, i) => {
        const s = select(choices, start?.symbol_options[i]);
        form.append(field("Symbol " + (i + 1), s));
        return s;
      });
      const helper = p.harmonizeCandidates.findIndex((id) => String(id) === String(start?.harmonize));
      const h = select(["None", ...p.harmonizeCandidates.map(object)], helper + 1);
      if (p.harmonizeCandidates.length) form.append(field("Harmonize", h));
      confirm("Confirm cost", () => ({
        configureCosts: {
          alternative: cost.selectedIndex ? cost.selectedIndex - 1 : null,
          additional: additional(),
          x: x?.read() ?? null,
          symbol_options: symbols.map((s) => s.selectedIndex),
          harmonize: p.harmonizeCandidates[h.selectedIndex - 1] ?? null,
        },
      }));
      break;
    }
    case "CHOOSE_TARGETS": {
      form.onclick = (event) => {
        if (event.target instanceof HTMLButtonElement && event.target.dataset.direct === "target")
          error.textContent = "";
      };
      note("Tap targets here or on the table, then confirm. Tap again to undo.");
      const slots = q.payload.slots.map((s, i) => {
        note("Target " + (i + 1));
        const items = q.payload.mayKeepIllegal
          ? [...s.legal, ...s.current]
          : s.legal;
        const choices = [...new Map(items.map((t) => [target(t), t])).values()];
        const groupHint = s.group === "DIFFERENT_MANA_VALUES" ? "Choose targets with different mana values." :
          s.group ? "Choose targets that match the spell's shared characteristic." :
          s.distinctGroups ? "Choose at most one target per opponent." : "Choose cards from one graveyard.";
        if (s.groups?.length && Number(s.max) > 1) note(groupHint);
        const values = new Map(s.total?.values.map(({ target: t, value }) => [target(t), BigInt(value)] as const));
        if (s.total) note("Maximum total " + s.total.metric.toLowerCase().replace("_", " ") + " " + s.total.max + ".");
        const label = (t: Target) => target(t) + (values.has(target(t)) ? " · " + values.get(target(t)) : "");
        const read = subset(form, choices, label, s.min, s.max, undefined, (control, t) => {
          control.dataset.direct = "target";
          control.dataset.slot = String(i);
          if ("object" in t) control.dataset.object = "OBJ_" + t.object;
          else control.dataset.player = player(t.player);
        });
        return () => {
          const picked = read();
          if (s.groups?.length) {
            const groups = s.groups.map((g) => new Set(g.map(target)));
            if (s.distinctGroups) {
              const ids = picked.map((t) => groups.findIndex((g) => g.has(target(t))));
              if (ids.includes(-1) || new Set(ids).size !== ids.length) throw new Error(groupHint);
            } else if (!groups.some((g) => picked.every((t) => g.has(target(t))))) throw new Error(groupHint);
          }
          if (s.total && picked.reduce((n, t) => n + (values.get(target(t)) ?? 0n), 0n) > BigInt(s.total.max))
            throw new Error("The selected targets exceed the total limit.");
          return picked;
        };
      });
      confirm("Confirm targets", () => ({
        selectTargets: { targets: slots.map((read) => read()) },
      }));
      break;
    }
    case "DIVIDE_VALUE": {
      note("Assign exactly " + q.payload.total + " in total.");
      const amounts = q.payload.recipients.map(([t, min]) => {
        const input = numeric(min, q.payload.total);
        form.append(field(target(t) + " · min " + min, input.input));
        return (): [Target, Integer] => [t, input.read()];
      });
      confirm("Assign", () => ({
        submitDivision: { assignments: amounts.map((get) => get()) },
      }));
      break;
    }
    case "PAY_MANA_AND_COSTS": {
      const p = q.payload;
      const cost = manaLabel(p.lockedTotal);
      note("Cost · " + p.lockedTotal + (cost === p.lockedTotal ? "" : " · " + cost));
      if (p.autoPay) note("Auto-pay lets the game pay for you immediately.");
      if (p.autoPay)
        action("Auto-pay", {
          payCosts: { auto_pay: true, methods: [], mana_abilities: [] },
        });
      const methods = p.methods.map(([text, ids], i) => {
        note(text);
        const read = subset(form, ids, object, 0, ids.length);
        return (): [number, Integer[]] => [i, read()];
      });
      if (p.manaAbilities.length)
        note("Select sources in activation order on the table or below, then choose Pay selected.");
      else note("Choose Pay selected to confirm payment.");
      const mana = subset(
        form,
        p.manaAbilities,
        ([id, a]) => object(id) + " · " + a,
        0,
        p.manaAbilities.length,
        undefined,
        (control, [id]) => bindObject(control, "mana", id),
        "Clear sources",
      );
      if (p.optional) action("Decline", "declineOptionalPayment");
      if (p.cancellable) action("Cancel", "cancelAndRollback");
      confirm("Pay selected", () => ({
        payCosts: {
          auto_pay: false,
          methods: methods.map((m) => m()).filter(([, ids]) => ids.length),
          mana_abilities: mana(),
        },
      }));
      break;
    }
    case "DECLARE_ATTACKERS": {
      const { attackers } = q.payload;
      const controls: HTMLSelectElement[] = [];
      if (attackers.length) {
        note("Tap creatures to attack or hold back. Confirm with Declare attackers.");
        const count = el("small", "combat-count");
        count.setAttribute("aria-live", "polite");
        const update = () => {
          const n = controls.filter((control) => control.selectedIndex > 0).length;
          count.textContent = n + (n === 1 ? " attacker" : " attackers") + " selected";
        };
        form.addEventListener("change", update);
        update();
        form.append(count);
        const setAll = (index: number) => {
          for (const control of controls) control.selectedIndex = index;
          form.dispatchEvent(new Event("change"));
        };
        if (attackers.every(([, targets]) => targets.length === 1))
          form.append(button("Attack all", () => setAll(1)));
        form.append(button("Hold back all", () => setAll(0), "quiet"));
      }
      const options = attackers.map(([id, targets]) => {
        const s = select(["Hold back", ...targets.map(target)]);
        if (targets.length) s.dataset.attacker = "OBJ_" + id;
        controls.push(s);
        form.append(field(object(id), s));
        return (): [Integer, Target][] =>
          s.selectedIndex ? [[id, targets[s.selectedIndex - 1]]] : [];
      });
      confirm("Declare attackers", () => ({
        submitAttackers: { attacks: options.flatMap((read) => read()) },
      }));
      break;
    }
    case "DECLARE_BLOCKERS": {
      const { blockers } = q.payload;
      const hint = el("p", "block-status");
      hint.setAttribute("role", "status");
      const matrix = el("div", "block-matrix");
      const history: Integer[][][] = [];
      let selected: Integer[][] = blockers.map(() => []);
      const undo = button("Undo block", () => {
        const previous = history.pop();
        if (previous) {
          selected = previous;
          show();
        }
      });
      const clear = button("No blocks", () => edit(blockers.map(() => [])));
      function edit(next: Integer[][]) {
        history.push(selected);
        if (history.length > 80) history.shift();
        selected = next;
        show();
      }
      const groups = blockers.map(([id, ids, cap], index) => {
        const capacity = el("small", "block-capacity");
        const list = el("div", "selection");
        const group = el("div", "block-group",
          el("div", "block-heading", el("b", "", object(id)), capacity), list);
        group.setAttribute("role", "group");
        group.setAttribute("aria-label", object(id));
        matrix.append(group);
        const controls = ids.map(attacker => {
          const control = button(object(attacker), () => {
            const current = selected[index];
            const next = selected.slice();
            if (current.includes(attacker))
              next[index] = current.filter(value => value !== attacker);
            else if (BigInt(cap) === 1n) next[index] = [attacker];
            else if (current.length < cap) next[index] = [...current, attacker];
            else return;
            edit(next);
          }, "option");
          control.dataset.direct = "block";
          control.dataset.object = "OBJ_" + id;
          control.dataset.attacker = "OBJ_" + attacker;
          list.append(control);
          return control;
        });
        return () => {
          const current = selected[index];
          capacity.textContent = current.length + " / " + cap;
          controls.forEach((control, i) => {
            const order = current.indexOf(ids[i]);
            control.setAttribute("aria-pressed", String(order >= 0));
            control.dataset.order = order >= 0 ? String(order + 1) : "";
            control.disabled = order < 0 && BigInt(cap) !== 1n && current.length >= cap;
          });
        };
      });
      function show() {
        groups.forEach(group => group());
        clear.disabled = !selected.some(ids => ids.length);
        undo.disabled = !history.length;
        form.dispatchEvent(new Event("blockedit"));
      }
      note("Drag a blocker to an attacker, or tap both in either order. Confirm to finish.");
      form.append(hint, el("div", "block-tools", undo, clear), options, matrix);
      show();
      confirm("Declare blockers", () => ({
        submitBlockers: {
          blocks: blockers.flatMap(([id], i): [Integer, Integer[]][] =>
            selected[i].length ? [[id, selected[i]]] : []),
        },
      }));
      break;
    }
    case "ORDER_SIMULTANEOUS_TRIGGERS": {
      note("First goes on the stack first.");
      const list = ordered(
        form,
        q.payload.triggers.map((_, i) => i),
        (i) => q.payload.triggers[i],
      );
      confirm("Confirm order", () => ({ orderTriggers: { order: list() } }));
      break;
    }
    case "CHOOSE_OPTIONAL_TRIGGER": {
      note(q.payload.description);
      const menu = q.options?.enumerated;
      if (!Array.isArray(menu) || menu.includes("yes")) action("Yes", "yes", "primary");
      action("No", "no");
      break;
    }
    case "CHOOSE_REPLACEMENT_EFFECT":
      note(q.payload.event);
      q.payload.effects.forEach((text, index) =>
        action(text, { selectReplacement: { index } }),
      );
      break;
    case "SELECT_OBJECTS_FROM_ZONE": {
      const { candidates } = q.payload;
      const rule = powerRequirement(q.options?.validator, candidates);
      if (rule === null) {
        error.textContent = "Invalid power requirements.";
        break;
      }
      if (rule) note("Choose creatures with total power at least " + rule.minimum + ".");
      const objects = subset(
        form, candidates,
        (id) => rule ? object(id) + " · Power " + rule.power(id) : object(id),
        q.min, q.max,
        rule ? (ids) => "Total power " + rule.total(ids) : undefined,
      );
      confirm("Select", () => {
        const answer: Answer = { submitObjectSelection: { objects: objects() } };
        if (rule && !legal?.(answer))
          throw new Error("Total power must be at least " + rule.minimum + ".");
        return answer;
      });
      break;
    }
    case "ORDER_CARDS": {
      const { cards, destinations } = q.payload;
      const entries = cards.map((id) => ({ id, where: select(destinations) }));
      note("Top cards are listed first.");
      const read = ordered(
        form,
        entries,
        (item) => object(item.id),
        (item) => item.where,
      );
      const zone = (key: string) =>
        read()
          .filter((item) => destinations[item.where.selectedIndex] === key)
          .map((item) => item.id);
      confirm("Place cards", () => ({
        submitOrdering: {
          top: zone("Top"),
          bottom: zone("Bottom"),
          graveyard: zone("Graveyard"),
        },
      }));
      break;
    }
    case "CHOOSE_PLAYER":
      for (const id of q.payload.players)
        action(seat(id), { submitPlayer: { player: id } });
      break;
    case "CHOOSE_OPTION_OR_VALUE":
      note(title(q.payload.optionType));
      if (q.payload.allowed)
        for (const text of q.payload.allowed)
          action(text, { submitChoiceValue: { value: { text } } });
      else {
        const n = numeric(q.min, q.max);
        form.append(field("Value · " + q.min + "–" + q.max, n.input));
        confirm("Confirm value", () => ({
          submitChoiceValue: { value: { number: n.read() } },
        }));
      }
      break;
    case "CHOOSE_CARD_NAME": {
      const input = el("input");
      input.required = true;
      form.append(field("Card name", input));
      confirm("Name card", () => ({ submitCardName: { name: input.value } }));
      break;
    }
    case "CHOOSE_UNTAP_SET": {
      const objects = subset(form, q.payload.permanents, object, q.min, q.max);
      confirm("Untap", () => ({ submitSet: { objects: objects() } }));
      break;
    }
    case "SHORTCUT_RESPONSE": {
      // CR 733.2b. The menu refers to absolute positions in the original
      // sequence. Never number the filtered choices as a new sequence.
      action("Accept", "accept", "primary");
      const menu = q.options?.enumerated;
      const allowed = new Set<bigint>();
      if (Array.isArray(menu)) {
        for (const entry of menu)
          if (record(entry) && integer(entry.number)) allowed.add(BigInt(entry.number));
      }
      q.payload.sequence.forEach((text, at_index) => {
        if (menu !== undefined && !allowed.has(BigInt(at_index))) return;
        const label = menu === undefined ? text : text + " (step " + (at_index + 1) + ")";
        action("Stop at " + label, { shorten: { at_index } });
      });
      break;
    }
    case "PREGAME_ACTION": {
      const owner = view.players?.find((p) => p.playerId === view.viewerId);
      const options = (owner?.designations as {
        companionOptions?: Record<string, string>;
      } | undefined)?.companionOptions;
      if (options && q.payload.eligible.some((id) => options["OBJ_" + id])) {
        heading.textContent = "Reveal a companion";
        note("Choose one to reveal to the table, or confirm without a selection.");
        for (const id of q.payload.eligible) {
          const key = "OBJ_" + id;
          const def = options[key];
          if (def) cards.set(key, labels?.[def]?.name || title(def));
        }
      }
      const objects = subset(form, q.payload.eligible, object, q.min, q.max);
      confirm("Confirm selection", () => ({
        submitPregame: { objects: objects() },
      }));
      break;
    }
    default:
      q satisfies never;
  }
  if (!options.parentElement) form.append(options);
  form.append(error);
  return form;
}
