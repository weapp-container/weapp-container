// Use the platform's real fonts, not fixture masks. Neither the offscreen page
// nor its successive tiles are submitted to an asynchronous canvas service.
#[cfg(all(
    feature = "skia-backend",
    not(feature = "restricted-showcase"),
    any(feature = "quickjs-native", feature = "v8-native")
))]
fn assert_offscreen_text_readback(engine: EngineKind) {
    let source = r#"exports.sample = function() {
        const canvas = wx.createOffscreenCanvas({ type: '2d', width: 128, height: 64 });
        const ctx = canvas.getContext('2d');
        ctx.font = 'bold 20px sans-serif';
        ctx.textBaseline = 'alphabetic';
        ctx.textAlign = 'left';
        const w = ctx.measureText('W');
        const measured = w.width > ctx.measureText('i').width;
        ctx.textAlign = 'center';
        const centered = ctx.measureText('W');
        const inkBounds = w.actualBoundingBoxRight + w.actualBoundingBoxLeft > 0
            && w.actualBoundingBoxAscent > 0
            && Math.abs(centered.actualBoundingBoxLeft - w.actualBoundingBoxLeft - w.width * 0.5) < 0.001;
        ctx.textAlign = 'left';
        function tile(left, text) {
            ctx.save();
            ctx.beginPath(); ctx.rect(left, 8, 48, 48); ctx.clip();
            ctx.scale(2, 2);
            ctx.globalAlpha = 0.5;
            ctx.fillStyle = 'rgb(31, 119, 207)';
            ctx.fillText(text, (left + 3) / 2, 23);
            ctx.restore();
            return ctx.getImageData(left, 8, 48, 48).data;
        }
        const first = tile(8, 'B');
        ctx.font = '18px monospace';
        const second = tile(72, 7);
        const reread = ctx.getImageData(8, 8, 48, 48).data;
        let solid = 0, edge = 0, digit = 0, wrong = 0;
        for (let i = 0; i < first.length; i += 4) {
            if (first[i + 3] === 128) solid++;
            if (first[i + 3] > 0 && first[i + 3] < 128) edge++;
            if (second[i + 3] > 0) digit++;
            if (first[i + 3] > 128 || first[i + 3] && (first[i] !== 31 || first[i+1] !== 119 || first[i+2] !== 207)) wrong++;
        }
        const stable = first.every((v, i) => v === reread[i]);
        const gap = ctx.getImageData(56, 8, 16, 48).data.every(v => v === 0);
        ctx.clearRect(8, 8, 48, 48);
        const cleared = ctx.getImageData(8, 8, 48, 48).data.every(v => v === 0);
        const large = wx.createOffscreenCanvas({ type: '2d', width: 2048, height: 2048 }).getContext('2d');
        large.fillStyle = '#ee4411';
        for (let i = 0; i < 8; ++i) large.fillText('A', 10, 20);
        const full = large.getImageData(0, 0, 2048, 2048).data;
        let ink = 0;
        for (let row = 0; row < 32; ++row) {
            for (let col = 0; col < 32; ++col) {
                const at = (row * 2048 + col) * 4;
                if (full[at] === 238 && full[at+1] === 68 && full[at+2] === 17 && full[at+3]) ink++;
            }
        }
        return { measured, inkBounds, solid, edge, digit, wrong, stable, gap, cleared, ink,
            private: !('__container_host_offscreen_text' in globalThis) };
    };"#;
    let mut session = Session::new(
        module_manifest(source.as_bytes(), ModuleFormat::Commonjs),
        SessionConfig {
            engine,
            ..SessionConfig::default()
        },
    )
    .unwrap();
    let init = session.dispatch(request(
        "text-init",
        op::APP_INIT,
        json!({"modules":[{"id":"module:app", "source":source}]}),
    ));
    assert_eq!(init.messages[0].payload["ok"], true);
    let call = session.dispatch(request(
        "read-glyphs",
        op::MODULE_CALL,
        json!({"moduleId":"module:app", "export":"sample", "args":[]}),
    ));
    let payload = &call.messages[0].payload;
    assert_eq!(payload["ok"], true, "{payload}");
    let pixels = &payload["result"][0];
    for key in ["solid", "edge", "digit", "ink"] {
        assert!(pixels[key].as_u64().unwrap() > 0, "{key}: {pixels}");
    }
    assert_eq!(pixels["wrong"], 0, "{pixels}");
    for key in [
        "measured",
        "inkBounds",
        "stable",
        "gap",
        "cleared",
        "private",
    ] {
        assert_eq!(pixels[key], true, "{key}: {pixels}");
    }
    assert!(session.renderer_if_initialized().is_none());
}

#[cfg(all(
    feature = "quickjs-native",
    feature = "skia-backend",
    not(feature = "restricted-showcase")
))]
#[test]
fn quickjs_offscreen_text_readback() {
    assert_offscreen_text_readback(EngineKind::Quickjs);
}

#[cfg(all(
    feature = "v8-native",
    feature = "skia-backend",
    not(feature = "restricted-showcase")
))]
#[test]
fn v8_offscreen_text_readback() {
    assert_offscreen_text_readback(EngineKind::V8);
}
