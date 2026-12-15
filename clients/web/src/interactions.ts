// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { connectDraft } from "./blocking";
import { clearCardPreview } from "./card";
import { button, el, seat, title } from "./ui";

type Control = HTMLButtonElement;

// REQ-API-002. The decision form owns validation, selection and submission.
// Every board gesture routes back to one of its existing controls.
function choose(controls: Control[], subject: string, dropped = false) {
  // REQ-CAST-001. Scope auto-tap to this one synchronous rail action,
  // including when a drop requires a face or casting-mode picker.
  function submit(option: Control) {
    if (!option.isConnected || option.disabled) return;
    if (!dropped || option.dataset.direct !== "cast") return option.click();
    option.dataset.autoTap = "true";
    try {
      option.click();
    } finally {
      delete option.dataset.autoTap;
    }
  }
  const enabled = controls.filter((c) => c.isConnected && !c.disabled);
  if (!enabled.length) return;
  clearCardPreview();
  if (enabled.length === 1) return submit(enabled[0]);
  picker(subject, enabled.map((option) => {
    const slot = option.dataset.slot;
    const prefix = slot === undefined ? "" : "Target " + (Number(slot) + 1) + " · ";
    return {
      label: prefix + option.textContent,
      selected: option.getAttribute("aria-pressed") === "true",
      select: () => submit(option),
    };
  }));
}

function picker(subject: string, items: { label: string; selected: boolean; select(): void }[]) {
  const dialog = el("dialog", "action-picker");
  dialog.setAttribute("aria-label", "Choose an action");
  dialog.append(el("h2", "", subject));
  for (const item of items) {
    dialog.append(button(item.label + (item.selected ? " · Selected" : ""), () => {
      if (!dialog.open || !dialog.isConnected) return;
      dialog.close();
      item.select();
    }));
  }
  dialog.append(button("Back", () => dialog.close(), "quiet"));
  dialog.onclose = () => dialog.remove();
  document.body.append(dialog);
  dialog.showModal();
}

// The rail's select contains Hold back followed by the offered defenders.
// Changing it never submits an attack.
function attack(select: HTMLSelectElement, subject: string, signal: AbortSignal) {
  function set(index: number) {
    if (signal.aborted || !select.isConnected || select.disabled) return;
    select.selectedIndex = index;
    select.dispatchEvent(new Event("change", { bubbles: true }));
  }
  clearCardPreview();
  if (select.length === 2) return set(select.selectedIndex ? 0 : 1);
  picker(subject, Array.from(select.options, (option) => ({
    label: option.text,
    selected: option.selected,
    select: () => set(option.index),
  })));
}

const dragType = "application/x-fineprint-card";

