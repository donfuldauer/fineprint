// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// The web half of lab/stage.tscn, to measure both stages against each other. Copy it to
// clients/lumen/src/lab/stage.lab.ts, don't commit it there, and run there:
//   node tools/shot.mjs "m=stage&mood=neon&q=high" /tmp/web.png --at 0 --size 960x540
import { BoxGeometry, Mesh, MeshBasicMaterial, MeshStandardMaterial, PlaneGeometry, SphereGeometry, Vector3, type BufferGeometry } from "three";
import type { BattlefieldInfo } from "../contracts";
import type { Lab } from "./main";

export async function run({ stage, params, sound }: Lab) {
  const name = params.get("mood") ?? "menu";
  if (name !== "menu") {
    const all = import.meta.glob<{ info: BattlefieldInfo }>("../battlefields/*.ts");
    const { info } = await all[`../battlefields/${name}.ts`]();
    const field = await info.load(stage, sound);
    stage.setMood(field.mood);
    field.dispose();
  }
  if (params.has("nobloom")) stage.setMood({ ...(stage as any).mood, bloom: { strength: 0, radius: 0.5, threshold: 1 } });
  stage.rig.drift = params.has("drift") ? 1 : 0;
  if (params.get("cam") !== "table") stage.rig.move({ position: new Vector3(0, 4.6, 10.5), target: new Vector3(0, 0.9, 0), fov: 36 }, 0);
  stage.rig.update(0, 0);
  const put = (shape: BufferGeometry, look: object, x: number, y: number, z: number, turn = 0) => {
    const mesh = new Mesh(shape, new MeshStandardMaterial(look));
    mesh.position.set(x, y, z);
    mesh.rotation.y = turn;
    mesh.castShadow = mesh.receiveShadow = true;
    stage.scene.add(mesh);
    return mesh;
  };
  const floor = put(new PlaneGeometry(400, 400), { color: 0x4a5160, roughness: 0.8 }, 0, 0, 0);
  floor.rotation.x = -Math.PI / 2;
  floor.castShadow = false;
  const ball = new SphereGeometry(0.8, 64, 48);
  put(ball, { color: 0x808080, roughness: 0.6 }, -3.4, 0.8, 0);
  put(ball, { color: 0xd0b080, roughness: 0.3, metalness: 1 }, -1.2, 0.8, 0);
  put(new PlaneGeometry(1.7, 1.7), { color: 0xa03828, roughness: 0.9 }, 1.1, 0.9, 0, -0.25);
  put(new BoxGeometry(1, 1, 1), { color: 0x222222, emissive: 0xff7722, emissiveIntensity: 4 }, 3.4, 0.6, 0, 0.5);
  put(ball, { color: 0xffffff, roughness: 0.85, metalness: 1 }, -4.8, 0.8, -3);
  put(ball, { color: 0xffffff, roughness: 0.1, metalness: 1 }, -2.4, 0.8, -3);
  put(ball, { color: 0x2a5cb0, roughness: 0.2 }, 0, 0.8, -3);
  put(ball, { color: 0x40a060, roughness: 0.5, metalness: 0.5 }, 2.4, 0.8, -3);
  put(ball, { color: 0xffffff, roughness: 1 }, 4.8, 0.8, -3);
  for (const [x, z] of [[-9, -20], [-24, -45], [-8, -45], [8, -45], [24, -45], [-16, -90], [14, -90], [45, -90]])
    put(new BoxGeometry(4, 9, 4), { color: 0x9a8f80, roughness: 0.9 }, x, 4.5, z);
  if (params.has("unlit")) {
    const m = new Mesh(new PlaneGeometry(1, 1), new MeshBasicMaterial({ color: 0x808080, fog: false }));
    m.position.set(0, 3.4, 0);
    stage.scene.add(m);
  }
  const flash = Number(params.get("flash") ?? 0);
  if (flash) stage.draw = ((draw) => () => { stage.flash(flash); draw(); })(stage.draw.bind(stage));
}
