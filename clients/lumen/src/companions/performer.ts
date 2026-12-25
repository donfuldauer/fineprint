// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import {
  Color, Group, MathUtils, Matrix4, Mesh, SkinnedMesh, Sphere, Vector2, Vector3, type BufferGeometry, type Material, type Object3D,
} from "three";
import type { Companion, CompanionId, Emote, Sound, SfxName, StageContext, StageEvent } from "../contracts";
import { perform, rest, SCRIPT, type Performance, type Pose } from "./acting";
import { ambience, Ground, studio, type EyeUniforms } from "./materials";
import { MOTE, Motes, type Emission, type Mote } from "./motes";
import { Spring, type Rig } from "./rig";
import { random } from "./sculpt";

const { damp, clamp } = MathUtils;
const SIGNS: Record<string, { kind: Mote; color: number }> = {
  hello: { kind: "heart", color: 0xff5c7a }, bang: { kind: "bang", color: 0xffc24a }, query: { kind: "query", color: 0x7cc4ff },
  note: { kind: "note", color: 0xffa24d }, heart: { kind: "heart", color: 0xff5c7a }, spiral: { kind: "spiral", color: 0xb7a3e0 },
};
let born = 0;
interface Playing { act: Performance; t: number; weight: number; leaving: boolean; name: string }

/** Pitch of the voice, height of the signs, and what the ground glows with. */
export interface Temper {
  pitch: number;
  signY: number;
  glow: Color;
  glowAmount: number;
  /** Seconds between fidgets. */
  patience: number;
  breath: number;
}

/**
 * Everything the four share: the clock, the layers of acting (breath, gaze, fidgets,
 * performances, mood), pokes, reactions, sound and specks. Characters pose their bones.
 */
export abstract class Performer implements Companion {
  readonly group = new Group();
  protected readonly time = { value: 0 };
  /** Ready-made uniforms for the character's shaders. */
  protected readonly shared: Record<string, { value: any }>;
  protected readonly motes: Motes;
  protected readonly ground: Ground;
  protected readonly rand: () => number;
  protected acts: Record<Emote, Performance> = SCRIPT;
  /** Small idle performances. */
  protected fidgets: Performance[] = [];
  /** Answers to one, two, three ... quick pokes. */
  protected pokes: Performance[] = [];
  protected eyes?: EyeUniforms;
  /** How far the pupils travel. */
  protected gazeReach = new Vector2(0.3, 0.26);
  protected headReach = new Vector2(0.95, 0.5);
  private playing: Playing[] = [];
  private readonly studio: ReturnType<typeof studio>;
  private readonly owned: { dispose(): void }[] = [];
  private lit: { envMapIntensity: number; userData: { env?: number } }[] = [];
  private goal: Vector3 | null = null;
  private glance: { at: Vector3; until: number } | null = null;
  private wander = new Vector2();
  private nextWander = 0;
  private head = new Vector2();
  private eye = new Vector2();
  private nextBlink: number;
  private blink = 9;
  private nextFidget: number;
  private poked = { count: 0, last: -9 };
  private spoke = -9;
  private place = new Vector3();
  private spirits = 0;
  private flinch = { x: new Spring(0, 220, 15), z: new Spring(0, 220, 15), squash: new Spring(0, 320, 14) };
  private lastAmbience = -1;
  protected readonly v = new Vector3();
  private readonly w = new Vector3();

  constructor(
    readonly id: CompanionId, protected readonly ctx: StageContext, private readonly sound: Sound,
    protected readonly rig: Rig, protected readonly temper: Temper,
  ) {
    this.rand = random([...id].reduce((a, c) => a * 31 + c.charCodeAt(0), 7) + 977 * born++);
    this.nextBlink = 0.8 + this.rand() * 2.5;
    this.nextFidget = 3 + this.rand() * temper.patience;
    this.studio = studio(ctx.renderer);
    this.shared = {
      uTime: this.time, uRim: { value: new Color(0.3, 0.3, 0.4) }, uTint: { value: 1 }, uPower: { value: 0 },
      uMouth: { value: new Vector2(0.25, 0) },
    };
    this.motes = new Motes(Math.max(24, Math.round(130 * Math.min(1, ctx.quality.particles + 0.2))), this.rand);
    this.ground = new Ground(1.35, temper.glow.clone());
    this.group.add(this.ground.mesh, this.motes.points);
    this.owned.push(this.motes, this.ground, this.studio.texture && { dispose: () => this.studio.release() });
    this.group.name = "companion-" + id;
  }