// Native drag for mouse, vertical swipe for touch. Keep horizontal hand scrolling.
// No card, player or action identifiers ever enter the transfer.
function cardDrops(field: HTMLElement, signal: AbortSignal) {
  let drag: { tile: HTMLElement; play: () => void } | undefined;
  function reset() {
    drag?.tile.classList.remove("dragging");
    field.classList.remove("drop-target", "drag-over");
    drag = undefined;
  }
  function start(tile: HTMLElement, play: () => void) {
    reset();
    clearCardPreview();
    drag = { tile, play };
    tile.classList.add("dragging");
    field.classList.add("drop-target");
  }
  function finish(valid: boolean) {
    const current = drag;
    reset();
    if (valid && current?.tile.isConnected && field.isConnected) current.play();
  }
  signal.addEventListener("abort", reset);
  field.ondragover = (event) => {
    if (!drag || !event.dataTransfer?.types.includes(dragType)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    field.classList.add("drag-over");
  };
  field.ondragleave = (event) => {
    if (!(event.relatedTarget instanceof Node && field.contains(event.relatedTarget)))
      field.classList.remove("drag-over");
  };
  field.ondrop = (event) => {
    event.preventDefault();
    finish(event.dataTransfer?.getData(dragType) === "play");
  };
  return (tile: HTMLElement, play: () => void) => {
    let touch: PointerEvent | undefined;
    let suppressClick = false;
    tile.draggable = true;
    tile.ondragstart = (event) => {
      if (!event.dataTransfer || touch || !tile.isConnected) {
        event.preventDefault();
        return;
      }
      suppressClick = true;
      event.dataTransfer.clearData();
      event.dataTransfer.setData(dragType, "play");
      event.dataTransfer.effectAllowed = "move";
      start(tile, play);
    };
    tile.ondragend = reset;
    tile.onpointerdown = (event) => {
      if (!event.isPrimary) return;
      suppressClick = false;
      if (event.pointerType !== "touch" ||
          (event.target instanceof Element && event.target.closest(".inspect-icon"))) return;
      touch = event;
      tile.setPointerCapture(event.pointerId);
    };
    const overField = (event: PointerEvent) =>
      field.contains(document.elementFromPoint(event.clientX, event.clientY));
    tile.onpointermove = (event) => {
      if (event.pointerId !== touch?.pointerId) return;
      if (!drag && Math.abs(event.clientY - touch.clientY) >= 12) {
        suppressClick = true;
        start(tile, play);
      }
      if (drag) field.classList.toggle("drag-over", overField(event));
    };
    // Prevent the browser from treating a card drag as a fling. Otherwise the
    // next tap can stop scrolling instead of clicking the chosen target.
    tile.addEventListener("touchmove", (event) => {
      if (drag?.tile === tile && event.cancelable && event.touches.length === 1)
        event.preventDefault();
    }, { passive: false, signal });
    tile.onpointerup = (event) => {
      if (event.pointerId !== touch?.pointerId) return;
      touch = undefined;
      if (drag) finish(overField(event));
    };
    tile.onlostpointercapture = tile.onpointercancel = () => {
      if (touch) reset();
      touch = undefined;
    };
    tile.addEventListener("click", (event) => {
      if (suppressClick && event.detail) {
        event.preventDefault();
        event.stopImmediatePropagation();
      }
    }, { capture: true });
  };
}

export function connectBoard(mat: HTMLElement, form: HTMLFormElement, cancel?: Control) {
  const scope = new AbortController();
  const { signal } = scope;
  if (form.dataset.choice === "DECLARE_BLOCKERS") {
    connectDraft(mat, form, signal);
    return () => scope.abort();
  }
  const options = new Map<string, Control[]>();
  for (const control of form.querySelectorAll<Control>("button[data-direct]")) {
    const key = control.dataset.object ?? control.dataset.player;
    if (!key) continue;
    if (!options.has(key)) options.set(key, []);
    options.get(key)!.push(control);
  }
  const attackers = new Map(Array.from(
    form.querySelectorAll<HTMLSelectElement>("select[data-attacker]"),
    (control) => [control.dataset.attacker!, control] as const,
  ));
  const field = mat.querySelector<HTMLElement>(".mine > .battlefield")!;
  const draggable = cardDrops(field, signal);
  let hasCast = false;
  let hasLand = false;
  const selections: (() => void)[] = [];
  for (const tile of mat.querySelectorAll<HTMLElement>(".card[data-object], .hud[data-player]")) {
    const person = tile.dataset.player;
    const key = person ?? tile.dataset.object!;
    const actions = options.get(key) ?? [];
    const attacker = attackers.get(key);
    if (!actions.length && !attacker) continue;
    const subject = person ? seat(person) : tile.querySelector("b")?.textContent ?? "Card";
    const kind = attacker ? "attack" : actions[0].dataset.direct!;
    if (attacker && !field.contains(tile)) continue;
    const label = actions.length > 1 ? "Choose" : title(kind);
    const badge = el("span", "action-badge", label);
    tile.classList.add(kind === "target" ? "targetable" : "playable");
    tile.append(badge);
    const inspect = tile.onclick;
    tile.onclick = () => attacker ? attack(attacker, subject, signal) : choose(actions, subject);
    signal.addEventListener("abort", () => { tile.onclick = inspect; });
    if (person) {
      tile.classList.add("target-player");
      tile.role = "button";
      tile.tabIndex = 0;
      tile.setAttribute("aria-label", "Target " + subject);
      tile.onkeydown = (event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          if (!event.repeat) tile.click();
        }
      };
    }
    if (actions.length > 1 || (attacker && attacker.length > 2))
      tile.setAttribute("aria-haspopup", "dialog");
    if (kind === "target" || kind === "mana" || attacker) {
      selections.push(() => {
        const selected = attacker ? attacker.selectedIndex > 0 :
          actions.some((c) => c.getAttribute("aria-pressed") === "true");
        tile.classList.toggle("selected", selected);
        tile.setAttribute("aria-pressed", String(selected));
        badge.textContent = (selected ? "✓ " : "") + label;
      });
    }
    const drops = actions.filter((c) =>
      c.dataset.direct === "cast" || (c.dataset.direct === "play" && tile.closest(".mine .hand")),
    );
    if (drops.length) {
      hasCast ||= drops.some((c) => c.dataset.direct === "cast");
      hasLand ||= drops.some((c) => c.dataset.direct === "play");
      draggable(tile, () => choose(drops, subject, true));
    }
  }
  const sync = () => selections.forEach((update) => update());
  form.addEventListener("change", sync, { signal });
  const observer = new MutationObserver(sync);
  observer.observe(form, { attributes: true, attributeFilter: ["aria-pressed"], subtree: true });
  sync();

  const pass = form.querySelector<Control>('button[data-direct="pass"]');
  if (form.dataset.choice === "PRIORITY_ACTION") {
    const tip = hasCast
      ? (hasLand ? "Drag a land to play it. " : "") +
        "Drag a spell onto your battlefield to auto-tap. Clicks use your auto-tap setting."
      : hasLand ? "Tap a lit card or drag a land onto your battlefield."
      : mat.querySelector(".playable") ? "Tap a lit card to use its action." : "";
    form.querySelector("h2")?.after(el("p", "hint", tip,
      pass && " Press Space to pass priority."));
  }
  if (pass) pass.setAttribute("aria-keyshortcuts", "Space");
  if (cancel) cancel.setAttribute("aria-keyshortcuts", "Escape");
  document.addEventListener("keydown", (event) => {
    if (!form.isConnected || event.defaultPrevented || event.repeat || event.isComposing ||
        event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
        document.querySelector("dialog[open]")) return;
    const target = event.target;
    if (!(target instanceof HTMLElement) || target.isContentEditable ||
        target.closest("input, textarea, select")) return;
    if (event.key === "Escape" && cancel && !document.querySelector(".card-preview")) {
      event.preventDefault();
      cancel.click();
    }
    if (event.key === " " && pass && !target.closest("form, button, summary, [role=button], a")) {
      event.preventDefault();
      pass.click();
    }
  }, { signal });
  return () => {
    observer.disconnect();
    scope.abort();
  };
}
