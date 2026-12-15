// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type { CardView, View } from "@fineprint/wasm";
import type { Pack } from "./main";
import { landscape } from "./art";
import { manaLabel } from "./choices";
import { button, el, name, seat, title } from "./ui";

const colors = new Map(Object.entries({
  W: "White", U: "Blue", B: "Black", R: "Red", G: "Green", C: "Colorless",
}));


/** Public mana and land usage, including restrictions on floating mana. */
export function manaDisplay(p: View["players"][number]) {
  const pool = el("div", "mana-pool");
  if (p.landsPlayedThisTurn != null)
    pool.append(el("span", "pile", "Land plays " + p.landsPlayedThisTurn + "/" + p.landPlaysAllowed));
  if (p.manaPool.length) pool.append(el("span", "pile", "Mana"));
  for (const m of p.manaPool) {
    const token = el("span", "mana-token", m.color + " × " + m.amount);
    token.dataset.color = m.color;
    token.title = [colors.get(m.color) ?? m.color, ...m.restrictions.map(title)].join(" · ");
    token.setAttribute("aria-label", m.amount + " " + token.title);
    pool.append(token);
  }
  return pool;
}

/** Center divider separating the table sides and identifying pending stack entries. */
export function phaseDisplay(view: View, pack?: Pack) {
  const t = view.turnInfo;
  const stack = view.zones.stack;
  const pending = stack.map((c) => {
    const label = c.status.faceDown
      ? "Face down"
      : (c.cardDefId && pack?.cards?.[c.cardDefId]?.name) || name(c);
    return seat(c.controllerId) + " · " + label;
  });
  return el(
    "div", "phase",
    el("span", "", "Turn " + t.turnNumber),
    el("b", "", title(t.step ?? t.phase ?? "Setup")),
    el("span", stack.length ? "pending" : "", "Stack · " + stack.length),
    stack.length > 0 && el("small", "stack-summary", pending.join("   /   ")),
  );
}

let preview: HTMLElement | undefined;
let owner: HTMLButtonElement | undefined;
const dismissed = new WeakSet<HTMLButtonElement>();

/** Remove any floating card before a drag or viewer transition. */
export function clearCardPreview() {
  preview?.remove();
  owner?.removeAttribute("aria-describedby");
  preview = owner = undefined;
}

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && preview && owner) {
    dismissed.add(owner);
    clearCardPreview();
    e.stopImmediatePropagation();
  }
}, true);
window.addEventListener("scroll", positionPreview, true);
window.addEventListener("resize", positionPreview);
window.addEventListener("blur", clearCardPreview);

function floatBeside(tile: HTMLButtonElement, detail: HTMLElement) {
  clearCardPreview();
  owner = tile;
  preview = detail;
  detail.id = "card-preview";
  detail.role = "tooltip";
  tile.setAttribute("aria-describedby", detail.id);
  document.body.append(detail);
  positionPreview();
}

// Keyboard focus can scroll a partially visible tile into view after focus
// fires. Follow the tile through that scroll and dismiss only when it leaves.
function positionPreview() {
  if (!owner || !preview) return;
  const detail = preview;
  const r = owner.getBoundingClientRect();
  const row = owner.parentElement?.getBoundingClientRect();
  if (!owner.isConnected || r.bottom <= 0 || r.top >= window.innerHeight ||
      r.right <= (row?.left ?? 0) || r.left >= (row?.right ?? window.innerWidth))
    return clearCardPreview();
  const pad = 12;
  const maxX = document.documentElement.clientWidth - detail.offsetWidth - pad;
  const maxY = window.innerHeight - detail.offsetHeight - pad;
  const rail = document.querySelector(".rail")?.getBoundingClientRect();
  const end = rail && rail.left > r.right ? rail.left : window.innerWidth;
  let x = r.right + pad;
  let y = r.top + (r.height - detail.offsetHeight) / 2;
  if (x + detail.offsetWidth > end) {
    x = r.left - detail.offsetWidth - pad;
    if (x < pad) {
      x = r.left;
      y = r.top > window.innerHeight - r.bottom
        ? r.top - detail.offsetHeight - pad
        : r.bottom + pad;
    }
  }
  detail.style.left = Math.max(pad, Math.min(x, maxX)) + "px";
  detail.style.top = Math.max(pad, Math.min(y, maxY)) + "px";
}