  /** Registers a mesh. It is skinned, or it hangs on the bone `on`. */
  protected mount(geometry: BufferGeometry, material: Material, o: { skin?: boolean; on?: Object3D; shadow?: boolean; env?: number }) {
    const env = material as Material & { envMap?: unknown; envMapIntensity: number };
    if ("envMap" in env) {
      env.envMap = this.studio.texture;
      env.userData.env = o.env ?? 0.6;
      this.lit.push(env as Material & { envMapIntensity: number });
    }
    const skeleton = this.skeleton();
    let mesh: Mesh;
    if (o.skin) {
      const skinned = new SkinnedMesh(geometry, material);
      this.group.add(skinned);
      skinned.bind(skeleton, new Matrix4());
      skinned.boundingSphere = new Sphere(new Vector3(0, 0.9, 0), 2.2);
      mesh = skinned;
    } else mesh = new Mesh(geometry, material);
    mesh.castShadow = o.shadow ?? true;
    mesh.receiveShadow = o.shadow ?? true;
    if (o.on) o.on.add(mesh);
    this.owned.push(geometry, material);
    return mesh;
  }
  private bonesOf?: ReturnType<Rig["skeleton"]>;
  private skeleton() {
    if (!this.bonesOf) {
      this.group.add(this.rig.bones[0]);
      this.bonesOf = this.rig.skeleton();
      this.owned.push(this.bonesOf);
    }
    return this.bonesOf;
  }
  protected own(item: { dispose(): void }) {
    this.owned.push(item);
  }

  /* ------------------------------------------------------- character --- */

  /** Applies the pose to bones and uniforms. */
  protected abstract pose(p: Pose, dt: number, t: number): void;
  /** Ambient specks. */
  protected abstract shed(p: Pose, dt: number, t: number): void;
  /** Handles names the base does not know. */
  protected cue(_name: string): void {}
  /** The burst of joy. */
  protected abstract burst(power: number): void;

  /* ------------------------------------------------------------- api --- */

  emote(kind: Emote) {
    this.play(this.acts[kind], kind);
    if (kind === "win" || kind === "cheer") this.spirits = Math.max(this.spirits, 0.6);
    if (kind === "lose") this.spirits = -1;
  }

  poke() {
    const now = this.time.value;
    this.poked.count = now - this.poked.last < 2.6 ? this.poked.count + 1 : 1;
    this.poked.last = now;
    const i = Math.min(this.poked.count, this.pokes.length) - 1;
    this.flinch.squash.v += 3.2;
    this.flinch.x.v += (this.rand() - 0.5) * 1.6;
    if (i < 0) return;
    // The finale plays out before the next poke counts.
    if (this.playing.some((p) => p.name === "finale" && !p.leaving && p.t < p.act.seconds * 0.85)) return;
    const last = i === this.pokes.length - 1;
    this.play(this.pokes[i], last ? "finale" : "poke");
    if (last) this.poked.count = 0;
  }

  lookAt(target: Vector3 | null) {
    this.goal = target ? (this.goal ?? new Vector3()).copy(target) : null;
  }

