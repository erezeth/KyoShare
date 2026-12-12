use local_share::server::*;
use serde_json::json;

#[test]
fn gui_qr_matrix_matches_crate_svg_render() {
    // Painter in src/main.rs reads colors[y*w+x] (row-major). Prove that
    // interpretation equals the crate's own SVG renderer cell-for-cell.
    let url = "http://192.168.1.10:3000/?token=test-token-0123456789";
    let code = qrcode::QrCode::new(url.as_bytes()).unwrap();
    let svg = code
        .render()
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();
    // Parse rects M{x} {y}h{w}v{h}H.. from the svg path; normalize by module size.
    let mut rects: Vec<(i32, i32, i32)> = vec![]; // (x, y, unit)
    for seg in svg.split('M').skip(1) {
        let nums: Vec<i32> = seg
            .split(|c: char| !c.is_ascii_digit() && c != '-')
            .filter_map(|t| t.parse().ok())
            .collect();
        if nums.len() >= 4 {
            rects.push((nums[0], nums[1], nums[2]));
            assert_eq!(nums[2], nums[3], "rect not square: {seg}");
        }
    }
    assert!(!rects.is_empty(), "no svg rects parsed");
    let unit = rects[0].2;
    let min_x = rects.iter().map(|r| r.0).min().unwrap();
    let min_y = rects.iter().map(|r| r.1).min().unwrap();
    let svg_cells: std::collections::HashSet<(i32, i32)> = rects
        .iter()
        .map(|r| ((r.0 - min_x) / unit, (r.1 - min_y) / unit))
        .collect();
    let (w, dark) = qr_dark_cells(url).unwrap();
    assert_eq!(w, code.width());
    let mut painter_cells: std::collections::HashSet<(i32, i32)> = std::collections::HashSet::new();
    for y in 0..w {
        for x in 0..w {
            if dark[y * w + x] {
                painter_cells.insert((x as i32, y as i32));
            }
        }
    }
    assert_eq!(
        painter_cells, svg_cells,
        "gui qr matrix != crate svg matrix"
    );
}

#[test]
fn sanitize_name_strips_controls_zero_width_and_angle() {
    assert_eq!(sanitize_name("  A\u{200b}nn<a>  ", 20), "Anna");
    assert_eq!(sanitize_name("a\u{0001}b", 20), "ab");
    assert_eq!(
        sanitize_name("abcdefghijklmnopqrstu", 20).chars().count(),
        20
    );
}

#[test]
fn sanitize_text_keeps_markup_but_strips_controls() {
    assert_eq!(
        sanitize_text("  <b>hi</b>\r\nthere\u{0000}  ", 2000),
        "<b>hi</b>\nthere"
    );
}

#[test]
fn sanitize_file_name_takes_basename() {
    assert_eq!(
        sanitize_file_name("C:\\evil\\..\\photo?.jpg", 120),
        "photo.jpg"
    );
    assert_eq!(sanitize_file_name("", 120), "file");
    assert_eq!(sanitize_file_name("a/b/c.txt", 120), "c.txt");
}

#[test]
fn mime_and_file_id_rules() {
    assert_eq!(normalize_mime("IMAGE/PNG"), "image/png");
    assert_eq!(normalize_mime("not a mime"), "application/octet-stream");
    assert!(is_valid_file_id("Ab-1_2"));
    assert!(!is_valid_file_id("abc"));
    assert!(!is_valid_file_id("has space1"));
}

#[test]
fn token_compare() {
    assert!(safe_token_equal("secret-token-1234", "secret-token-1234"));
    assert!(!safe_token_equal("secret-token-1234", "secret-token-1235"));
    assert!(!safe_token_equal("short", "shorter-token-value"));
}

#[test]
fn validate_rejects_unknown_field_and_type() {
    let (c, _) = validate_client_message(&json!({"type":"ping","x":1})).unwrap_err();
    assert_eq!(c, "UNKNOWN_FIELD");
    let (c, _) = validate_client_message(&json!({"type":"nope"})).unwrap_err();
    assert_eq!(c, "UNKNOWN_TYPE");
    let (c, _) = validate_client_message(&json!({"type":"chat","text":"  "})).unwrap_err();
    assert_eq!(c, "EMPTY_MESSAGE");
}