/** Visible card tile. The table may replace the default action without losing inspection. */
export function card(
  c: CardView, pack: Pack, links: string[] = [], displayName?: string,
): HTMLButtonElement {
  const a = c.evaluatedCharacteristics;
  const color = a?.colors[0] ?? "";
  const stats = a?.power != null ? a.power + "/" + a.toughness : "";
  const shortName = displayName ?? String(
    (c.cardDefId && pack.cards?.[c.cardDefId]?.name) || name(c),
  );
  const state = c.combatState as
    | { attacking: string | null; blocking: string[] }
    | undefined;
  const flags = [
    c.status.tapped && "Tapped",
    c.summoningSick && "Sick",
    c.markedDamage > 0 && c.markedDamage + " damage",
    state?.attacking && "Attacking " + title(state.attacking),
    state?.blocking.length && "Blocking",
    ...Object.entries(c.counters).map(([k, v]) => k + " × " + v),
  ]
    .filter(Boolean)
    .join(" · ");
  const id = "#" + c.objectId.slice(4);
  const types = (a?.cardTypes ?? []).map(title).join(" · ");
  const tile = el(
    "button",
    "card" + (c.status.tapped ? " tapped" : ""),
    landscape(shortName, color, a?.cardTypes[0]),
    el("span", "cost", a?.manaCost ?? ""),
    el("b", "", shortName),
    el("small", "", id + "  " + types),
    el("strong", "stats", stats),
    el("span", "flags", flags),
  );
  tile.type = "button";
  const icon = el("span", "inspect-icon", "i");
  icon.setAttribute("aria-hidden", "true");
  icon.title = "Inspect card (I)";
  tile.setAttribute("aria-keyshortcuts", "I");
  tile.append(icon);

  function contents() {
    const desc = c.cardDefId ? pack.cards?.[c.cardDefId]?.description : "";
    const keywords = new Set((a?.abilities ?? [])
      .filter((ab) => ab.keyword)
      .map((ab) => title(ab.keyword)));
    return [
      landscape(shortName, color, a?.cardTypes[0]),
      el(
        "div", "detail",
        el("div", "eyebrow", types + " " + id),
        el("h2", "", shortName),
        ...links.map((text) => el("strong", "relation", text)),
        a?.manaCost && el("strong", "price", a.manaCost + " · " + manaLabel(a.manaCost)),
        keywords.size > 0 && el("strong", "", [...keywords].join(" · ")),
        desc && el("p", "", String(desc)),
        stats && el("strong", "", "Power / Toughness · " + stats),
        flags && el("p", "flags", flags),
        ...Object.values(c.memory ?? {})
          .filter((m) => m.kind === "CARD_NAME")
          .map((m) =>
            el("p", "hint", "Chosen name · " + (pack.cards?.[m.value]?.name ?? m.value)),
          ),
        el("small", "", "Controlled by " + seat(c.controllerId)),
      ),
    ];
  }

  let inspecting = false;
  function inspect() {
    if (!tile.isConnected || document.querySelector("dialog[open]")) return;
    clearCardPreview();
    const dialog = el("dialog", "inspect", ...contents());
    dialog.setAttribute("aria-label", shortName);
    dialog.querySelector(".detail")!.append(
      ...(a?.abilities ?? []).map((ab) =>
        el("p", "hint", title(ab.keyword || ab.kind) + " · " + ab.abilityId),
      ),
      button("Close", () => dialog.close()),
    );
    inspecting = true;
    dialog.onclose = () => {
      inspecting = false;
      dialog.remove();
    };
    document.body.append(dialog);
    dialog.showModal();
  }
  function show() {
    if (!tile.isConnected || document.querySelector(".dragging, dialog[open]")) return;
    floatBeside(tile, el("aside", "card-preview", ...contents()));
  }
  function hide() {
    if (owner === tile) clearCardPreview();
  }
  tile.onclick = inspect;
  tile.addEventListener("click", (e) => {
    if (e.target !== icon) return;
    e.stopImmediatePropagation();
    e.preventDefault();
    inspect();
  }, true);
  tile.oncontextmenu = (e) => {
    e.preventDefault();
    inspect();
  };
  tile.addEventListener("keydown", (e) => {
    if (e.key.toLowerCase() === "i" && !e.ctrlKey && !e.altKey && !e.metaKey) {
      e.preventDefault();
      inspect();
    }
  });
  // An automatic turn can redraw a hand under a stationary pointer.
  // Only open a mouse preview on motion, even if the card is already hovered.
  function hover(e: PointerEvent) {
    if (e.pointerType === "mouse" && !e.buttons && owner !== tile && !dismissed.has(tile))
      show();
  }
  tile.addEventListener("pointermove", hover);
  // Assistive technology may move focus without a preceding key event.
  // Ignore pointer focus and the browser returning focus after inspection.
  tile.addEventListener("focus", () => {
    if (!inspecting && !tile.matches(":active")) show();
  });
  tile.addEventListener("pointerdown", hide);
  tile.addEventListener("click", hide, true);
  tile.addEventListener("pointerleave", () => {
    dismissed.delete(tile);
    hide();
  });
  tile.addEventListener("blur", hide);
  tile.addEventListener("dragstart", hide);
  return tile;
}