  react(event: StageEvent) {
    this.group.getWorldPosition(this.place);
    // Events speak for the player at the bottom. Across the table their joy is my sorrow.
    const across = this.place.z < -0.5;
    const mine = "mine" in event ? event.mine !== across : false;
    const calm = !this.playing.some((p) => !p.leaving && p.t < p.act.seconds * 0.7 && p.name !== "fidget");
    switch (event.type) {
      case "turn":
        if (mine && calm) this.play(TURN, "turn");
        break;
      case "cast":
        this.look(new Vector3(0, 1.2, across ? -2 : 2), 0.9);
        break;
      case "enter":
        this.look(event.at, 1.3);
        if (event.signature) {
          this.after(0.9, () => this.emote(mine ? "cheer" : "gasp"));
        } else if (mine && calm && this.rand() < 0.45) this.play(NOD, "nod");
        break;
      case "attack":
        this.look(new Vector3(0, 0.3, 0), 1.2);
        if (calm) this.play(mine ? CHARGE : BRACE, "attack");
        break;
      case "impact": {
        this.look(event.at, 0.8);
        const near = 1 / (1 + this.place.distanceTo(event.at) * 0.12);
        const force = clamp(event.power / 5, 0.25, 1.5) * near;
        this.recoil(event.at, force);
        if (event.power >= 5 && calm) this.emote(mine ? "cheer" : "gasp");
        break;
      }
      case "death":
        this.look(event.at, 1);
        this.spirits = clamp(this.spirits + (mine ? -0.22 : 0.12), -1, 1);
        if (calm) this.play(mine ? WINCE : SMIRK, "death");
        break;
      case "life":
        if (!mine) {
          if (event.delta <= -4 && calm) this.emote("cheer");
          else if (event.delta < 0 && calm) this.play(SMIRK, "smirk");
        } else if (event.delta < 0) {
          this.spirits = clamp(this.spirits + event.delta * 0.09, -1, 1);
          this.recoil(event.at, clamp(-event.delta / 4, 0.4, 1.4));
          if (event.delta <= -5) this.emote("sad");
          else if (calm) this.play(WINCE, "wince");
        } else if (event.delta > 0) {
          this.spirits = clamp(this.spirits + event.delta * 0.08, -1, 1);
          if (calm) this.play(event.delta >= 4 ? this.acts.cheer : GLAD, "glad");
        }
        break;
      case "sweep":
        this.look(event.at, 1.6);
        this.play(DUCK, "duck");
        this.recoil(event.at, 1.4);
        break;
      case "gameover":
        this.emote(event.won === null ? "think" : event.won !== across ? "win" : "lose");
        break;
    }
  }

  /* -------------------------------------------------------- plumbing --- */

  private later: { t: number; run(): void }[] = [];
  protected after(seconds: number, run: () => void) {
    this.later.push({ t: this.time.value + seconds, run });
  }

  protected look(at: Vector3, seconds: number) {
    this.glance = { at: at.clone(), until: this.time.value + seconds };
  }

  private recoil(from: Vector3, force: number) {
    this.group.worldToLocal(this.v.copy(from));
    const l = Math.hypot(this.v.x, this.v.z) || 1, f = this.ctx.reducedMotion ? 0.4 : 1;
    this.flinch.x.v -= (this.v.x / l) * force * 4.5 * f;
    this.flinch.z.v -= (this.v.z / l) * force * 4.5 * f;
    this.flinch.squash.v += force * 4.2 * f;
    this.blink = Math.min(this.blink, 0);
  }

  protected play(act: Performance, name: string) {
    for (const p of this.playing) p.leaving = true;
    this.playing.push({ act, t: 0, weight: 0, leaving: false, name });
    if (this.playing.length > 3) this.playing.shift();
    this.nextFidget = this.time.value + act.seconds + this.temper.patience * (0.7 + this.rand() * 0.8);
  }

  protected say(name: SfxName, gain = 1, pitch = 1) {
    this.group.getWorldPosition(this.v);
    this.sound.sfx(name, { pan: clamp(this.v.x / 12, -0.8, 0.8), gain, pitch: pitch * this.temper.pitch * (0.96 + this.rand() * 0.08) });
  }

  /** Moves `into` to a point of a bone, in group space. The bone poses of the last frame are used. */
  protected spot(bone: string, x: number, y: number, z: number, into = new Vector3()): Vector3 {
    return this.group.worldToLocal(this.rig.get(bone).localToWorld(into.set(x, y, z)));
  }

  protected emit(e: Emission) {
    this.motes.emit(e);
  }

  protected sign(kind: Mote, color: number, size = 0.52) {
    const { signY } = this.temper;
    this.emit({
      kind, at: this.w.set(kind === "spiral" ? 0 : 0.34, signY, 0.12), color: new Color(color), size, life: 1.35, sign: true,
      velocity: new Vector3(0.05, 0.1, 0), lift: 0,
    });
  }

