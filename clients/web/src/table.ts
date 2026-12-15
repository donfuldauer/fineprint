// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type {
  Answer,
  CardView,
  GameOver,
  Integer,
  PendingChoice,
  RulesEngine,
  StepResult,
  View,
} from "@fineprint/wasm";
import type { Pack } from "./main";
import { CastDraft } from "./cast";
import { landscape } from "./art";
import { decision } from "./choices";
import { button, el, name, player, seat, title } from "./ui";

interface Game {
  app: HTMLElement;
  engine: RulesEngine;
  database: Uint8Array;
  session: Integer;
  players: Integer[];
  humans: Set<Integer>;
  seed: Integer;
  format: string;
  info: (msg: string) => void;
  restart: () => void;
  pack: Pack;
}

function card(c: CardView, pack: Pack) {
  const a = c.evaluatedCharacteristics;
  const color = a?.colors[0] ?? "";
  const stats = a?.power != null ? a.power + "/" + a.toughness : "";
  const shortName = String(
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
    c.attachedTo && "Attached to " + title(c.attachedTo),
    ...Object.entries(c.counters).map(([k, v]) => k + " × " + v),
  ]
    .filter(Boolean)
    .join(" · ");
  const id = "#" + c.objectId.slice(4);
  const types = (a?.cardTypes ?? []).map(title).join(" · ");
  const tile = el(
    "button",
    "card" + (c.status.tapped ? " tapped" : ""),
    landscape(shortName, color),
    el("span", "cost", a?.manaCost ?? ""),
    el("b", "", shortName),
    el("small", "", id + "  " + types),
    el("strong", "stats", stats),
    el("span", "flags", flags),
  );
  tile.type = "button";
  tile.onclick = () => {
    const dialog = el("dialog", "inspect");
    const desc = c.cardDefId ? pack.cards?.[c.cardDefId]?.description : "";
    dialog.append(
      landscape(shortName, color),
      el(
        "div",
        "detail",
        el("div", "eyebrow", types + " " + id),
        el("h2", "", shortName),
        el("strong", "", [a?.manaCost, stats].filter(Boolean).join(" · ")),
        el("p", "", String(desc ?? "")),
        el("p", "", flags),
        ...Object.values(c.memory ?? {})
          .filter((m) => m.kind === "CARD_NAME")
          .map((m) =>
            el(
              "p",
              "hint",
              "Chosen name · " + (pack.cards?.[m.value]?.name ?? m.value),
            ),
          ),
        el("p", "", "Controlled by " + seat(c.controllerId)),
        ...(a?.abilities ?? []).map((ab) =>
          el("p", "hint", title(ab.keyword || ab.kind) + " · " + ab.abilityId),
        ),
        button("Close", () => dialog.close()),
      ),
    );
    dialog.onclose = () => dialog.remove();
    document.body.append(dialog);
    dialog.showModal();
  };
  return tile;
}

