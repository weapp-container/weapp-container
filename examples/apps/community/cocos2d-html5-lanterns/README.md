# Cocos2d-html5 lanterns

Canvas-renderer mini-game built with [Cocos2d-html5](https://github.com/cocos2d/cocos2d-html5)
commit `c0324ad511b7e327a597d9a0d27e5a7d9f4fbc07` (MIT, see `LICENSE.upstream`).
The vendored file `engine/cocos2d-html5.canvas.js` is `CCBoot.js` plus the
`core`, `actions`, and `shape-nodes` modules. Rebuild it with
`node scripts/vendor-cocos2d-html5-canvas.mjs <checkout>`.

`game.js` is an original scene: a `cc.LayerColor` sky and ground, a `cc.DrawNode`
moon and bobbing lanterns driven by the director scheduler, a `cc.LabelTTF`
score, and a one-by-one touch listener. Render mode is forced to canvas
(`renderMode: 1`). The canvas provider now accepts `setTransform`, `transform`,
`clip`, and `arcTo`, which this renderer already implemented and which the
Cocos canvas backend emits for every node. Two upstream boot lines are adapted
in the bundle: the Node
`fs` fallback in `loadTxt` is removed, and the canvas blend-mode probe is
forced off because this runtime does not read canvas pixels back and does not
apply `globalCompositeOperation`.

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

- `canvas.getContext('webgl')` and `getContext('webgl2')` return `null`. There
  is no WebGL implementation on the QuickJS software canvas. Unity WeChat
  exports and Cocos Creator 3.x mini-game builds request a WebGL context (and
  Creator 3 refuses canvas for 3D). They stop at that probe.
- `WebAssembly` and `WXWebAssembly` are absent. Unity's mini-game player is a
  wasm build, so it cannot be instantiated here.
- `AudioContext` is absent. `drawImage` of a bitmap is a no-op, so sprite and
  atlas games would boot without pictures. This scene uses fills, arcs, and
  text instead.
- Laya and Egret WeChat adapters are WebGL-first and were not vendored; the
  same missing WebGL context blocks them.

Do not read a passing run as GPU or WeChat runtime parity.
