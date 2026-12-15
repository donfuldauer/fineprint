// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { test, expect } from "@playwright/test";
import { runInNewContext } from "node:vm";
import { build } from "vite";

// Count actual restores and accepted inputs instead of measuring elapsed time.
// Each engine has its own bot sequence, intentionally absent from the snapshot.
let CastMirror;
const instances = [];
const restores = [];
const seed = 42;
const database = new Uint8Array([17]);

class Engine {
  history = [];
  bot = 0;
  freed = false;

  constructor() {
    this.session = instances.push(this);
  }

  registerCardDatabase(bytes) {
    expect(bytes).toEqual(database);
    return { rejected: [] };
  }

  check(session) {
    expect(this.freed).toBe(false);
    expect(session).toBe(this.session);
  }

  serializeState(session) {
    this.check(session);
    return new TextEncoder().encode(JSON.stringify(this.history));
  }

  deserializeState(bytes) {
    this.history = JSON.parse(new TextDecoder().decode(bytes));
    restores.push(this.history.length);
    return this.session;
  }

  getPendingChoice(session) {
    this.check(session);
    return {
      requestId: this.history.length + 1, chooser: 1, hidden: false,
      choiceType: this.history.at(-1)?.initiateCast ? "CHOOSE_TARGETS" : "PRIORITY_ACTION",
    };
  }

  accept(session, input) {
    this.check(session);
    this.history.push(input);
    return { events: [], gameOver: null, pending: this.getPendingChoice(session) };
  }

  submitAction(session, player, action) {
    expect(action.requestId).toBe(this.history.length + 1);
    expect(player).toBe(1);
    if (this.reject || this.rejectId === action.requestId) throw new Error("rejected");
    return this.accept(session, action.response);
  }

  demoBotStep(session, matchSeed) {
    expect(matchSeed).toBe(seed);
    return this.accept(session, { bot: ++this.bot });
  }

  concede(session, player) {
    return this.accept(session, { concede: player });
  }

  free() {
    expect(this.freed).toBe(false);
    this.freed = true;
  }
}

test.beforeAll(async () => {
  // Isolate the production coordinator behind the same synchronous binding API.
  const bundle = await build({
    configFile: false, publicDir: false, logLevel: "error",
    build: {
      write: false, minify: false,
      lib: { entry: "src/cast.ts", formats: ["iife"], name: "Cast" },
      rolldownOptions: {
        external: ["@fineprint/wasm"],
        output: { globals: { "@fineprint/wasm": "binding" } },
      },
    },
  });
  const { output } = Array.isArray(bundle) ? bundle[0] : bundle;
  CastMirror = runInNewContext(output[0].code + "\nCast.CastMirror", {
    binding: { RulesEngine: Engine },
  });
});

const cast = (object) => ({ initiateCast: { object, face_index: 0, cast_mode: "normal" } });
const target = { selectTargets: { targets: [[{ player: 2 }]] } };

function match() {
  instances.length = restores.length = 0;
  const live = new Engine();
  const controller = new CastMirror(live, live.session, database, seed);
  const recorded = [];
  function answer(response) {
    const current = controller.draft?.engine ?? live;
    controller.answer(current.getPendingChoice(current.session), response,
      (_, q) => recorded.push(q.requestId));
  }
  return { live, controller, answer, recorded };
}

test("REQ-CAST-001 REQ-API-005 · late casts reuse one trial and commit each response once", () => {
  const { live, controller, answer, recorded } = match();
  const trial = instances[1];
  expect(trial).toBeDefined();
  const expected = [];
  for (let i = 1; i <= 64; i++) {
    answer("passPriority");
    controller.botStep();
    expected.push("passPriority", { bot: i });
  }
  for (const object of [17, 18]) {
    answer(cast(object));
    expect(controller.draft.engine).toBe(trial);
    expect(live.history).toEqual(expected);
    expect(trial.history).toEqual([...expected, cast(object)]);
    answer(target);
    expected.push(cast(object), target);
    expect(live.history).toEqual(expected);
    expect(trial.history).toEqual(expected);
  }
  expect(recorded).toEqual(expected.flatMap((step, i) => step.bot ? [] : [i + 1]));
  controller.concede(2);
  expect(live.history.at(-1)).toEqual({ concede: 2 });
  expect(trial.history).toEqual(live.history);
  expect(restores).toEqual([0]);
  expect(instances).toHaveLength(2);
  controller.dispose();
  expect(instances.filter((engine) => !engine.freed)).toEqual([live]);
});

test("REQ-CAST-001 REQ-NET-003 · cancel discards trial and retry preserves bot order", () => {
  const { live, controller, answer, recorded } = match();
  controller.botStep();
  answer(cast(17));
  const discarded = controller.draft.engine;
  controller.cancel();
  expect(discarded.freed).toBe(true);
  expect(live.history).toEqual([{ bot: 1 }]);
  expect(recorded).toEqual([]);
  controller.botStep();
  answer(cast(18));
  expect(controller.draft.engine).not.toBe(discarded);
  answer(target);
  controller.botStep();
  expect(live.history).toEqual([{ bot: 1 }, { bot: 2 }, cast(18), target, { bot: 3 }]);
  expect(recorded).toEqual([3, 4]);
  controller.dispose();
  expect(instances.filter((engine) => !engine.freed)).toEqual([live]);
});

test("REQ-NFR-003 REQ-CAST-001 · detect same-request drift and isolate mirror errors", () => {
  const { live, controller, answer } = match();
  const trial = instances[1];
  controller.botStep();
  // Byte mismatch with identical choice type and request ID.
  trial.history[0] = { bot: 9 };
  answer(cast(17));
  expect(trial.freed).toBe(true);
  expect(controller.draft.engine.history).toEqual([{ bot: 1 }, cast(17)]);
  answer(target);
  expect(live.history).toEqual([{ bot: 1 }, cast(17), target]);
  controller.dispose();

  const next = match();
  const broken = instances[1];
  next.live.reject = true;
  expect(() => next.answer("passPriority")).toThrow("rejected");
  expect(broken.history).toEqual([]);
  next.live.reject = false;
  broken.reject = true;
  next.answer("passPriority");
  expect(broken.freed).toBe(true);
  expect(next.live.history).toEqual(["passPriority"]);
  expect(next.recorded).toEqual([1]);
  next.controller.dispose();
  expect(instances.filter((engine) => !engine.freed)).toEqual([next.live]);
});

test("REQ-CAST-001 · a partial live commit invalidates the trial without repeating accepted inputs", () => {
  const { live, controller, answer, recorded } = match();
  answer(cast(17));
  const trial = controller.draft.engine;
  live.rejectId = 2;
  expect(() => answer(target)).toThrow("rejected");
  expect(trial.freed).toBe(true);
  expect(controller.draft).toBeFalsy();
  expect(live.history).toEqual([cast(17)]);
  expect(recorded).toEqual([1]);
  live.rejectId = undefined;
  answer(target);
  expect(live.history).toEqual([cast(17), target]);
  expect(recorded).toEqual([1, 2]);
  controller.dispose();
  expect(instances.filter((engine) => !engine.freed)).toEqual([live]);
});
