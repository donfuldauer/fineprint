// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { Mesh, MeshStandardMaterial, PlaneGeometry } from "three";
import { createCards, SLEEVES } from "../cards";
import type { Lab } from "./main";

/** All six card backs. `id=one&sleeve=tidal` shows one large, `id=table` shows them as decks. */
export async function run({ stage, params, onStep }: Lab) {
  const cards = createCards(stage), id = params.get("id") ?? "all", { camera } = stage.rig;
  const floor = new Mesh(new PlaneGeometry(60, 60), new MeshStandardMaterial({ color: 0x343a48, roughness: 0.85 }));
  floor.rotation.x = -Math.PI / 2;
  floor.receiveShadow = true;
  stage.scene.add(floor);
  await cards.preload([]);
  const d = 8, unit = innerHeight / (2 * Math.tan((camera.fov * Math.PI) / 360) * d);
  const list = id === "one" ? SLEEVES.filter((s) => s.id === (params.get("sleeve") ?? "ember")) : SLEEVES;
  list.forEach((s, i) => {
    if (id === "table") {
      for (let n = 0; n < 5; n++) {
        const c = cards.create();
        c.setSleeve(s.id);
        c.group.position.set(-4 + i * 1.6, 0.04 + n * 0.045, 0.6 + (n % 2) * 0.012);
        c.group.rotation.set(-Math.PI / 2, 0, (n - 2) * 0.012);
        stage.scene.add(c.group);
      }
      return;
    }
    const c = cards.create(), width = id === "one" ? innerHeight * 0.66 : innerWidth * 0.155;
    c.setSleeve(s.id);
    camera.add(c.group);
    c.group.position.set(id === "one" ? 0 : ((i - 2.5) * innerWidth * 0.163) / unit, 0, -d);
    c.group.scale.setScalar(width / unit);
    onStep((t) => { c.group.rotation.set(Math.sin(t * 0.7 + i) * 0.16, Math.sin(t * 0.9 + i) * 0.3, 0); });
  });
}