#[test]
fn validate_chat_targets_dedupe_and_sanitize() {
    let m = validate_client_message(
        &json!({"type":"chat","text":"hi","target":" abc! ","targets":["abc","def","abc"]}),
    )
    .unwrap();
    assert_eq!(m["targets"], json!(["abc", "def"]));
    let (c, _) =
        validate_client_message(&json!({"type":"chat","text":"hi","targets":"abc"})).unwrap_err();
    assert_eq!(c, "INVALID_TARGET");
}

#[test]
fn validate_file_start_defaults_offset_zero() {
    let m = validate_client_message(
        &json!({"type":"file-start","fileId":"f123","name":"a/b.txt","mime":"BAD MIME","size":5}),
    )
    .unwrap();
    assert_eq!(m["offset"], json!(0));
    assert_eq!(m["name"], json!("b.txt"));
    assert_eq!(m["mime"], json!("application/octet-stream"));
    let (c, _) = validate_client_message(
        &json!({"type":"file-start","fileId":"f123","name":"a.txt","size":5,"offset":6}),
    )
    .unwrap_err();
    assert_eq!(c, "INVALID_OFFSET");
}

#[test]
fn registry_recipients_and_guest_names() {
    let mut r = Registry::new();
    let a = r.try_add().unwrap();
    let b = r.try_add().unwrap();
    let c = r.try_add().unwrap();
    r.set_name(&a, "Ann");
    r.set_name(&b, "Bob");
    // broadcast: c unnamed excluded, sender excluded
    assert_eq!(r.recipients_for(&[], Some(&a)).unwrap(), vec![b.clone()]);
    assert_eq!(
        r.recipients_for(std::slice::from_ref(&b), Some(&a))
            .unwrap(),
        vec![b.clone()]
    );
    let (code, _) = r
        .recipients_for(&["missing".to_string()], Some(&a))
        .unwrap_err();
    assert_eq!(code, "TARGET_NOT_FOUND");
    let (code, _) = r
        .recipients_for(std::slice::from_ref(&c), Some(&a))
        .unwrap_err();
    assert_eq!(code, "TARGET_NOT_FOUND"); // unnamed target
    assert_eq!(r.next_guest_name(), "user-1");
    r.set_name(&c, "user-1");
    assert_eq!(r.next_guest_name(), "user-2");
    r.remember_name("tab1", "Ann");
    assert_eq!(r.name_for_client_id("tab1"), Some("Ann".to_string()));
    assert_eq!(r.list_users().len(), 3);
    r.remove(&a);
    assert_eq!(r.list_users().len(), 2);
}

#[test]
fn transfers_owner_bytes_resume_exhaust() {
    let mut t = Transfers::new();
    t.start(
        "f123",
        "owner1",
        &["t1".into(), "t2".into()],
        "a.txt",
        "text/plain",
        10,
        0,
    )
    .unwrap();
    let (c, _) = t
        .start(
            "f123",
            "other",
            &["t1".into()],
            "a.txt",
            "text/plain",
            10,
            0,
        )
        .unwrap_err();
    assert_eq!(c, "DUPLICATE_FILE_ID");
    let (c, _) = t.assert_owner("f123", "other").unwrap_err();
    assert_eq!(c, "TRANSFER_FORBIDDEN");
    t.add_bytes("f123", 4).unwrap();
    // resume with matching offset ok, mismatch rejected
    t.start(
        "f123",
        "owner1",
        &["t1".into()],
        "a.txt",
        "text/plain",
        10,
        4,
    )
    .unwrap();
    let (c, _) = t
        .start(
            "f123",
            "owner1",
            &["t1".into()],
            "a.txt",
            "text/plain",
            10,
            0,
        )
        .unwrap_err();
    assert_eq!(c, "RESUME_MISMATCH");
    let (c, _) = t.add_bytes("f123", 7).unwrap_err();
    assert_eq!(c, "FILE_TOO_LARGE");
    let (c, _) = t.finish("f123", "owner1").unwrap_err();
    assert_eq!(c, "INCOMPLETE_FILE");
    t.add_bytes("f123", 6).unwrap();
    let (c, _) = t.finish("f123", "other").unwrap_err();
    assert_eq!(c, "TRANSFER_FORBIDDEN");
    let done = t.finish("f123", "owner1").unwrap();
    assert_eq!(done.received_bytes, 10);
    assert_eq!(done.target_ids.len(), 2);

    let mut t2 = Transfers::new();
    t2.start("f999", "o1", &["only".into()], "a", "text/plain", 1, 0)
        .unwrap();
    let ex = t2.remove_target("only");
    assert_eq!(ex.len(), 1); // exhausted
}
