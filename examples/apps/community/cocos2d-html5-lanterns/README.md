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

## What this path cannot run

Probed from the same game before the engine starts:

- `canvas.getContext('webgl')` returns a software drawing buffer. `clear` and
  `readPixels` work. Shader compilation fails and `drawArrays` raises
  `INVALID_OPERATION`. There is no GPU and no GLSL execution, so Unity WeChat
  exports and Cocos Creator 3.x still cannot render. `getContext('webgl2')`
  returns `null`.
- `WebAssembly` and `WXWebAssembly` are absent. Unity's mini-game player is a
  wasm build, so it cannot be instantiated here.
- `AudioContext` is absent. Bitmap `drawImage` covers decoded PNG, BMP, and
  raw RGBA images up to 2048px on a side. Canvas-to-canvas copies use the last
  committed snapshot of the source, not pixels still queued in the current
  batch. Package-relative `Image.src` works only when that path is already in
  the synchronous file snapshot.
- Laya and Egret WeChat adapters are WebGL-first and were not vendored. They
  stop once they compile a shader or call `drawArrays`.

Do not read a passing run as GPU or WeChat runtime parity.