function board(view: View, pack: Pack, humans: Set<Integer>, format: string) {
  const { zones: z, turnInfo: t } = view;
  const board = el("section", "mat");
  const row = (cards: CardView[]) =>
    el("div", "cards", ...cards.map((c) => card(c, pack)));
  const shelf = (text: string, cards: CardView[]) =>
    el(
      "details",
      "shelf",
      el("summary", "", text + " · " + cards.length),
      row(cards),
    );
  const players = [...view.players].sort(
    (a, b) =>
      Number(a.playerId === view.viewerId) -
      Number(b.playerId === view.viewerId),
  );
  if (players.length > 2) board.classList.add("multi");
  for (const p of players) {
    const id = p.playerId,
      mine = id === view.viewerId;
    const human = Array.from(humans).some((h) => player(h) === id);
    const mana = p.manaPool.map((m) => m.color + " × " + m.amount).join(" · ");
    const hud = el(
      "div",
      "hud",
      el("strong", "life", String(p.life)),
      el(
        "div",
        "",
        el("strong", "", seat(id)),
        el("small", "", mine ? "Your seat" : human ? "Human" : "Bot"),
      ),
      el("div", "pile", "Hand " + p.handCount),
      el("div", "pile", "Library " + p.libraryCount),
      el("div", "pile", "Grave " + z.graveyards[id].length),
      mana && el("div", "pile", mana),
      id === t.activePlayerId && el("span", "active", "Active"),
      !p.inGame && el("span", "active", "Out"),
    );
    if (id === t.priorityPlayerId) hud.append(el("span", "active", "Priority"));
    const index = view.players.indexOf(p);
    if (format === "two-headed-giant")
      hud.append(el("span", "role", "Team " + (Math.floor(index / 2) + 1)));
    if (format === "archenemy")
      hud.append(el("span", "role", index === 0 ? "Archenemy" : "Coalition"));
    const companion = (p.designations as { companion?: string } | undefined)?.companion;
    if (companion)
      hud.append(el("span", "role", "Companion · " +
        (pack.cards?.[companion]?.name || title(companion))));
    for (const [key, value] of Object.entries(p.counters ?? {})) {
      if (value) hud.append(el("span", "pile", title(key) + " × " + value));
    }
    for (const [source, amount] of Object.entries(
      p.commanderDamageTaken ?? {},
    )) {
      if (amount > 0)
        hud.append(
          el("div", "pile", "Commander · " + title(source) + " · " + amount),
        );
    }
    const commanders = z.command.filter((c) => c.ownerId === id);
    if (commanders.length)
      hud.append(
        el(
          "small",
          "commanders",
          "Command · " + commanders.map(name).join(", "),
        ),
      );
    const permanents = z.battlefield.filter((c) => c.controllerId === id);
    const area = el(
      "section",
      "side" + (mine ? " mine" : ""),
      hud,
      permanents.length ? row(permanents) : el("div", "empty", "Battlefield"),
    );
    area.dataset.seat = id;
    if (id === t.activePlayerId) area.dataset.active = "true";
    if (id === t.priorityPlayerId) area.dataset.priority = "true";
    const hand = z.hands[id];
    if (mine) {
      const cards = hand.filter((h): h is CardView => "objectId" in h);
      const visible = el(
        "section",
        "hand",
        el("h3", "", "Your hand · " + cards.length),
        row(cards),
      );
      visible.dataset.hand = id;
      area.append(visible);
    } else {
      const known = hand
        .filter((c) => c.cardDefId)
        .map((c) => title(c.cardDefId));
      if (known.length)
        area.append(el("small", "", "Known in hand · " + known.join(", ")));
    }
    const lib = z.libraries[id];
    if (Array.isArray(lib.knownContents) && lib.knownContents.length) {
      area.append(
        el(
          "details",
          "shelf",
          el("summary", "", "Known in library"),
          el("p", "", lib.knownContents.map(title).join(", ")),
          ...Object.entries(lib.knownPositions ?? {}).map(([i, n]) =>
            el("p", "", "Position " + (Number(i) + 1) + " · " + title(n)),
          ),
        ),
      );
    }
    if (z.graveyards[id].length)
      area.append(shelf("Graveyard", z.graveyards[id]));
    board.append(area);
    if (p === players[players.length - 2]) {
      board.append(
        el(
          "div",
          "phase",
          el("span", "", "Turn " + t.turnNumber),
          el("b", "", title(t.step ?? t.phase ?? "Setup")),
          el("span", "", "Stack · " + z.stack.length),
        ),
      );
      if (z.stack.length) board.append(row(z.stack));
    }
  }
  for (const [id, reveals] of Object.entries(z.agendaReveals ?? {}))
    board.append(
      el(
        "div",
        "commanders",
        seat(id) +
          " revealed " +
          reveals.map((key) => pack.cards?.[key]?.name ?? key).join(", "),
      ),
    );
  if (z.ante?.length)
    board.append(
      el(
        "div",
        "commanders",
        "Ante · " +
          z.ante
            .map(
              (c) =>
                seat(c.ownerId) +
                " · " +
                (pack.cards?.[c.cardDefId]?.name ?? title(c.cardDefId)),
            )
            .join(" / "),
      ),
    );
  if (z.command.length) board.append(shelf("Command", z.command));
  if (z.exile.length) board.append(shelf("Exile", z.exile));
  return board;
}

function passOnly(q: PendingChoice) {
  return q.choiceType === "PRIORITY_ACTION" && q.payload.canPass &&
    q.payload.actions.every((action) => action === "passPriority");
}

