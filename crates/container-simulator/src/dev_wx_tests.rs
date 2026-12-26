use super::*;

#[test]
fn preview_wx_chunk_grant_requires_the_same_owner_kind_and_exact_offset() {
    let mut calls = BrowserCalls::default();
    calls.admit_media(
        "read",
        1,
        "wx.openDocument",
        &json!({"filePath":"temp/a.pdf"}),
    );
    calls.admit_media("pick", 1, "wx.chooseMessageFile", &json!({}));
    calls.admit_media("crop", 1, "wx.cropImage", &json!({}));
    let mut part = json!({"extension":"pdf","offset":0,"size":CHUNK+1,
        "data":dev_scan::base64_encode(&vec![3;CHUNK])});
    for id in ["read", "crop"] {
        assert!(calls
            .media
            .get_mut(id)
            .unwrap()
            .append_chunk(&part, MAX_BYTES)
            .is_err());
    }
    let pick = calls.media.get_mut("pick").unwrap();
    assert!(pick.append_chunk(&part, CHUNK - 1).is_err());
    assert!(pick.append_chunk(&part, MAX_BYTES).unwrap().is_none());
    let tail = json!({"extension":"pdf","offset":CHUNK,"size":CHUNK+1,"data":"BA=="});
    let (bytes, extension) = pick.append_chunk(&tail, 1).unwrap().unwrap();
    assert_eq!(extension, "pdf");
    assert_eq!(bytes[CHUNK], 4);
    assert!(pick.append_chunk(&tail, MAX_BYTES).is_err());
    part["offset"] = json!(2);
    assert!(pick.append_chunk(&part, MAX_BYTES).is_err());
    calls.cancel("pick");
    assert!(!calls.media.contains_key("pick"));
}

#[test]
fn preview_wx_fuzzy_location_does_not_publish_precise_metadata() {
    let point = dev_location::shared_location();
    point.lock().unwrap().latitude = 31.23561;
    point.lock().unwrap().longitude = -116.1008;
    let result = dev_location::fuzzy_location_result(&Map::new(), &point).unwrap();
    assert_eq!(
        result,
        json!({"errMsg":"getFuzzyLocation:ok","latitude":31.24,"longitude":-116.10})
    );
}
