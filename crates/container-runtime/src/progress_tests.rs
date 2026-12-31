use super::{button_page, control_page};

#[test]
fn progress_tracks_percent_color_and_page_flow() {
    let backend = control_page(
        concat!(
            r##"<progress percent="{{seconds * 100 / (short ? 4 : 300)}}" active-color="#61448f" "##,
            r##"background-color="#345" stroke-width="5"/>"##,
            r##"<progress percent="120" color="#0f0"/><progress percent="-5"/>"##,
            r##"<progress percent="50" style="height:0"/><view/>"##,
        ),
        "progress{margin:12px 0;width:100px}view{height:4px;background:red}",
        serde_json::json!({"seconds":1,"short":true}),
    );
    let nodes = &backend.renderer.last_frame().unwrap().root.children;
    assert_eq!(nodes[0].bounds.height, 5.0);
    assert_eq!(nodes[1].bounds.height, 6.0);
    assert_eq!(nodes[3].bounds.height, 0.0);
    assert!(nodes[4].bounds.y >= nodes[2].bounds.y + 18.0);
    let snapshot = backend.renderer.snapshot_ref().unwrap();
    let pixel = |index: usize, x: usize| {
        let y = nodes[index].bounds.y as usize + 2;
        let offset = y * snapshot.stride as usize + x * 4;
        &snapshot.pixels[offset..offset + 4]
    };
    assert_eq!(pixel(0, 24), [97, 68, 143, 255]);
    assert_eq!(pixel(0, 25), [51, 68, 85, 255]);
    assert_eq!(pixel(1, 99), [0, 255, 0, 255]);
    assert_eq!(pixel(2, 0), [235, 235, 235, 255]);
    assert_eq!(pixel(4, 3), [255, 0, 0, 255]);
}

#[test]
fn progress_respects_padding_clipping_opacity_and_invalid_values() {
    let backend = button_page(
        r##"<view><progress percent="NaN" stroke-width="4" background-color="#00f"/></view>"##,
        concat!(
            "view{width:70px;height:20px;overflow:hidden;background:white}",
            "progress{width:80px;height:20px;padding:0 6px;opacity:0.5}",
        ),
    );
    let snapshot = backend.renderer.snapshot_ref().unwrap();
    let pixel = |x: usize, y: usize| {
        let offset = y * snapshot.stride as usize + x * 4;
        &snapshot.pixels[offset..offset + 4]
    };
    assert_eq!(pixel(5, 10), [255; 4]);
    assert_eq!(pixel(6, 7), [255; 4]);
    assert_eq!(pixel(6, 8), [127, 127, 255, 255]);
    assert_eq!(pixel(69, 11), [127, 127, 255, 255]);
    assert_eq!(pixel(70, 10), pixel(201, 10));
}
