# Cocos2d-html5 lanterns

Canvas-renderer mini-game built with [Cocos2d-html5](https://github.com/cocos2d/cocos2d-html5)
commit `c0324ad511b7e327a597d9a0d27e5a7d9f4fbc07` (MIT, see `LICENSE.upstream`).
The vendored file `engine/cocos2d-html5.canvas.js` is `CCBoot.js` plus the
`core`, `actions`, and `shape-nodes` modules. Rebuild it with
`node scripts/vendor-cocos2d-html5-canvas.ts <checkout>`.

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

`pnpm e2e:linux-headless:engines` checks startup, animation, and the painted
score before and after a touch in the headless simulator.

For native testing, export the same pack with `weapp-container-agent app export`
and use an SDK with native mini-game presentation support. Check that the
visible score reads `0 → 1 → 1 → 2` after launch, a tap, background and resume,
and a second tap. Check that the remaining lanterns keep moving after resume.
The [source SDK build guide](../../../../docs/sdk-source-build.en.md) covers
building the Android and iOS SDKs.

The runtime rasterizes the Canvas 2D frame, then presents its pixels through
Skia GLES on Android or Skia Metal on iOS. To verify that presentation path,
capture the Android session's `presented` event or the iOS view's
`onPresented` callback before and after resume. Pair each with the renderer
and surface state from session capabilities. Record the simulator's graphics
backend separately from physical-device and WeChat results.

## What this path can and cannot run

Probed from the same game before the engine starts, on a separate offscreen
canvas so the scene itself stays on the 2D renderer:

- `canvas.getContext('webgl')` is a software drawing buffer, not a GPU.
  `clear`, `readPixels`, and a GLSL ES 1.00 subset run on the CPU. The subset
  compiles bounded shaders (attributes, uniforms, varyings, swizzles,
  `vec` / `mat4` constructors, `texture2D`, and a few math helpers) and
  `drawArrays` / `drawElements` rasterize triangles into that buffer. The
  probe paints a red triangle and reads `[255, 0, 0, 255]` back. Shaders that
  use loops, arrays or recursive calls fail compilation with a log.
  Conditional branches, short-circuit expressions, pure return helpers and
  fragment discard with `gl_FragCoord` and `gl_FrontFacing` are supported.
- `getContext('webgl')` provides 24-bit depth unless `depth: false` is
  requested, and 8-bit stencil with `stencil: true`. It does not expose
  WebGL 2 vertex-array methods. A second `getContext('webgl2')` returns
  `null`.
- `getContext('webgl2')` on its own canvas is a software WebGL 2 context on
  the same rasterizer. It has a 24-bit depth buffer. An 8-bit stencil buffer
  is created when the context attribute `stencil` is true. The engine probe
  draws two depth-tested triangles through one VAO and `drawArraysInstanced`:
  the left half stays red and the right half, which is closer, becomes green.
  Also implemented: `vertexAttribDivisor`, `UNSIGNED_INT` indices, std140
  uniform blocks (`bindBufferBase`, no arrays or instance names),
  `texImage2D` / `texSubImage2D` for level 0 `UNSIGNED_BYTE` RGBA/RGB/RG/RED
  and luminance formats plus RGB565, RGBA4, and RGB5_A1, and a GLSL ES 3.00
  subset lowered onto the 1.00 compiler (`in`/`out`, one fragment `out vec4`,
  `texture()`, `layout(location)` on vertex inputs).
- Both versions can render to RGBA8 textures with optional 16-bit depth,
  8-bit stencil or packed 24-bit depth and 8-bit stencil.
  Still absent on that WebGL 2 context:
  multisample, 3D and array textures, float and compressed textures, pixel
  buffer objects, transform feedback, queries, samplers, multiple draw
  buffers and `gl_FragDepth`. `texImage3D` and the other stubs
  set `INVALID_OPERATION`. Some limit queries return WebGL 2 minimums so a
  startup check can continue; that is not a promise the feature works.
  Points, lines, and draws to a bound framebuffer are rejected. Mipmaps are
  not filtered. Triangles with a vertex at `w <= 0` are dropped rather than
  clipped. Shaders that use `if`, loops, arrays, or user functions still fail
  compilation.
- That is enough for the sprite-shader shape used by Cocos2d and Cocos
  Creator 2.x builtins (`CC_PMatrix * a_position`, `texture2D(CC_Texture0, …)`)
  and for this small WebGL 2 probe. It is not enough to boot a Cocos Creator
  3.x or Unity WeChat export. Those players render to framebuffers, ship
  shaders outside this subset, and (for Unity) instantiate a wasm module this
  interpreter cannot run.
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
  raw RGBA images up to 2048px on a side. When sampling a different canvas,
  the runtime submits its pending commands and reuses the committed bitmap
  while the source stays unchanged. Package-relative `Image.src` works only
  when that path is already in the synchronous file snapshot.
  A sized 2D canvas implements `getImageData` / `putImageData` for identity
  `fillRect`, `clearRect`, and `putImageData` (hex and `rgb()`/`rgba()` fills).
  Text, paths, images, transforms, and blend modes are not copied back.
  The vendored Cocos blend-mode probe is still compiled out, so this sample
  does not exercise it.
- Laya and Egret WeChat adapters were not vendored. A shader inside this
  subset could draw; anything outside it still fails at compile.
