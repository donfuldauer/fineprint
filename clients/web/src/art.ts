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

/** Paint a decorative miniature using only visible characteristics. */
export function landscape(key: string, color = "G", kind = "") {
  const type = kind.toLowerCase();
  const token = JSON.stringify([color, key, type]);
  const picture = el("div", "art");
  picture.setAttribute("aria-hidden", "true");
  let image = images.get(token);
  if (!image) {
    image = "url(" + illustrate(key, color, type) + ")";
    if (images.size >= 100) images.delete(images.keys().next().value!);
    images.set(token, image);
  }
  picture.style.backgroundImage = image;
  return picture;
}

function illustrate(key: string, color: string, type: string) {
  const random = palette(key);
  const variant = random();
  const land = type === "land" || type === "plane";
  const portrait = ["creature", "planeswalker", "vanguard"].includes(type);
  const spell = ["instant", "sorcery", "phenomenon"].includes(type);
  const colors = new Map(
    Object.entries({ G: 163, U: 214, B: 273, W: 40, R: 10 }),
  );
  const hue =
    colors.get(color) ??
    (land ? [11, 217, 42, 159][Math.floor(variant * 4)] : 195);
  const tint = (light: number, saturation = 68) =>
    `hsl(${hue} ${saturation}% ${light}%)`;
  const ink = "#0e1220",
    gold = "#ffdc8a",
    light = "#fffbd5";
  const canvas = document.createElement("canvas");
  canvas.width = 400;
  canvas.height = 500;
  const c = canvas.getContext("2d")!;
  function shape(fill: string, path: string) {
    c.fillStyle = fill;
    c.fill(new Path2D(path));
  }
  function disc(x: number, y: number, radius: number, fill: string, line = 0) {
    c.beginPath();
    c.arc(x, y, radius, 0, 2 * Math.PI);
    if (line) {
      c.lineWidth = line;
      c.strokeStyle = fill;
      c.stroke();
    } else {
      c.fillStyle = fill;
      c.fill();
    }
  }
  function gleam(x: number, y: number, size: number) {
    c.save();
    c.translate(x, y);
    c.scale(size, size);
    shape(light, "M0 -2 L.22 -.22 1 0 .22 .22 0 2 -.22 .22 -1 0 -.22 -.22Z");
    c.restore();
  }

  const sky = c.createLinearGradient(0, 0, 0, 360);
  sky.addColorStop(0, ink);
  sky.addColorStop(0.44, tint(39));
  sky.addColorStop(0.77, tint(67, 86));
  sky.addColorStop(1, gold);
  c.fillStyle = sky;
  c.fillRect(0, 0, 400, 500);
  for (let i = 0; i < 95; i++)
    disc(random() * 400, random() * 220, random() * 1.6, light);
  for (let i = 0; i < 8; i++)
    gleam(40 + random() * 320, 30 + random() * 150, 2 + random() * 4);

  const x = land ? 110 + random() * 180 : 200;
  const y = land ? 170 + random() * 50 : 215;
  const radius = portrait ? 114 : land ? 48 : 80;
  c.save();
  c.shadowColor = gold;
  c.shadowBlur = 35;
  disc(x, y, radius, spell ? tint(20) : light);
  c.restore();
  for (const offset of [8, 12, 42])
    disc(x, y, radius + offset, "#fff6cc9e", 1.4);

  for (let i = 0; i < 32; i++) {
    c.fillStyle = "#fff2b94a";
    c.fillRect(
      random() * 440 - 90,
      135 + random() * 160,
      random() * 155,
      random() * 4,
    );
  }

  // Successive ridges slide down the valley toward the viewer.
  for (let i = 0; i < 4; i++) {
    const base = 277 + 46 * i;
    const points = Array.from(
      { length: 10 },
      (_, j) => base + random() * 65 - Math.abs(4.25 - j) * 21,
    );
    c.fillStyle = tint(44 - 12 * i, 46);
    c.beginPath();
    c.moveTo(-1, 501);
    for (let u = 0; u <= 405; u += 3) {
      const index = Math.floor(u / 48),
        r = (u % 48) / 48;
      const v = points[index] * (1 - r) + points[index + 1] * r + random() * 6;
      c.lineTo(u, v);
      if (i > 1 && random() > 0.55) {
        const h = (8 + random() * 54) * (Math.abs(u - 200) / 140 + 0.15);
        for (let j = 0; j < 4; j++) {
          c.lineTo(u - h * (0.16 - 0.025 * j), v - 0.2 * j * h);
          c.lineTo(u, v - (0.4 + 0.2 * j) * h);
          c.lineTo(u + h * (0.16 - 0.025 * j), v - 0.2 * j * h);
        }
        c.lineTo(u, v);
      }
    }
    c.lineTo(410, 510);
    c.fill();
  }

  if (land) {
    shape(
      tint(63),
      "M200 313 Q340 330 215 348 T236 379 Q411 403 214 433 Q100 452 351 500 H59 Q-9 451 168 425 T207 387 Q46 369 191 345 T200 313",
    );
    shape(light, "M200 313 Q340 330 215 348 T236 379 Q72 368 204 344 T200 313");
    for (let i = 0; i < 7; i++) {
      c.save();
      c.translate(70 + random() * 240, 167 + random() * 100);
      c.scale(0.35 + random(), 0.5 + random());
      shape(ink, "M-12 -6 Q-3 -5 0 0 Q5 -7 12 -6 Q4 -4 0 5Z");
      c.restore();
    }
  } else if (portrait) {
    // Mirrored facets for a masked traveler, with a variable headdress.
    for (const side of [-1, 1]) {
      c.save();
      c.translate(200, 250);
      c.scale(side, 1);
      shape(ink, "M-1 -100 Q57 -85 66 0 L93 41 154 61 225 220 200 250H-1Z");
      shape(
        tint(38),
        "M0 -98 Q51 -78 60 -8 L37 -35 0 -65Z M2 95 L149 64 198 189 129 107 155 179 63 114 2 164Z",
      );
      shape(tint(21), "M0 82 L97 26 172 43 130 66 0 131Z");
      shape(gold, "M0 125 L169 43 140 65Z M0 -99 L49 -62 0 -77Z");
      if (variant < 0.34) {
        shape(ink, "M36 -23 Q129 -100 74 -157 Q157 -109 61 -4Z");
        shape(gold, "M48 -28 Q122 -89 86 -141 Q131 -96 48 -28");
      } else if (variant < 0.67) {
        shape(
          tint(24),
          "M34 -22 L161 -129 133 -69 87 -38 145 -62 117 -29 54 -6Z",
        );
        shape(gold, "M34 -22 L161 -129 139 -95Z M56 -17 L145 -62 124 -43Z");
      } else if (variant > 0.9) {
        shape(tint(27), "M0 -60 L0 -135 27 -85 72 -115 42 -20Z");
        shape(gold, "M0 -134 L11 -78 72 -115 42 -40 0 -56Z");
        shape(ink, "M0 -72 L58 -99 40 -52Z");
      } else {
        shape(tint(47), "M0 -106 Q69 -96 78 -8 L104 28 0 80 65 20 40 -52Z");
        shape(gold, "M0 -106 Q69 -96 78 -8 Q51 -87 0 -106");
      }
      shape(tint(side === 1 ? 35 : 24), "M0 6 L49 -5 33 39 0 61Z");
      shape(gold, "M0 6 L49 -5 9 14 0 61Z");
      shape(light, "M10 -11 L42 -25 34 -12 17 -6Z");
      c.restore();
    }
    gleam(200, 163, 11);
    gleam(200, 376, 17);
  } else if (spell) {
    c.save();
    c.shadowColor = gold;
    c.shadowBlur = 18;
    if (type === "instant" && variant > 0.5) {
      shape(gold, "M318 53 L113 248 195 231 66 422 306 181 218 199Z");
      shape(light, "M318 53 L148 231 227 209 66 422 273 197 200 208Z");
    } else {
      for (let i = 0; i < 3; i++) {
        c.translate(x, y);
        c.rotate((2 * Math.PI) / 3);
        c.translate(-x, -y);
        shape(light, "M200 194 Q330 228 323 54 Q380 234 200 224Z");
      }
      disc(x, y, 31, light);
    }
    c.restore();
    gleam(207, 218, 29);
  } else if (type) {
    c.save();
    c.translate(x, y);
    c.rotate((variant - 0.5) * 0.55);
    if (type === "artifact") c.rotate(Math.PI / 2);
    shape(ink, "M0 -129 L74 0 0 142 -74 0Z");
    shape(tint(37), "M0 -106 L58 0 0 115 -58 0Z");
    shape(tint(70), "M0 -106 L58 0 0 26Z");
    shape(tint(18), "M-58 0 L0 26 0 115Z");
    shape(gold, "M0 -106 L11 -4 58 0 8 9 0 115 -7 15 -58 0 -11 -4Z");
    gleam(0, 0, 19);
    c.restore();
    disc(x, y, 104, gold, 3);
  } else {
    // Deck covers feature a hilltop citadel.
    for (let i = -3; i <= 3; i++) {
      c.save();
      c.translate(200 + i * 30, 174 + 30 * Math.abs(i) + random() * 27);
      shape(ink, "M-20 180 V0 H-25 L0 -80 25 0 H20 V180Z");
      shape(tint(26), "M-24 0 L0 -80 V0Z");
      shape(gold, "M-3 45 V16 L0 8 3 16 V45Z");
      c.restore();
    }
    shape(ink, "M0 405 L174 275 400 400 400 500H0Z");
    gleam(200, 297, 24);
  }

  c.strokeStyle = "#fbdfa5";
  c.lineWidth = 2;
  c.strokeRect(11, 11, 378, 478);
  c.strokeRect(16, 16, 368, 468);
  return canvas.toDataURL();
}