  private handle(name: string) {
    const [kind, what] = name.split(".");
    if (kind === "voice") {
      if (this.time.value - this.spoke < 0.22) return;
      this.spoke = this.time.value;
      this.say(("companion." + what) as SfxName, 0.8);
    } else if (kind === "sign") {
      const s = SIGNS[what];
      if (s && s.kind in MOTE) this.sign(s.kind, s.color);
    } else if (kind === "burst") this.burst(1);
    else if (kind === "land") {
      this.dust(10);
      this.say("land.C", 0.25, 1.4);
    } else if (kind === "tear") {
      const side = this.rand() < 0.5 ? -1 : 1;
      this.spot("head", side * 0.2, 0.05, 0.4, this.w);
      this.emit({ kind: "drop", at: this.w, color: new Color(0x7fd0ff), size: 0.15, life: 0.9, lift: -2.6, velocity: new Vector3(side * 0.25, 0.35, 0.3) });
    } else this.cue(name);
  }

  protected dust(n: number) {
    for (let i = 0; i < n; i++) {
      const a = (i / n) * Math.PI * 2 + this.rand();
      this.emit({
        kind: "puff", at: this.w.set(Math.cos(a) * 0.3, 0.06, Math.sin(a) * 0.3), color: new Color(0.42, 0.37, 0.33), size: 0.2 + this.rand() * 0.14,
        life: 0.5 + this.rand() * 0.3, velocity: new Vector3(Math.cos(a) * 1.1, 0.25 + this.rand() * 0.3, Math.sin(a) * 1.1), drag: 4,
      });
    }
  }

  update(dt: number, _t: number) {
    // Own clock: a companion that is loaded late still starts at the beginning.
    const t = (this.time.value += dt);
    for (const l of this.later) if (l.t <= t) l.run();
    this.later = this.later.filter((l) => l.t > t);

    const p = rest();
    const { ctx, temper } = this;
    // Breath: the chest leads, the head follows.
    const b = Math.sin(t * temper.breath);
    p.squash += -b * 0.016;
    p.nod += Math.sin(t * temper.breath - 0.7) * 0.018;
    p.sway += Math.sin(t * 0.63) * 0.014;
    p.tilt += Math.sin(t * 0.47 + 1) * 0.022;
    p.smile += 0.35 + this.spirits * 0.5;

    // Mood fades over a minute. A low one shows in ears, lids and light.
    this.spirits = damp(this.spirits, 0, 0.035, dt);
    const low = Math.max(0, -this.spirits), high = Math.max(0, this.spirits);
    p.ears += -low * 0.75 + high * 0.25;
    p.lid += low * 0.24;
    p.anger -= low * 0.5;
    p.nod += low * 0.1;
    p.glow += -low * 0.45 + high * 0.2;
    p.wag += high * 0.4;

    if (!this.playing.length && t > this.nextFidget && this.fidgets.length) {
      this.play(this.fidgets[Math.floor(this.rand() * this.fidgets.length)], "fidget");
    }
    for (const a of this.playing) {
      const before = a.t;
      a.t += dt;
      a.weight = clamp(a.weight + (a.leaving ? -dt / 0.16 : dt / 0.07), 0, 1);
      if (!a.leaving) for (const [at, name] of a.act.cues ?? []) if (at >= before && at < a.t) this.handle(name);
      perform(a.act, a.t, p, a.weight);
    }
    this.playing = this.playing.filter((a) => a.t < a.act.seconds && !(a.leaving && a.weight <= 0));

    this.gaze(p, dt, t);

    // Blinks, sometimes twice.
    if (p.lid < -0.1) this.nextBlink = Math.max(this.nextBlink, t + 0.3);
    if (t > this.nextBlink) {
      this.blink = 0;
      this.nextBlink = t + (this.rand() < 0.2 ? 0.28 : 1.8 + this.rand() * 3.4);
    }
    this.blink += dt;
    const shut = this.blink < 0.07 ? this.blink / 0.07 : this.blink < 0.1 ? 1 : Math.max(0, 1 - (this.blink - 0.1) / 0.11);
    p.lid = Math.max(p.lid, p.lid + (1 - p.lid) * shut);

    p.x += this.flinch.x.step(0, dt) * 0.12;
    p.z += this.flinch.z.step(0, dt) * 0.12;
    p.sway -= this.flinch.x.x * 0.2;
    p.lean += this.flinch.z.x * 0.2;
    p.squash += clamp(this.flinch.squash.step(0, dt), -0.4, 0.8) * 0.28;
    if (ctx.reducedMotion) {
      p.y *= 0.25;
      p.spin = 0;
      p.x *= 0.3;
    }

    // The table camera looks down: a deep bow would hide the face.
    if (p.nod > 0) p.nod *= 0.62;

    if (this.eyes) {
      this.eyes.uLook.value.set(p.eyeX, p.eyeY);
      const l = this.eyes.uLids.value;
      l.x = clamp(p.lid, -0.3, 1);
      l.y = clamp(p.low, -0.2, 1);
      l.z = clamp(p.anger, -1.2, 1.2);
      l.w = clamp(p.happy, 0, 1);
      this.eyes.uPupil.value = p.pupil;
    }
    this.shared.uPower.value = clamp(p.glow, -1, 1.6);
    this.shared.uMouth.value.set(clamp(p.smile, -1.2, 1.2), clamp(p.open, 0, 1.1));
    this.measure(p, dt);
    this.rig.reset();
    this.pose(p, dt, t);
    this.shed(p, dt, t);
    this.motes.update(dt, t);
    this.ground.set(Math.max(0, p.y) + this.hover, temper.glow, temper.glowAmount * (1 + 0.5 * this.shared.uPower.value) * (1 + 0.06 * Math.sin(t * 9) + 0.05 * Math.sin(t * 23)));
    this.ground.mesh.position.x = p.x;
    this.ground.mesh.position.z = p.z;
    if (t - this.lastAmbience > 1 || this.lastAmbience < 0) {
      this.lastAmbience = t;
      const k = ambience(ctx.scene);
      for (const m of this.lit) m.envMapIntensity = (m.userData.env ?? 0.6) * k;
      this.shared.uTint.value = k;
    }
  }
  /** Height at which the body floats. */
  protected hover = 0;
  /** How fast the big channels move, for ears, tails and everything that lags behind. */
  protected readonly rate = { x: 0, y: 0, turn: 0, sway: 0, lean: 0 };
  private last = { x: 0, y: 0, turn: 0, sway: 0, lean: 0 };
  private measure(p: Pose, dt: number) {
    if (dt <= 0) return;
    for (const k of ["x", "y", "turn", "sway", "lean"] as const) {
      this.rate[k] = damp(this.rate[k], clamp((p[k] - this.last[k]) / dt, -8, 8), 30, dt);
      this.last[k] = p[k];
    }
  }