// This is a trusted, single-device host. A shared screen must not carry an old player's
// private HTML, dialogs or decisions through a handoff. Only public labels enter the log.
export function play(game: Game) {
  const { app, engine, session, seed, humans, players, format, pack } = game;
  let viewer: Integer | null = humans.size === 1 ? [...humans][0] : null;
  let stopped = false;
  let paused = false;
  let fast = humans.size === 0;
  let submissions = 0;
  const history: string[] = [];
  const autoPass = new Set<Integer>();
  let draft: CastDraft | undefined;
  function discardDraft() {
    draft?.engine.free();
    draft = undefined;
  }
  const error = el("p", "error");
  error.role = "alert";
  game.info(title(format) + "  ·  Seed " + seed);
  app.className = "table";
  app.dataset.format = format;
  function leave() {
    stopped = true;
    window.clearTimeout(timer);
    discardDraft();
    game.restart();
  }
  function clearView() {
    document.querySelectorAll("dialog").forEach((dialog) => dialog.remove());
    app.replaceChildren();
    error.textContent = "";
  }
  function record(step: StepResult, q: PendingChoice) {
    submissions++;
    if (q.hidden) history.push(seat(q.chooser) + " · Decision made");
    else {
      const events = step.events.map(
        (e) => title(e.type) + (e.amount != null ? " " + e.amount : ""),
      );
      history.push(
        seat(q.chooser) +
          " · " +
          title(q.choiceType) +
          (events.length ? "  —  " + events.join(", ") : ""),
      );
    }
  }
  function submit(q: PendingChoice, response: Answer) {
    const step = engine.submitAction(session, q.chooser, {
      requestId: q.requestId,
      response,
    });
    record(step, q);
  }
  function answer(q: PendingChoice, response: Answer) {
    if (q.choiceType === "PRIORITY_ACTION" &&
        typeof response === "object" && "initiateCast" in response) {
      draft = new CastDraft(engine.serializeState(session), game.database);
    }
    if (!draft) {
      submit(q, response);
      return;
    }
    if (draft.stillChoosing(q, response)) return;
    const { answers } = draft;
    discardDraft();
    for (const action of answers) submit(action.choice, action.response);
  }
  function finish(result: GameOver, hash: string) {
    return el(
      "section",
      "result",
      el("div", "eyebrow", "Game over"),
      el(
        "h2",
        "",
        result.winners.length
          ? result.winners.map(seat).join(" & ") +
              (result.winners.length > 1 ? " win" : " wins")
          : "Draw",
      ),
      el("p", "", title(result.reason) + " · " + submissions + " decisions"),
      el("small", "", "Final state hash"),
      el("code", "hash", hash),
      button("New match", leave, "primary"),
    );
  }
  function draw(q: PendingChoice | null, over: GameOver | null) {
    const match = draft ?? game;
    const view = match.engine.getPlayerView(match.session, viewer ?? "SPECTATOR");
    clearView();
    const bot = q && !humans.has(q.chooser);
    const rail = el("aside", "rail");
    if (over) rail.append(finish(over, view.stateHash));
    else if (q && bot) {
      rail.append(
        el(
          "section",
          "auto",
          el("h2", "", seat(q.chooser) + (paused ? " paused" : " is playing")),
          el(
            "div",
            "row",
            button(paused ? "Resume" : "Pause", () => {
              paused = !paused;
              render();
            }),
            button(fast ? "Watch turns" : "Fast forward", () => {
              fast = !fast;
              render();
            }),
          ),
        ),
      );
    } else if (q && viewer === q.chooser) {
      const form = decision(
        q,
        view,
        (response) => {
          if (!form.isConnected) return;
          try {
            answer(q, response);
            render();
          } catch (err) {
            // A rejected answer leaves the pending choice intact. If the
            // initial cast or live replay failed, return to the live prompt.
            if (!draft?.answers.length) {
              discardDraft();
              render();
            }
            error.textContent = String(err);
          }
        },
        pack.cards,
      );
      if (draft) {
        form.append(button("Cancel cast", () => {
          if (!form.isConnected) return;
          discardDraft();
          render();
        }));
      }
      const toggle = el("input");
      toggle.type = "checkbox";
      toggle.checked = autoPass.has(q.chooser);
      toggle.onchange = () => {
        if (!toggle.isConnected) return;
        if (toggle.checked) autoPass.add(q.chooser);
        else autoPass.delete(q.chooser);
        // Preserve selections on all other prompts.
        if (passOnly(q)) render();
      };
      rail.append(form, el("label", "autopass", toggle, "Auto-pass when I have no actions"));
    }
    rail.append(error);
    const log = el(
      "ol",
      "events",
      ...history
        .slice(-80)
        .reverse()
        .map((t) => el("li", "", t)),
    );
    rail.append(
      el(
        "section",
        "log",
        el(
          "div",
          "row",
          el("h3", "", "Match log"),
          el("small", "", String(history.length)),
        ),
        log,
      ),
    );
    if (!over) {
      if (
        viewer != null &&
        players.includes(viewer) &&
        humans.has(viewer) &&
        view.players.some((p) => p.playerId === view.viewerId && p.inGame)
      ) {
        const you = viewer;
        rail.append(
          button(
            "Concede",
            () => {
              if (window.confirm(seat(you) + ", concede this game?")) {
                try {
                  engine.concede(session, you);
                  discardDraft();
                  viewer = null;
                  history.push(seat(you) + " conceded");
                  render();
                } catch (err) {
                  error.textContent = String(err);
                }
              }
            },
            "quiet",
          ),
        );
      }
      rail.append(
        button(
          "End match",
          () => {
            if (window.confirm("Leave this table?")) leave();
          },
          "quiet",
        ),
      );
    }
    app.dataset.viewer = view.viewerId ?? "SPECTATOR";
    app.append(board(view, pack, humans, format), rail);
  }
  let timer = 0;
  function render() {
    window.clearTimeout(timer);
    if (stopped) return;
    try {
      const match = draft ?? game;
      const q = match.engine.getPendingChoice(match.session);
      const over = engine.getGameOver(session);
      if (!over && !q)
        throw new Error("The engine returned no decision or outcome.");
      // REQ-API-005. Submit an ordinary recorded pass without revealing
      // another hand or asking for a private handoff just to pass.
      if (!over && q && autoPass.has(q.chooser) && passOnly(q)) {
        if (viewer !== q.chooser) {
          viewer = null;
          clearView();
          delete app.dataset.viewer;
          app.append(el("section", "panel handoff",
            el("h2", "", seat(q.chooser) + " is passing"),
            button("Hold priority", () => {
              autoPass.delete(q.chooser);
              render();
            }),
          ));
        } else {
          draw(q, null);
        }
        timer = window.setTimeout(() => {
          if (stopped || !autoPass.has(q.chooser)) return;
          try {
            if (submissions >= 100_000)
              throw new Error("The 100,000 decision safety limit was reached.");
            submit(q, "passPriority");
            render();
          } catch (err) {
            autoPass.delete(q.chooser);
            render();
            if (viewer === q.chooser) error.textContent = String(err);
          }
        }, 180);
        return;
      }
      if (over || (humans.size > 1 && q && viewer !== q.chooser)) viewer = null;
      if (!over && q && humans.has(q.chooser) && viewer !== q.chooser) {
        viewer = null;
        clearView();
        delete app.dataset.viewer;
        app.append(
          el(
            "section",
            "panel handoff",
            el("div", "eyebrow", "Private handoff"),
            el("h2", "", "Pass to " + seat(q.chooser)),
            el("p", "", "The next player can open their hand when ready."),
            button(
              "Show my hand",
              () => {
                viewer = q.chooser;
                render();
              },
              "primary",
            ),
            button("End match", leave, "quiet"),
          ),
        );
        return;
      }
      draw(q, over);
      if (over || !q || paused || humans.has(q.chooser)) return;
      timer = window.setTimeout(
        () => {
          if (stopped || paused) return;
          try {
            let request: PendingChoice | null = q;
            const limit = fast ? 32 : 1;
            const started = performance.now();
            for (
              let i = 0;
              i < limit && request && !humans.has(request.chooser);
              i++
            ) {
              if (submissions >= 100_000)
                throw new Error(
                  "The 100,000 decision safety limit was reached.",
                );
              const step = engine.demoBotStep(session, seed);
              record(step, request);
              request = step.pending;
              if (step.gameOver || performance.now() - started > 65) break;
            }
            render();
          } catch (err) {
            paused = true;
            render();
            error.textContent = String(err);
          }
        },
        fast ? 0 : 300,
      );
    } catch (err) {
      discardDraft();
      clearView();
      delete app.dataset.viewer;
      error.textContent = String(err);
      app.append(
        el("div", "panel fallback", error, button("Return to lobby", leave)),
      );
    }
  }
  render();
}
