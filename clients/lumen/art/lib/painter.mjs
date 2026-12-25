// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// Runs inside the page. Paints one picture with WebGL 2, tile by tile.
export function installPainter({ PASSES, POST_HEAD }) {
  const canvas = document.createElement("canvas");
  const gl = canvas.getContext("webgl2", { antialias: false, preserveDrawingBuffer: true });
  if (!gl.getExtension("EXT_color_buffer_float")) throw new Error("no float targets");
  gl.getExtension("OES_texture_float_linear");
  const compile = (type, text) => {
    const s = gl.createShader(type);
    gl.shaderSource(s, text); gl.compileShader(s);
    return s;
  };
  const vs = compile(gl.VERTEX_SHADER, "#version 300 es\nvoid main(){vec2 p=vec2(gl_VertexID==1?3.:-1.,gl_VertexID==2?3.:-1.);gl_Position=vec4(p,0,1);}");
  const program = (text) => {
    const fs = compile(gl.FRAGMENT_SHADER, text), p = gl.createProgram();
    gl.attachShader(p, vs); gl.attachShader(p, fs); gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error((gl.getShaderInfoLog(fs) || "") + (gl.getProgramInfoLog(p) || ""));
    gl.deleteShader(fs);
    return p;
  };
  const target = (w, h, formats) => {
    const tex = formats.map((f) => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t); gl.texStorage2D(gl.TEXTURE_2D, 1, gl[f], w, h);
      for (const [a, b] of [["MIN_FILTER", "LINEAR"], ["MAG_FILTER", "LINEAR"], ["WRAP_S", "CLAMP_TO_EDGE"], ["WRAP_T", "CLAMP_TO_EDGE"]]) gl.texParameteri(gl.TEXTURE_2D, gl["TEXTURE_" + a], gl[b]);
      return t;
    });
    const fbo = gl.createFramebuffer();
    gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
    tex.forEach((t, i) => gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0 + i, gl.TEXTURE_2D, t, 0));
    gl.drawBuffers(tex.map((_, i) => gl.COLOR_ATTACHMENT0 + i));
    return { w, h, tex, fbo, free() { tex.forEach((t) => gl.deleteTexture(t)); gl.deleteFramebuffer(fbo); } };
  };
  const nearest = (t) => { gl.bindTexture(gl.TEXTURE_2D, t); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST); };
  const sync = new Uint8Array(4), syncF = new Float32Array(4);
  const draw = async (p, out, set, tile, float) => {
    gl.useProgram(p); gl.bindFramebuffer(gl.FRAMEBUFFER, out.fbo); gl.viewport(0, 0, out.w, out.h);
    set((n) => gl.getUniformLocation(p, n));
    gl.enable(gl.SCISSOR_TEST);
    for (let y = 0; y < out.h; y += tile) for (let x = 0; x < out.w; x += tile) {
      gl.scissor(x, y, tile, tile); gl.drawArrays(gl.TRIANGLES, 0, 3);
      // Reading one pixel waits for the tile, so no job grows long enough to be killed.
      if (float) gl.readPixels(x, y, 1, 1, gl.RGBA, gl.FLOAT, syncF); else gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, sync);
      await new Promise((r) => { const c = new MessageChannel(); c.port1.onmessage = r; c.port2.postMessage(0); });
    }
  };
  const post = {};
  const pass = (name, out, tex, o, extra = {}) => {
    const p = (post[name] ??= program(POST_HEAD + PASSES[name]));
    return draw(p, out, (u) => {
      tex.forEach((t, i) => { gl.activeTexture(gl.TEXTURE0 + i); gl.bindTexture(gl.TEXTURE_2D, t); gl.uniform1i(u("ABCDEF"[i]), i); });
      gl.activeTexture(gl.TEXTURE0);
      const all = { ...o, res: [out.w, out.h], ...extra };
      for (const [n, v] of Object.entries(all)) {
        const loc = u(n === "focus" ? "focus[0]" : n);
        if (loc === null || v === undefined) continue;
        if (n === "focus") gl.uniform4fv(loc, v); else if (typeof v === "number") gl.uniform1f(loc, v); else gl["uniform" + v.length + "fv"](loc, v);
      }
    }, 256, out.float);
  };
  const image = async (t, w, h, make) => {
    const px = new Uint8Array(w * h * 4), c = new OffscreenCanvas(w, h), x = c.getContext("2d"), id = x.createImageData(w, h);
    gl.bindFramebuffer(gl.FRAMEBUFFER, t.fbo); gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, px);
    for (let y = 0; y < h; y++) id.data.set(px.subarray((h - 1 - y) * w * 4, (h - y) * w * 4), y * w * 4);
    x.putImageData(id, 0, 0);
    return make(c);
  };
  const base64 = async (blob) => {
    const b = new Uint8Array(await blob.arrayBuffer()); let s = "";
    for (let i = 0; i < b.length; i += 32768) s += String.fromCharCode(...b.subarray(i, i + 32768));
    return btoa(s);
  };

  window.paint = async (frag, o) => {
    const times = {}, clock = () => performance.now(); let t0 = clock();
    const p = program(frag), pre = program(frag.replace("precision highp float;", "\n#define PREPASS\nprecision highp float;")); times.compile = clock() - t0; t0 = clock();
    const W = o.width * o.ss, H = o.height * o.ss, k = H / 1792;
    const F = (w, h, n = 1) => Object.assign(target(w, h, Array(n).fill("RGBA32F")), { float: true });
    const g = F(W, H, 2), s = F(Math.ceil(W / 8), Math.ceil(H / 8), 2);
    const view = (scale) => (u) => { gl.uniform2f(u("uRes"), W / scale, H / scale); gl.uniform1f(u("uPx"), 2 * scale / H); };
    await draw(pre, s, view(8), 64, true);
    nearest(s.tex[0]);
    await draw(p, g, (u) => { view(1)(u); gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, s.tex[0]); gl.uniform1i(u("uStart"), 0); }, o.tile, true);
    s.free(); gl.deleteProgram(p); gl.deleteProgram(pre); times.march = clock() - t0; t0 = clock();
    // The far and near ends of the depth map come from the picture itself.
    const d = new Float32Array(W * H * 4); gl.bindFramebuffer(gl.FRAMEBUFFER, g.fbo); gl.readBuffer(gl.COLOR_ATTACHMENT0); gl.readPixels(0, 0, W, H, gl.RGBA, gl.FLOAT, d);
    let bad = 0; const zs = []; for (let i = 0; i < W * H; i += 7) { const z = d[i * 4 + 3]; if (!(z > 0) || Number.isNaN(d[i * 4])) bad++; else zs.push(z); }
    zs.sort((a, b) => a - b); const at = (q) => zs[Math.floor((zs.length - 1) * q)];
    const range = [o.near ?? at(0.03), o.far ?? Math.max(at(0.995), at(0.03) * 1.2)];
    nearest(g.tex[1]);
    const c = F(W, H), t1 = F(W, H), t2 = F(W, H), q = { ...o, k, range };
    await pass("compress", c, [g.tex[0]], q);
    await pass("tensor", t1, [c.tex[0]], q);
    await pass("blur", t2, [t1.tex[0]], q, { dir: [Math.max(k, 0.5), 0] }); await pass("blur", t1, [t2.tex[0]], q, { dir: [0, Math.max(k, 0.5)] });
    await pass("kuwahara", t2, [c.tex[0], t1.tex[0]], q);
    await pass("strokes", c, [t2.tex[0], t1.tex[0], g.tex[1], g.tex[0]], q);
    const levels = []; let src = g.tex[0];
    for (let i = 0; i < 3; i++) {
      const s = 4 * 2.6 ** i, w = Math.round(W / s), h = Math.round(H / s), a = F(w, h), b = F(w, h);
      await pass(i ? "copy" : "bright", a, [src], q);
      const e = Math.max(1, k * 1.3); await pass("blur", b, [a.tex[0]], q, { dir: [e, 0] }); await pass("blur", a, [b.tex[0]], q, { dir: [0, e] });
      b.free(); levels.push(a); src = a.tex[0];
    }
    const f = target(W, H, ["RGBA8"]); await pass("final", f, [c.tex[0], g.tex[0], g.tex[1], ...levels.map((l) => l.tex[0])], q);
    nearest(f.tex[0]); const out = target(o.width, o.height, ["RGBA8"]); await pass("down", out, [f.tex[0]], q);
    const dw = o.width / 2, dh = o.height / 2, da = F(dw, dh), db = F(dw, dh), dc = target(dw, dh, ["RGBA8"]);
    await pass("depth", da, [g.tex[0]], q); const e = 0.45 * dw / 320; await pass("blur", db, [da.tex[0]], q, { dir: [e, 0] }); await pass("blur", da, [db.tex[0]], q, { dir: [0, e] }); await pass("copy", dc, [da.tex[0]], q);
    const picture = await image(out, o.width, o.height, async (cv) => {
      if (o.preview) return base64(await cv.convertToBlob({ type: "image/png" }));
      let blob, quality = 0.92; do { blob = await cv.convertToBlob({ type: "image/webp", quality }); quality -= 0.03; } while (blob.size > o.maxBytes && quality > 0.5);
      times.quality = quality + 0.03; return base64(blob);
    });
    const depth = await image(dc, dw, dh, async (cv) => base64(await cv.convertToBlob(o.preview ? { type: "image/png" } : { type: "image/webp", quality: 0.9 })));
    for (const x of [g, c, t1, t2, ...levels, f, out, da, db, dc]) x.free();
    times.post = clock() - t0;
    return { picture, depth, times, range, bad };
  };
  // Contact sheet: each picture large, its depth, and how it reads at 120 and 60 pixels.
  window.sheet = async (items, cols, cell) => {
    const rows = Math.ceil(items.length / cols), h = Math.round(cell * 1.4), sw = 104, c = new OffscreenCanvas(cols * (cell + sw), rows * (h + 8)), x = c.getContext("2d");
    x.fillStyle = "#17151a"; x.fillRect(0, 0, c.width, c.height); x.imageSmoothingQuality = "high";
    for (const [i, it] of items.entries()) {
      const bmp = async (u) => createImageBitmap(await (await fetch(u)).blob()), a = await bmp(it.picture), b = await bmp(it.depth), X = (i % cols) * (cell + sw), Y = Math.floor(i / cols) * (h + 8);
      x.drawImage(a, X, Y, cell, h); x.drawImage(a, X + cell + 6, Y, 86, 120); x.drawImage(a, 0, a.height * 0.06, a.width, a.width, X + cell + 6, Y + 128, 56, 56); x.drawImage(b, X + cell + 6, Y + 192, 86, 120);
    }
    return base64(await c.convertToBlob({ type: "image/png" }));
  };
}
