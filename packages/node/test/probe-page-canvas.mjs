import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createContainer } from '@weapp-container/node';
import { disposeArtifact, packArtifact } from '@weapp-container/node/artifact';

const touchTypes = ['touchstart', 'touchmove', 'touchend', 'touchcancel'];
const width = 160;
const height = 120;
const pixel = [18, 92, 85, 255];

async function writeFixture(root) {
  const page = join(root, 'pages/probe');
  await mkdir(page, { recursive: true });
  await Promise.all([
    writeFile(join(root, 'app.json'), '{"pages":["pages/probe/index"]}'),
    writeFile(join(root, 'app.js'), 'App({});'),
    writeFile(join(page, 'index.wxml'), `
      <canvas id="surface" type="2d" style="width:${width}px;height:${height}px"/>
      <view id="touch-zone" ${touchTypes.map(type => `bind${type}="recordTouch"`).join(' ')}>Touch probe</view>
      <button id="paint" bindtap="paint">Paint</button>`),
    writeFile(join(page, 'index.js'), `Page({
      data: { canvas: null, touches: [], paint: null },
      onReady() {
        wx.createSelectorQuery().select('#surface').fields({node:true,size:true,rect:true}, (result) => {
          this.canvasNode = result && result.node;
          this.setData({canvas:{
            width:result?.width,height:result?.height,
            hasNode:!!this.canvasNode,getContext:typeof this.canvasNode?.getContext,
          }});
        }).exec();
      },
      recordTouch(event) {
        const fromEvent = Array.isArray(event.changedTouches);
        const touch = (fromEvent ? event.changedTouches : event.detail?.changedTouches)?.[0];
        this.setData({ touches: this.data.touches.concat({
          type: event.type, location: fromEvent ? 'changedTouches' : 'detail.changedTouches',
          identifier: touch?.identifier, x: touch?.x, y: touch?.y,
        }) });
      },
      paint() {
        try {
          const ctx = this.canvasNode.getContext('2d');
          if (!ctx) { this.setData({paint:{error:'getContext(2d) returned no context'}}); return; }
          ctx.fillStyle = '#125c55';
          ctx.fillRect(0, 0, 20, 20);
          ctx.clearRect(10, 10, 1, 1);
          const rgba = Array.from(ctx.getImageData(10, 10, 2, 1).data);
          this.setData({paint:{cleared:rgba.slice(0, 4),filled:rgba.slice(4)}});
        } catch (error) { this.setData({paint:{error:String(error)}}); }
      },
    });`),
  ]);
}

async function probe(root) {
  const artifact = await packArtifact({ miniprogramRootPath: root });
  try {
    const container = await createContainer({ pack: artifact.packPath, artifact });
    try {
      const page = await container.renderPage('/pages/probe/index');
      const canvas = await page.data('canvas');
      assert.equal(canvas?.width, width, 'selector must measure the Canvas node');
      assert.equal(canvas?.height, height, 'selector must measure the Canvas node');
      assert.ok(canvas.hasNode, 'Canvas selector did not return a node');
      for (const [index, type] of touchTypes.entries()) {
        await (await page.query('#touch-zone')).trigger(type, { changedTouches: [{ identifier: 7, x: 20 + index, y: 25 }] });
      }
      const touches = await page.data('touches');
      assert.deepEqual(touches, touchTypes.map((type, index) => ({
        type, location: 'detail.changedTouches', identifier: 7, x: 20 + index, y: 25,
      })), 'trigger must deliver touch events and preserve the supplied detail');
      if (canvas.getContext === 'function') await (await page.query('#paint')).tap();
      return { canvas, touches, paint: await page.data('paint') };
    } finally {
      await container.dispose();
    }
  } finally {
    await disposeArtifact(artifact);
  }
}

const dir = await mkdtemp(join(tmpdir(), 'weapp-page-canvas-probe-'));
try {
  await writeFixture(dir);
  const result = await probe(dir);
  console.log(JSON.stringify(result, null, 2));
  if (process.argv.includes('--require-2d')) {
    assert.equal(result.canvas.getContext, 'function', 'Canvas selector returned a descriptor, not a drawable node');
    assert.deepEqual(result.paint?.filled, pixel, result.paint?.error ?? 'Canvas did not produce the expected fill');
    assert.deepEqual(result.paint?.cleared, [0, 0, 0, 0], 'Canvas did not clear the adjacent pixel');
  }
} finally {
  await rm(dir, { recursive: true, force: true });
}
