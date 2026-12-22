// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import type {
  Answer,
  ChoiceAdvice,
  GameOver,
  Integer,
  PendingChoice,
  RulesEngine,
  StepResult,
  View,
} from "@fineprint/wasm";
import type { Pack } from "./main";
import { CastMirror } from "./cast";
import { payDroppedSpell } from "./payment";
import { choiceAdvice, demoStack } from "@fineprint/wasm";
import { board } from "./board";
import { clearCardPreview } from "./card";
import { Combat } from "./combat";
import { connectStack } from "./stack";
import { connectBlocks } from "./block-links";
import { connectBoard } from "./interactions";
import "./interactions.css";
import { decision } from "./choices";
import { button, el, name, player, seat, title, visible } from "./ui";

interface Game {
  app: HTMLElement;
  engine: RulesEngine;
  database: Uint8Array;
  session: Integer;
  players: Integer[];
  humans: Set<Integer>;
  streamlined?: boolean;
  seed: Integer;
  format: string;
  info: (msg: string) => void;
  restart: () => void;
  pack: Pack;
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
  const autoPass = { empty: new Set<Integer>(), abilities: new Set<Integer>() };
  const solo = game.streamlined && players.length > 1 ? viewer : null;
  const clickTap = new Set<Integer>();
  if (solo !== null) {
    autoPass.empty.add(solo);
    clickTap.add(solo);
  }
  // Rendering and batch scheduling may revisit the same pending object.
  // Reuse its classification only for this exact prompt, never by seat or turn.
  const windows = new WeakMap<PendingChoice, ChoiceAdvice["passWindow"]>();
  function passWindow(q: PendingChoice) {
    if (q.choiceType !== "PRIORITY_ACTION") return null;
    if (!windows.has(q))
      windows.set(q, choiceAdvice(engine, session, q.chooser, q.requestId).passWindow);
    return windows.get(q);
  }
  function passing(q: PendingChoice) {
    if (!autoPass.empty.has(q.chooser) && !autoPass.abilities.has(q.chooser)) return false;
    const kind = passWindow(q);
    return kind === "mana" || (kind != null && autoPass[kind].has(q.chooser));
  }
  function holdPriority(id: Integer) {
    autoPass.empty.delete(id);
    autoPass.abilities.delete(id);
  }
  function holdButton(id: Integer) {
    const hold = button("Hold priority", () => {
      if (!hold.isConnected || stopped) return;
      holdPriority(id);
      render();
    });
    return hold;
  }
  function preferences(q: PendingChoice) {
    const setting = (kind: keyof typeof autoPass, label: string) => {
      const toggle = el("input");
      toggle.type = "checkbox";
      toggle.checked = autoPass[kind].has(q.chooser);
      toggle.onchange = () => {
        if (!toggle.isConnected || stopped) return;
        if (toggle.checked) autoPass[kind].add(q.chooser);
        else autoPass[kind].delete(q.chooser);
        // Leave all other selections, errors and decision controls in place.
        const prompt = passWindow(q);
        if (prompt === kind || prompt === "mana") render();
      };
      toggle.setAttribute("aria-describedby", kind + "-note");
      return el("label", "autopass", toggle, label);
    };
    const tap = el("input");
    tap.type = "checkbox";
    tap.checked = clickTap.has(q.chooser);
    tap.onchange = () => {
      if (!tap.isConnected || stopped) return;
      if (tap.checked) clickTap.add(q.chooser);
      else clickTap.delete(q.chooser);
    };
    const note = el("small", "hint", "Includes all activated abilities, even nonmana abilities.");
    note.id = "abilities-note";
    const taps = el("small", "hint", "Also passes when you can only tap for mana with basic land abilities.");
    taps.id = "empty-note";
    return el("div", "",
      el("label", "autopass", tap, "Auto-tap on click"),
      setting("empty", "Auto-pass when I have no actions"),
      taps,
      setting("abilities", "Auto-pass when only abilities are available"),
      note,
    );
  }
  const mirror = humans.size ? new CastMirror(engine, session, game.database, seed) : undefined;
  let proposal: { name?: string; chooser: Integer; autoTap: boolean } | undefined;
  let disconnect: (() => void) | undefined;
  let unlinkStack: (() => void) | undefined;
  let unlinkBlocks: (() => void) | undefined;
  function attachLinks(mat: HTMLElement) {
    unlinkStack = connectStack(mat);
    unlinkBlocks = connectBlocks(mat);
  }
  function detachLinks() {
    combat.disconnect();
    unlinkBlocks?.();
    unlinkBlocks = undefined;
    unlinkStack?.();
    unlinkStack = undefined;
  }
  const combat = new Combat(pack, humans);
  let observed = -1;
  let stackKey = "";
  let cue: "blocks" | "attack" | "stack" | undefined;
  // Inspect committed changes even inside an automated batch. Shared-device
  // combat history must only contain information a spectator could see.
  function observe() {
    if (!humans.size || mirror?.draft || observed === submissions) return;
    observed = submissions;
    const audience = humans.size === 1 && viewer !== null ? viewer : "SPECTATOR";
    const battle = combat.observe(engine.getPlayerView(session, audience));
    if (audience === "SPECTATOR") return;
    const entries = demoStack(engine, session, audience);
    const key = entries.length ? JSON.stringify(entries) : "";
    cue = battle ?? (key && key !== stackKey ? "stack" : undefined);
    stackKey = key;
  }
  let activity = "";
  const error = el("p", "error");
  error.role = "alert";
  game.info(title(format) + "  ·  Seed " + seed);
  app.className = "table";
  app.dataset.format = format;
  function leave() {
    stopped = true;
    proposal = undefined;
    window.clearTimeout(timer);
    mirror?.dispose();
    clearView();
    game.restart();
  }
  function clearView() {
    detachLinks();
    disconnect?.();
    disconnect = undefined;
    clearCardPreview();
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
      if (events.length) activity = seat(q.chooser) + " · " + events.join(" · ");
      history.push(
        seat(q.chooser) +
          " · " +
          title(q.choiceType) +
          (events.length ? "  —  " + events.join(", ") : ""),
      );
    }
  }
  function answer(q: PendingChoice, response: Answer, view: View, autoTap = false) {
    if (q.choiceType === "PRIORITY_ACTION" &&
        typeof response === "object" && "initiateCast" in response) {
      const id = "OBJ_" + response.initiateCast.object;
      const source = visible(view).find((c) => c.objectId === id);
      proposal = {
        chooser: q.chooser,
        autoTap,
        name: source && ((source.cardDefId && pack.cards?.[source.cardDefId]?.name) || name(source)),
      };
    }
    mirror!.answer(q, response, record);
    if (mirror!.draft) return;
    const cast = proposal;
    proposal = undefined;
    if (cast?.chooser === q.chooser && (cast.autoTap || clickTap.has(q.chooser)))
      payDroppedSpell(engine, session, cast.chooser, (payment, action) =>
        mirror!.answer(payment, action, record));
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
  function draw(
    q: PendingChoice | null,
    over: GameOver | null,
    hold?: HTMLButtonElement,
    flow?: HTMLElement,
  ) {
    const match = mirror?.draft ?? game;
    const view = match.engine.getPlayerView(match.session, viewer ?? "SPECTATOR");
    clearView();
    const bot = q && !humans.has(q.chooser);
    const rail = el("aside", "rail");
    const entries = demoStack(match.engine, match.session, viewer ?? "SPECTATOR");
    const mat = board(view, pack, humans, format, entries);
    let declaration: HTMLFormElement | undefined;
    if (over) rail.append(finish(over, view.stateHash));
    else if (flow) rail.append(flow);
    else if (q && bot) {
      // A lone human can interrupt a run of passes even between their prompts.
      if (viewer != null && (autoPass.empty.has(viewer) || autoPass.abilities.has(viewer)))
        rail.append(holdButton(viewer));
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
    } else if (q && viewer === q.chooser && view.viewerId === player(q.chooser)) {
      const form: HTMLFormElement = decision(
        q,
        view,
        (response, autoTap = false) => {
          if (!form.isConnected) return;
          try {
            answer(q, response, view, autoTap);
            render();
          } catch (err) {
            if (hold) holdPriority(q.chooser);
            proposal = undefined;
            render();
            error.textContent = String(err);
          }
        },
        pack.cards,
        proposal?.name,
        (response) => form.isConnected && !stopped &&
          match.engine.explainLegality(match.session, q.chooser, {
            requestId: q.requestId,
            response,
          }).legal,
        q.choiceType === "MULLIGAN_DECISION" &&
          choiceAdvice(match.engine, match.session, q.chooser, q.requestId).canMulligan,
      );
      let cancel: HTMLButtonElement | undefined;
      if (mirror?.draft) {
        cancel = button("Cancel cast", () => {
          if (!form.isConnected) return;
          mirror.cancel();
          proposal = undefined;
          render();
        });
        form.append(cancel);
      }
      disconnect = connectBoard(mat, form, cancel);
      if (q.choiceType === "DECLARE_BLOCKERS") declaration = form;
      if (hold) rail.append(hold);
      rail.append(form, preferences(q));
    }
    const readout = combat.decorate(mat, view);
    const actions = declaration?.querySelector(".actions");
    if (actions) actions.before(readout);
    rail.append(error);
    if (!actions) rail.append(readout);
    if (activity) rail.append(el("div", "activity",
      el("h3", "", "Latest event"), el("span", "", activity)));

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
              if (!rail.isConnected || stopped) return;
              if (window.confirm(seat(you) + ", concede this game?")) {
                try {
                  mirror!.concede(you);
                  // The state changed without a submission. Observe it again.
                  observed = -1;
                  proposal = undefined;
                  viewer = null;
                  history.push(seat(you) + " conceded");
                  render();
                } catch (err) {
                  if (hold) {
                    holdPriority(you);
                    render();
                  }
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
            if (rail.isConnected && !stopped && window.confirm("Leave this table?")) leave();
          },
          "quiet",
        ),
      );
    }
    app.dataset.viewer = view.viewerId ?? "SPECTATOR";
    app.append(mat, rail);
    attachLinks(mat);
  }
  let timer = 0;

  // REQ-API-005. Keep one interruptible panel while alternating real bot
  // decisions and ordinary recorded passes for the single human seat.
  function advance(first: PendingChoice, you: Integer, delay: number) {
    const hold = holdButton(you);
    const progress = el("p", "hint", "Advancing to your next decision…");
    const startedAt = submissions;
    let request: PendingChoice | null = first;
    let waiting = false;
    const pause = button("Pause", () => {
      if (stopped || !pause.isConnected) return;
      window.clearTimeout(timer);
      waiting = !waiting;
      pause.textContent = waiting ? "Resume" : "Pause";
      if (waiting) {
        progress.textContent = "Play paused";
        clearCardPreview();
        const view = engine.getPlayerView(session, you);
        const mat = board(view, pack, humans, format, demoStack(engine, session, you));
        detachLinks();
        app.querySelector(".mat")?.replaceWith(mat);
        app.querySelector(".combat-readout")?.replaceWith(combat.decorate(mat, view));
        attachLinks(mat);
      } else schedule();
    });
    const panel = el("section", "flow-status",
      el("div", "eyebrow", "Streamlined play"),
      progress,
      el("div", "row", hold, pause),
    );
    draw(first, null, hold, panel);

    function accepted(step: StepResult, choice: PendingChoice) {
      record(step, choice);
      request = step.gameOver ? null : step.pending;
    }
    function schedule() {
      progress.textContent = "Advancing play · " + (submissions - startedAt) + " decisions";
      timer = window.setTimeout(batch, 40);
    }
    function batch() {
      if (stopped || waiting || !panel.isConnected) return;
      try {
        const start = performance.now();
        for (let i = 0; i < 4; i++) {
          if (!request || mirror!.draft ||
              (humans.has(request.chooser) && !passing(request))) break;
          if (submissions >= 100_000)
            throw new Error("The 100,000 decision safety limit was reached.");
          if (request.chooser === you) mirror!.answer(request, "passPriority", accepted);
          else accepted(mirror!.botStep(), request);
          observe();
          if (cue) return render();
          if (performance.now() - start >= 40) break;
        }
        if (request && !mirror!.draft && (!humans.has(request.chooser) || passing(request)))
          schedule();
        else render();
      } catch (err) {
        holdPriority(you);
        paused = !!request && !humans.has(request.chooser);
        render();
        error.textContent = String(err);
      }
    }
    // Give the player a chance to hold before the first automatic pass.
    timer = window.setTimeout(batch, delay || 350);
  }

  function render() {
    window.clearTimeout(timer);
    if (stopped) return;
    try {
      const match = mirror?.draft ?? game;
      const q = match.engine.getPendingChoice(match.session);
      const over = engine.getGameOver(session);
      if (over) mirror?.dispose();
      if (!mirror?.draft || q?.chooser !== proposal?.chooser || viewer !== q?.chooser)
        proposal = undefined;
      if (!over && !q)
        throw new Error("The engine returned no decision or outcome.");
      observe();
      const notice = cue;
      cue = undefined;
      if (!over && q && viewer !== null && notice === "blocks") {
        const you = viewer;
        const hold = button("Hold priority", () => {
          if (!hold.isConnected || stopped) return;
          holdPriority(you);
          hold.disabled = true;
          message.textContent = "Automatic passes off. Continue to see the next decision.";
        });
        const proceed = button("Continue combat", () => {
          if (proceed.isConnected && !stopped) render();
        }, "primary");
        const message = el("p", "hint", "Check the numbered pairs before damage. You can still respond at priority.");
        draw(q, null, hold, el("section", "combat-pause",
          el("div", "eyebrow", "Blocks declared"), message, proceed, hold));
        return;
      }
      const delay = notice ? 1800 : 0;
      if (!over && q && !mirror?.draft && !paused && solo !== null && viewer === solo &&
          (autoPass.empty.has(solo) || autoPass.abilities.has(solo)) &&
          (!humans.has(q.chooser) || passing(q))) {
        advance(q, solo, delay);
        return;
      }
      // REQ-API-005. Submit an ordinary recorded pass without revealing
      // another hand or asking for a private handoff just to pass.
      if (!over && !mirror?.draft && q && humans.has(q.chooser) && passing(q)) {
        const hold = holdButton(q.chooser);
        if (viewer !== q.chooser) {
          viewer = null;
          clearView();
          delete app.dataset.viewer;
          app.append(el("section", "panel handoff",
            el("h2", "", seat(q.chooser) + " is passing"),
            hold,
          ));
        } else {
          draw(q, null, hold);
        }
        timer = window.setTimeout(() => {
          // A new render detaches this prompt, even if its seat still auto-passes.
          if (stopped || !hold.isConnected || !passing(q)) return;
          try {
            if (submissions >= 100_000)
              throw new Error("The 100,000 decision safety limit was reached.");
            mirror!.answer(q, "passPriority", record);
            render();
          } catch (err) {
            holdPriority(q.chooser);
            render();
            if (viewer === q.chooser) error.textContent = String(err);
          }
        }, delay || 500);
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
              const step = mirror ? mirror.botStep() : engine.demoBotStep(session, seed);
              record(step, request);
              request = step.pending;
              observe();
              if (cue || step.gameOver || performance.now() - started > 65) break;
            }
            render();
          } catch (err) {
            paused = true;
            render();
            error.textContent = String(err);
          }
        },
        delay || (fast ? 0 : 300),
      );
    } catch (err) {
      mirror?.dispose();
      proposal = undefined;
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