  /** Eyes jump, the head follows, and then the eyes come back to the middle. */
  private gaze(p: Pose, dt: number, t: number) {
    if (this.glance && t > this.glance.until) this.glance = null;
    const target = this.glance?.at ?? this.goal;
    let yaw: number, pitch: number;
    if (!target && t > this.nextWander) {
      this.nextWander = t + 1.1 + this.rand() * 2.8;
      // Often back to the visitor, otherwise somewhere around.
      if (this.rand() < 0.45) this.wander.set(NaN, 0);
      else this.wander.set((this.rand() - 0.5) * 1.5, (this.rand() - 0.45) * 0.55);
    }
    const at = target ?? (Number.isNaN(this.wander.x) ? this.ctx.camera.position : null);
    if (at) {
      this.group.worldToLocal(this.v.copy(at));
      const y = this.v.y - this.rig.at("head")[1] - 0.1;
      yaw = Math.atan2(this.v.x, Math.max(this.v.z, -0.2 * Math.abs(this.v.x)));
      pitch = Math.atan2(y, Math.hypot(this.v.x, this.v.z));
    } else [yaw, pitch] = [this.wander.x, this.wander.y];
    yaw = clamp(yaw, -1.5, 1.5);
    pitch = clamp(pitch, -0.8, 0.85);
    const free = 1 - clamp(p.hold, 0, 1);
    const hx = clamp(yaw * 0.72, -this.headReach.x, this.headReach.x), hy = clamp(pitch * 0.7, -this.headReach.y, this.headReach.y);
    this.head.x = damp(this.head.x, hx * free, 5.5, dt);
    this.head.y = damp(this.head.y, hy * free, 5.5, dt);
    const ex = clamp((yaw - this.head.x) * 0.55, -this.gazeReach.x, this.gazeReach.x) * free;
    const ey = clamp((pitch - this.head.y) * 0.55, -this.gazeReach.y, this.gazeReach.y) * free;
    this.eye.x = damp(this.eye.x, ex, 22, dt);
    this.eye.y = damp(this.eye.y, ey, 22, dt);
    p.turn += this.head.x;
    p.nod -= this.head.y;
    p.tilt += this.head.x * 0.1;
    p.eyeX = clamp(p.eyeX + this.eye.x, -0.36, 0.36);
    p.eyeY = clamp(p.eyeY + this.eye.y, -0.34, 0.34);
  }

