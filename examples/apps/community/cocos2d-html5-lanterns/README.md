# Cocos2d-html5 lanterns

Canvas-renderer mini-game built with [Cocos2d-html5](https://github.com/cocos2d/cocos2d-html5)
commit `c0324ad511b7e327a597d9a0d27e5a7d9f4fbc07` (MIT, see `LICENSE.upstream`).
The vendored file `engine/cocos2d-html5.canvas.js` is `CCBoot.js` plus the
`core`, `actions`, and `shape-nodes` modules. Rebuild it with
`node scripts/vendor-cocos2d-html5-canvas.mjs <checkout>`.

`game.js` is an original scene: a `cc.LayerColor` sky and ground, a `cc.DrawNode`
moon and bobbing lanterns driven by the director scheduler, a `cc.LabelTTF`
score, a `cc.Sprite` painted from a decoded PNG, and a one-by-one touch
listener. Render mode is forced to canvas (`renderMode: 1`). The canvas
provider accepts `setTransform`, `transform`, `clip`, `arcTo`, and bitmap
`drawImage` (including `globalCompositeOperation`). Two upstream boot lines
are adapted in the bundle: the Node `fs` fallback in `loadTxt` is removed, and
the canvas blend-mode probe stays off because this runtime still has no
`getImageData`. Composite modes are applied when script sets them; Cocos keeps
its older tint path, which cannot read pixels back.

Pack and run it on the Linux QuickJS simulator:

```sh
pnpm container:pack -- examples/apps/community/cocos2d-html5-lanterns --game --out artifacts/lanterns
cargo run -p container-simulator --features quickjs-native -- run --pack artifacts/lanterns --engine quickjs
```

`pnpm e2e:linux-headless:engines` drives startup, animation frames, and a touch.
That is headless simulator evidence. It does not certify WeChat DevTools, a
GPU, or a device.

## What this path can and cannot run

Probed from the same game before the engine starts, on a separate offscreen
canvas so the scene itself stays on the 2D renderer:

- `canvas.getContext('webgl')` is a software drawing buffer, not a GPU.
  `clear`, `readPixels`, and a GLSL ES 1.00 subset run on the CPU. The subset
  compiles straight-line shaders (attributes, uniforms, varyings, swizzles,
  `vec` / `mat4` constructors, `texture2D`, and a few math helpers) and
  `drawArrays` / `drawElements` rasterize triangles into that buffer. The
  probe paints a red triangle and reads `[255, 0, 0, 255]` back. Shaders that
  use `if`, loops, `discard`, or arrays fail compilation with a log.
- `getContext('webgl2')` returns `null`. There is no depth or stencil buffer,
  so `DEPTH_BITS` is 0 and depth test does not change pixels. Points, lines,
  and draws to a bound framebuffer are rejected. Mipmaps are not filtered.
  Triangles with a vertex at `w <= 0` are dropped rather than clipped.
- That is enough for the sprite-shader shape used by Cocos2d and Cocos
  Creator 2.x builtins (`CC_PMatrix * a_position`, `texture2D(CC_Texture0, …)`).
  It is not enough to boot a Cocos Creator or Unity export. Creator 3.x
  shaders and Unity's generated shaders use syntax this subset rejects.
- `WebAssembly` and `WXWebAssembly` are a software interpreter, not a JIT and
  not WeChat's engine. They instantiate a small module, call an export, and
  read linear memory. The covered instruction set is WebAssembly 1.0 plus
  multi-value blocks, sign-extension, non-trapping float-to-int, typed
  select, `memory.copy`, and `memory.fill`. `WXWebAssembly.instantiate`
  accepts a package path read through `wx.getFileSystemManager().readFileSync`,
  and also a `BufferSource` for adapters that already hold the bytes. The
  engine probe instantiates a Clang `-c` object (`clang-add.wasm`: `add`
  returns 42 and a stored word reads back). `.wasm.br` is rejected. SIMD,
  threads, shared memory, exceptions, tail calls, GC, and passive data
  segments fail compilation. Modules larger than 16 MiB are rejected.
  Memories stop at 1024 pages (64 MiB); `grow` replaces `.buffer` and cannot
  detach the previous one. One call from JavaScript stops after 8 million
  steps or 128 nested calls. That is enough to instantiate a tiny wasm
  object. It is not enough to instantiate a Unity player.
- `AudioContext` is absent. Bitmap `drawImage` covers decoded PNG, BMP, and
  raw RGBA images up to 2048px on a side. Canvas-to-canvas copies use the last
  committed snapshot of the source, not pixels still queued in the current
  batch. Package-relative `Image.src` works only when that path is already in
  the synchronous file snapshot. `getImageData` / `putImageData` are still
  absent, so Cocos's blend-mode probe stays off.
- Laya and Egret WeChat adapters were not vendored. A shader inside this
  subset could draw; anything outside it still fails at compile.

Do not read a passing run as GPU or WeChat runtime parity.
