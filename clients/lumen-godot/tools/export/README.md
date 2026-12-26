# Model export

Writes the models and baked textures of the web client's places and companions as standard files. The
web version stays the source: the tool runs its own builders in Chromium, so nothing is modelled twice.

```sh
export PATH=…/godot:$PATH
node tools/export/export.mjs ziggurat                 # battlefields/ziggurat/models/*.glb, textures/*
node tools/export/export.mjs ember --out /tmp/ember   # somewhere else
node tools/export/export.mjs neon --list              # only lists nodes and materials
godot --headless --path . --script res://tools/export/check.gd -- /tmp/ember/models/ember.glb
```

It needs `npm install` in `clients/lumen` and the Chromium that `clients/lumen/tools/shot.mjs` uses.
Ids: battlefields `vesper`, `neon`, `ziggurat`, `meridian`; companions `ember`, `tock`, `pip`, `umbra`.

## From an export to a scene

1. Run the export. It prints each file, and `needs a hand-ported shader: <name>` for every material
   that glTF can't hold (`ShaderMaterial`, or a standard material changed by `onBeforeCompile`).
2. Write `materials/<name>.tres` for the names you need. Shared shaders are in `battlefields/shared`.
3. Run Godot's import, then `node tools/export/link.mjs battlefields/<id>`, then the import again. This
   edits the `.import` files: a material of a model is replaced by the file of the same name, models
   get no levels of detail, and textures get mipmaps and compression.
4. Instanced foliage: Godot doesn't read `EXT_mesh_gpu_instancing`.
   `xvfb-run -a godot --path . --script res://tools/export/instances.gd -- res://…/foliage.glb`
   saves a `.multimesh` for each instanced node beside the model. It needs a display: headless Godot
   forgets instance data. The tint of an instance is in its
   custom data. Another attribute goes there with `NodeName=_ATTRIBUTE`.
5. Scenery that is one big mesh: `godot --headless --path . --script res://tools/export/meshes.gd --
   res://…/court.glb` saves each mesh as a compressed `.mesh`, half as large. Then delete the GLB.

`<id>.export.json` lists every node with its triangles, channels, shadow flags and place, and the
uniforms of the shader materials with their values. Port from there instead of guessing.

## Where things are

| In Three.js | In the GLB | In Godot |
|---|---|---|
| Object name | Node name | Node name |
| Vertex color, linear | `COLOR_0`, **sRGB encoded** to keep dark tones | `COLOR.rgb`, convert to linear in the shader |
| One chosen component, see `alpha` in a recipe | `COLOR_0` alpha | `COLOR.a` |
| `uv` | `TEXCOORD_0` | `UV` |
| Other attributes, in the order of `order` in the recipe | `TEXCOORD_0…7`, two components each, a new pair for each attribute | `UV`, `UV2`, `CUSTOM0.xy`, `CUSTOM0.zw`, `CUSTOM1.xy` … |
| Skin and bones | Skin | `Skeleton3D` |
| Morph targets | Morph targets | Blend shapes |
| `InstancedMesh` | `EXT_mesh_gpu_instancing`, color as `_COLOR_0` | `.multimesh` |
| PMREM reflections | — | `environment.exr`: rows of panoramas, one per level. The first is a mirror, the last is diffuse |

- Colors above 1 are divided by the largest value. The manifest says by how much
  (`divided by 1.1579`), and the material multiplies by it again.
- `v` is that of Three.js: it runs up in drawn shapes. Baked textures are written so that the same
  `uv` reads the same texel, without flipping.
- Normals are 8 bits per component, and 16 in skinned meshes. Nothing needs tangents.
- `Points`, particles that a shader moves and full-screen helpers aren't models. Build them as
  `GPUParticles3D`. Any other shader-driven quad is exported in its rest pose.

## Recipes

Without a recipe an export is one GLB with generated names. `recipes/<id>.ts` gives names and splits it:

```ts
export default {
  prepare: (made) => {},               // bring the object into the state to export
  name(root, drawables) {},            // names for objects and materials, in the order they were built
  alpha: { fx: 2 },                    // attribute component to store in the alpha of the color
  order: ["uv", "aSurf"],              // attributes that take the first texture coordinates
  models: [{ file: "models/urn", nodes: ["Whole", "Shard0"], centre: true }],  // centre: origin at the first node
  pictures: (found, uniforms) => [{ file: "textures/grain", texture: uniforms("table").uDetail.value }],
} satisfies Recipe;
```

`recipes/ziggurat.ts` is a complete example. The types are in `page.ts`.
Lossy WebP suits albedo and masks. Write data that needs exact values as PNG.
A battlefield has a budget of 6 MB for all of its committed files.
