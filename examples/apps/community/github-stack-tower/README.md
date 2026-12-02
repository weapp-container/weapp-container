# GitHub Stack Tower

Pinned snapshot of `dionesean901-sketch/wechat-minigames` at commit
`56a6b8550593a2a2046a2b1ed3d71b771232a25f`. The source is a standalone
Canvas 2D mini-game and is packed with `container-pack --game`.

`pnpm e2e:linux-headless` packs this directory with `container-pack --game` and
drives the QuickJS simulator through startup, Canvas drawing, animation frames,
and a schema-v4 `game.event` touch. That command is headless simulator evidence
and does not establish WeChat DevTools or device parity.