  dispose() {
    this.group.removeFromParent();
    this.ctx.remove(this);
    for (const o of this.owned.splice(0)) o.dispose();
  }
}

/* ------------------------------------------------------ small answers --- */

const TURN: Performance = {
  seconds: 1.1,
  tracks: {
    squash: [[0, 0], [0.1, 0.1], [0.24, -0.12], [0.5, 0.03], [0.8, 0]], y: [[0.1, 0], [0.24, 0.07, "o"], [0.38, 0, "i"]],
    ears: [[0, 0], [0.2, 1.1, "b"], [0.8, 0.6], [1.1, 0]], smile: [[0, 0], [0.2, 0.6], [0.9, 0.5], [1.1, 0]],
    glow: [[0, 0], [0.2, 0.6], [1.1, 0]], armL: [[0.05, 0], [0.25, 0.35, "b"], [0.6, 0]], armR: [[0.05, 0], [0.25, 0.35, "b"], [0.6, 0]],
    lid: [[0, 0], [0.15, -0.2], [0.8, 0]], special: [[0, 0], [0.3, 0.5], [1.1, 0]],
  },
  cues: [[0.12, "voice.chirp"]],
};
const NOD: Performance = {
  seconds: 0.9,
  tracks: { nod: [[0, 0], [0.18, 0.2], [0.36, -0.06], [0.54, 0.14], [0.85, 0]], happy: [[0.1, 0], [0.2, 1], [0.6, 1], [0.7, 0]], smile: [[0, 0], [0.2, 0.7], [0.9, 0]], wag: [[0, 0], [0.2, 0.9], [0.9, 0]], ears: [[0, 0], [0.2, 0.5], [0.9, 0]] },
};
const CHARGE: Performance = {
  seconds: 1.2,
  tracks: {
    lean: [[0, 0], [0.16, -0.12], [0.34, 0.3, "b"], [0.8, 0.2], [1.2, 0]], z: [[0.16, 0], [0.34, 0.1, "o"], [0.8, 0.08], [1.2, 0]], anger: [[0, 0], [0.12, 0.9], [0.9, 0.8], [1.2, 0]], lid: [[0, 0], [0.12, 0.2], [0.9, 0.2], [1.2, 0]],
    ears: [[0, 0], [0.2, -0.6], [0.9, -0.4], [1.2, 0]], armR: [[0.1, 0], [0.34, 0.95, "b"], [0.8, 0.8], [1.15, 0]], glow: [[0, 0], [0.3, 1], [1.2, 0]], open: [[0.15, 0], [0.3, 0.7], [0.6, 0]], smile: [[0, 0], [0.2, 0.5], [1.2, 0]], tail: [[0, 0], [0.3, 1], [1.2, 0]], special: [[0, 0], [0.34, 0.8, "b"], [1.2, 0]],
  },
  cues: [[0.2, "voice.chirp"]],
};
const BRACE: Performance = {
  seconds: 1.3,
  tracks: { squash: [[0, 0], [0.2, 0.13], [0.9, 0.11], [1.3, 0]], lean: [[0, 0], [0.2, -0.1], [0.9, -0.1], [1.3, 0]], ears: [[0, 0], [0.2, -0.7], [0.9, -0.6], [1.3, 0]], lid: [[0, 0], [0.15, -0.2], [0.9, -0.1], [1.2, 0]], armL: [[0.05, 0], [0.25, 0.45], [0.9, 0.4], [1.3, 0]], armR: [[0.05, 0], [0.25, 0.45], [0.9, 0.4], [1.3, 0]], anger: [[0, 0], [0.2, -0.5], [1.2, 0]], smile: [[0, 0], [0.2, -0.9], [1.3, 0]], tail: [[0, 0], [0.3, -0.5], [1.3, 0]] },
};
const WINCE: Performance = {
  seconds: 1.3,
  tracks: { lid: [[0, 0], [0.07, 0.9], [0.32, 0.9], [0.5, 0.3], [1.2, 0]], low: [[0, 0], [0.07, 0.6], [0.32, 0.6], [0.5, 0]], anger: [[0, 0], [0.1, -1], [1.1, -0.7], [1.3, 0]], tilt: [[0, 0], [0.12, 0.16], [0.9, 0.08], [1.3, 0]], nod: [[0, 0], [0.12, 0.2], [0.9, 0.12], [1.3, 0]], ears: [[0, 0], [0.12, -1], [0.9, -0.7], [1.3, 0]], smile: [[0, 0], [0.1, -1.2], [1, -1], [1.3, 0]], glow: [[0, 0], [0.15, -0.6], [1.3, 0]], tail: [[0, 0], [0.2, -0.6], [1.3, 0]] },
  cues: [[0.05, "voice.sad"]],
};
const SMIRK: Performance = {
  seconds: 1.2,
  tracks: { lid: [[0, 0], [0.2, 0.36], [0.9, 0.36], [1.1, 0]], anger: [[0, 0], [0.2, 0.4], [0.9, 0.4], [1.2, 0]], smile: [[0, 0], [0.2, 0.8], [0.9, 0.8], [1.2, 0]], tilt: [[0, 0], [0.25, -0.14, "b"], [0.9, -0.12], [1.2, 0]], wag: [[0, 0], [0.2, 0.8], [0.9, 0.8], [1.2, 0]], ears: [[0, 0], [0.2, 0.5], [1.2, 0]] },
};
const GLAD: Performance = {
  seconds: 1.4,
  tracks: { squash: [[0, 0], [0.12, 0.1], [0.3, -0.12], [0.55, 0.06], [0.8, 0]], happy: [[0.1, 0], [0.22, 1], [1, 1], [1.15, 0]], smile: [[0, 0], [0.2, 0.9], [1.1, 0.8], [1.4, 0]], glow: [[0, 0], [0.3, 0.9], [1.4, 0]], ears: [[0, 0], [0.25, 0.9, "b"], [1.4, 0]], wag: [[0, 0], [0.2, 1.2], [1.1, 1.2], [1.4, 0]], sway: [[0.2, 0], [0.45, 0.1], [0.7, -0.1], [0.95, 0.08], [1.3, 0]], special: [[0, 0], [0.4, 0.8, "b"], [1.4, 0]] },
  cues: [[0.15, "voice.happy"], [0.3, "sign.heart"]],
};
const DUCK: Performance = {
  seconds: 2.2,
  tracks: { squash: [[0, 0], [0.14, -0.1], [0.32, 0.34, "o"], [1.2, 0.3], [1.6, -0.06], [1.9, 0]], lean: [[0, 0], [0.32, 0.16], [1.2, 0.14], [1.7, 0]], nod: [[0, 0], [0.32, 0.36], [1.1, 0.32], [1.5, -0.1], [2, 0]], ears: [[0, 0], [0.1, 1], [0.32, -1.3], [1.2, -1.2], [1.6, 0.5], [2.2, 0]], armL: [[0.1, 0], [0.32, 0.9], [1.2, 0.85], [1.7, 0]], armR: [[0.1, 0], [0.32, 0.9], [1.2, 0.85], [1.7, 0]], lid: [[0, 0], [0.08, -0.3], [0.2, -0.3], [0.32, 1], [1.05, 1], [1.2, 0.4], [1.5, -0.2], [2, 0]], low: [[0.2, 0], [0.32, 0.5], [1.05, 0.5], [1.2, 0]], smile: [[0, 0], [0.2, -1], [1.7, -0.6], [2.2, 0]], tail: [[0, 0], [0.3, -1], [1.4, -0.8], [2.1, 0]], glow: [[0, 0], [0.3, -0.7], [1.3, -0.4], [2.2, 0]], hold: [[0, 0], [0.3, 1], [1.2, 1], [1.5, 0]] },
  extra(p, t) { if (t > 0.35 && t < 1.2) p.x += Math.sin(t * 58) * 0.009; },
  cues: [[0.05, "voice.surprise"]],
};
