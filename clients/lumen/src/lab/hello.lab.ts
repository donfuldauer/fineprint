// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { BoxGeometry, Mesh, MeshStandardMaterial, PlaneGeometry } from "three";
import type { Lab } from "./main";

/** Smoke test for the stage itself. */
export function run({ stage }: Lab) {
  const floor = new Mesh(new PlaneGeometry(40, 40), new MeshStandardMaterial({ color: 0x4a5160, roughness: 0.8 }));
  floor.rotation.x = -Math.PI / 2;
  floor.receiveShadow = true;
  stage.scene.add(floor);
  for (let i = -3; i <= 3; i++) {
    const box = new Mesh(new BoxGeometry(1, 0.05, 1.4), new MeshStandardMaterial({ color: 0xc09050, emissive: 0xff7722, emissiveIntensity: i === 0 ? 4 : 0 }));
    box.position.set(i * 1.3, 0.3, 0);
    box.castShadow = true;
    stage.scene.add(box);
  }
}
