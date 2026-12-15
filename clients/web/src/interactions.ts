// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { clearCardPreview } from "./card";
import { button, el, seat, title } from "./ui";

type Control = HTMLButtonElement;

// REQ-API-002. The decision form owns validation, selection and submission.
// Every board gesture routes back to one of its existing controls.
function choose(controls: Control[], subject: string) {
  const enabled = controls.filter((c) => c.isConnected && !c.disabled);
  if (!enabled.length) return;
  clearCardPreview();
  if (enabled.length === 1) return enabled[0].click();
  const dialog = el("dialog", "action-picker");
  dialog.setAttribute("aria-label", "Choose an action");
  dialog.append(el("h2", "", subject));
  for (const option of enabled) {
    const slot = option.dataset.slot;
    const prefix = slot === undefined ? "" : "Target " + (Number(slot) + 1) + " · ";
    const selected = option.getAttribute("aria-pressed") === "true";
    dialog.append(button(prefix + option.textContent + (selected ? " · Selected" : ""), () => {
      if (!dialog.open || !dialog.isConnected) return;
      dialog.close();
      if (option.isConnected) option.click();
    }));
  }
  dialog.append(button("Back", () => dialog.close(), "quiet"));
  dialog.onclose = () => dialog.remove();
  document.body.append(dialog);
  dialog.showModal();
}

const dragType = "application/x-fineprint-land";

// Native drag for mouse, vertical swipe for touch. Keep horizontal hand scrolling.
// No card, player or action identifiers ever enter the transfer.
function landDrops(field: HTMLElement, signal: AbortSignal) {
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
  const options = new Map<string, Control[]>();
  for (const control of form.querySelectorAll<Control>("button[data-direct]")) {
    const key = control.dataset.object ?? control.dataset.player;
    if (!key) continue;
    if (!options.has(key)) options.set(key, []);
    options.get(key)!.push(control);
  }
  const field = mat.querySelector<HTMLElement>(".mine > .battlefield")!;
  const draggable = landDrops(field, signal);
  const selections: (() => void)[] = [];
  for (const tile of mat.querySelectorAll<HTMLElement>(".card[data-object], .hud[data-player]")) {
    const person = tile.dataset.player;
    const actions = options.get(person ?? tile.dataset.object!);
    if (!actions?.length) continue;
    const subject = person ? seat(person) : tile.querySelector("b")?.textContent ?? "Card";
    const kind = actions[0].dataset.direct!;
    const label = actions.length > 1 ? "Choose" : title(kind);
    const badge = el("span", "action-badge", label);
    tile.classList.add(kind === "target" ? "targetable" : "playable");
    tile.append(badge);
    tile.onclick = () => choose(actions, subject);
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
    if (actions.length > 1) tile.setAttribute("aria-haspopup", "dialog");
    if (kind === "target" || kind === "mana") {
      selections.push(() => {
        const selected = actions.some((c) => c.getAttribute("aria-pressed") === "true");
        tile.classList.toggle("selected", selected);
        tile.setAttribute("aria-pressed", String(selected));
        badge.textContent = (selected ? "✓ " : "") + label;
      });
    }
    const lands = actions.filter((c) => c.dataset.direct === "play");
    if (lands.length && tile.closest(".mine .hand"))
      draggable(tile, () => choose(lands, subject));
  }
  const sync = () => selections.forEach((update) => update());
  const observer = new MutationObserver(sync);
  observer.observe(form, { attributes: true, attributeFilter: ["aria-pressed"], subtree: true });
  sync();

  const pass = form.querySelector<Control>('button[data-direct="pass"]');
  if (form.dataset.choice === "PRIORITY_ACTION") {
    const tip = field && mat.querySelector(".hand [draggable=true]")
      ? "Tap a lit card or drag a land onto your battlefield."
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
