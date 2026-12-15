// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

import { el } from "./ui";

// Palette, sky and forest silhouettes are generated from public card characteristics.
// The artwork has no effect on the match or its random stream.
function palette(key: string) {
  let seed = 17;
  for (const ch of key) seed = (31 * seed + ch.charCodeAt(0)) >>> 0;
  return () => {
    seed = (1664525 * seed + 1013904223) >>> 0;
    return seed / 4294967296;
  };
}

const images = new Map<string, string>();

export function landscape(key: string, color = "G") {
  const random = palette(key);
  const hue =
    ({ G: 161, U: 216, B: 273, W: 40, R: 14 } as Record<string, number>)[
      color
    ] ?? 190;
  const picture = el("div", "art");
  const token = color + ":" + key;
  picture.setAttribute("aria-hidden", "true");
  const previous = images.get(token);
  if (previous) {
    picture.style.backgroundImage = previous;
    return picture;
  }
  const cache = document.createElement("canvas");
  const c = cache.getContext("2d")!;
  cache.width = 400;
  cache.height = 500;
  const saturation = color ? 60 : 8;
  const sky = c.createLinearGradient(0, 0, 0, 460);
  sky.addColorStop(0, "hsl(" + hue + " " + saturation + "% 10%)");
  sky.addColorStop(0.51, "hsl(" + hue + " " + saturation + "% 51%)");
  sky.addColorStop(0.8, "#fbd590");
  c.fillStyle = sky;
  c.fillRect(0, 0, 400, 500);
  c.fillStyle = "#f8edc3";
  for (let i = 0; i < 130; i++) {
    const r = random() * 2;
    c.fillRect(random() * 400, random() * 275, r, r);
  }
  const x = 140 + random() * 125;
  const y = 176 + random() * 32;
  for (let i = 0; i < 5; i++) {
    c.beginPath();
    c.arc(x, y, 61 + i * 15, 0, Math.PI * 2);
    if (!i) c.fill();
    c.strokeStyle = "#ffedbc85";
    c.stroke();
  }
  // Broken cloud streaks across the disc.
  for (let i = 0; i < 35; i++) {
    c.fillStyle = "#ffeecc4a";
    c.fillRect(
      random() * 420 - 50,
      120 + random() * 170,
      random() * 140,
      random() * 3,
    );
  }
  for (let i = 0; i < 4; i++) {
    const base = 240 + 49 * i;
    const points = Array.from(
      { length: 10 },
      (_, j) => base + random() * 80 - Math.abs(5 - j) * 17,
    );
    c.fillStyle =
      "hsl(" + hue + " " + saturation * 0.6 + "% " + (42 - 11 * i) + "%)";
    c.beginPath();
    c.moveTo(-1, 501);
    for (let u = 0; u <= 405; u += 2) {
      const index = Math.floor(u / 48),
        r = (u % 48) / 48;
      const v = points[index] * (1 - r) + points[index + 1] * r + random() * 8;
      c.lineTo(u, v);
      if (i > 1 && random() > 0.5) {
        const h = (8 + random() * 55) * (Math.abs(u - 200) / 140 + 0.15);
        for (let j = 0; j < 4; j++) {
          c.lineTo(u - h * (0.16 - 0.025 * j), v - 0.2 * j * h);
          c.lineTo(u, v - (0.4 + 0.2 * j) * h);
          c.lineTo(u + h * (0.16 - 0.025 * j), v - 0.2 * j * h);
        }
        c.lineTo(u, v);
      }
    }
    c.lineTo(410, 510);
    c.lineTo(-1, 510);
    c.fill();
  }
  c.strokeStyle = "#fbdfa5";
  c.lineWidth = 2;
  c.strokeRect(11, 11, 378, 478);
  c.strokeRect(16, 16, 368, 468);
  picture.style.backgroundImage = "url(" + cache.toDataURL() + ")";
  if (images.size === 100) images.clear();
  images.set(token, picture.style.backgroundImage);
  return picture;
}
