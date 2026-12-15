use super::*;
#[test]
#[ignore]
fn live_parallel() {
    let mut d = Desk::new();
    let home = std::env::temp_dir().join(format!("parallel-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    d.dest = home.clone();
    d.book = History::load(&home);
    d.cookie = std::env::current_dir().unwrap().join(COOKIE);
    d.url = LINK.into();
    let limit = std::time::Instant::now() + Duration::from_secs(240);
    let tick = |d: &mut Desk| {
        assert!(std::time::Instant::now() < limit);
        thread::sleep(Duration::from_millis(50));
        d.events()
    };
    for i in 0..2 {
        d.scan(None);
        assert!(d.rx.is_some());
        if i == 1 {
            assert!(d.running);
            d.tasks[0].set_paused(true)
        }
        while d.rx.is_some() {
            tick(&mut d)
        }
        assert!(d.items.len() > 2, "{}", d.msg);
        for (j, e) in d.items.iter_mut().enumerate() {
            e.on = i == j
        }
        d.height = 360;
        d.start();
        assert_eq!(d.tasks.len(), i + 1);
        if i == 0 {
            while d.tasks[0].items[0].p == 0. {
                tick(&mut d)
            }
        }
    }
    while !d.tasks[1].finished {
        tick(&mut d)
    }
    assert!(!d.tasks[0].finished);
    d.tasks[0].set_paused(false);
    while d.running {
        tick(&mut d)
    }
    for t in &d.tasks {
        assert_eq!(t.status, "已完成");
        assert!(t.items[0].note.contains("新增 1"));
    }
    assert_eq!(History::load(&home).records.len(), 2);
    fs::remove_dir_all(home).unwrap();
}
#[test]
fn navigation_during_scan() {
    let mut d = Desk::new();
    let (_tx, rx) = mpsc::channel();
    d.rx = Some(rx);
    let out = Context::default().run_ui(RawInput::default(), |ui| d.draw(ui));
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text().contains("下载管理")))
    );
}
#[test]
fn named_course_folder() {
    let mut d = Desk::new();
    d.dest = std::env::temp_dir().join(format!("folder-test-{}", std::process::id()));
    d.course = Some(Course {
        title: "矩阵:理论".into(),
        folder: "old-123".into(),
        rows: vec![],
    });
    assert_eq!(d.root(), d.dest.join("矩阵_理论"));
    let old = d.dest.join("old-123");
    fs::create_dir_all(&old).unwrap();
    assert_eq!(d.root(), old);
    fs::remove_dir(old).unwrap();
    fs::remove_dir(d.dest).unwrap();
}
#[test]
fn visible_feedback() {
    let mut d = Desk::new();
    let c = Context::default();
    let (tx, rx) = mpsc::channel();
    d.rx = Some(rx);
    let screen = |d: &mut Desk| {
        c.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 600.))),
                ..Default::default()
            },
            |ui| d.draw(ui),
        )
        .shapes
        .into_iter()
        .filter_map(|s| {
            if let Shape::Text(t) = s.shape {
                Some(t.galley.text().to_owned())
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
    };
    assert!(screen(&mut d).contains("正在读取课程目录"));
    tx.send(Event::End("请检查是否已加入本期课程（80019）".into()))
        .unwrap();
    let text = screen(&mut d);
    for t in ["链接已识别", "80019", "重新解析", "更换 Cookie"] {
        assert!(text.contains(t), "{text}")
    }
}
const BIT: &str = "https://www.xuetangx.com/learn/space/bitP0701072201/bitP0701072201/31380969/video/85553408?channel=i.area.manual_search";
#[test]
fn pasted_share() {
    for input in [
        BIT.to_string(),
        format!("我{BIT} 这个"),
        BIT.replace("https://www.", ""),
        BIT.replace("https://www.", "http://next."),
    ] {
        let mut d = Desk::new();
        let c = Context::default();
        paste(&mut d, &c, &input);
        enter(&mut d, &c);
        assert_eq!(
            d.url,
            "https://next.xuetangx.com/learn/space/bitP0701072201/bitP0701072201/31380969/video/85553408"
        );
    }
}
#[test]
#[ignore]
fn live_bit() {
    let mut d = Desk::new();
    let c = Context::default();
    paste(&mut d, &c, BIT);
    enter(&mut d, &c);
    let api = Api::new(&d.url, std::path::Path::new(COOKIE)).unwrap();
    let course = api.catalog().unwrap();
    println!("{} {}", course.title, course.rows.len());
    assert!(course.rows.iter().any(|r| r.id == "85553408"));
}
#[test]
fn editable_folder() {
    let mut d = Desk::new();
    d.dest = PathBuf::new();
    let c = Context::default();
    frame(&mut d, &c, vec![]);
    let pos = pos2(220., 127.);
    for pressed in [true, false] {
        frame(
            &mut d,
            &c,
            vec![
                Input::PointerMoved(pos),
                Input::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    frame(&mut d, &c, vec![Input::Paste(r"E:\我的课程".into())]);
    assert_eq!(d.dest, PathBuf::from(r"E:\我的课程"));
}
#[test]
#[ignore]
fn live_paste_to_video() {
    let mut d = Desk::new();
    let home = std::env::temp_dir().join(format!("课时测试-{}", std::process::id()));
    fs::create_dir(&home).unwrap();
    d.dest = home.clone();
    d.book = History::load(&home);
    d.cookie = std::env::current_dir().unwrap().join(COOKIE);
    let c = Context::default();
    paste(&mut d, &c, LINK);
    enter(&mut d, &c);
    let limit = std::time::Instant::now() + Duration::from_secs(220);
    for phase in 0..=2 {
        while d.rx.is_some() || d.running {
            assert!(std::time::Instant::now() < limit);
            thread::sleep(Duration::from_millis(60));
            d.events()
        }
        if phase == 0 {
            assert!(d.items.len() >= 45, "{}", d.msg);
            for (i, e) in d.items.iter_mut().enumerate() {
                e.on = i == 0
            }
            d.height = 360;
        } else {
            assert!(
                d.items[0].local.contains(&(360, 51961876)),
                "{}",
                d.items[0].note
            );
            println!("{}", d.items[0].note);
        }
        if phase < 2 {
            d.start();
            assert!(d.running)
        }
    }
    assert!(d.items[0].note.contains("无新增") || d.items[0].note.contains("跳过"));
    assert!(!History::load(&home).records.is_empty());
    fs::remove_dir_all(home).unwrap();
}
use egui::Event as Input;
fn frame(d: &mut Desk, c: &Context, events: Vec<Input>) {
    let _ = c.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(940., 690.))),
            events,
            ..Default::default()
        },
        |ui| d.draw(ui),
    );
}
fn paste(d: &mut Desk, c: &Context, text: &str) {
    frame(d, c, vec![]);
    let pos = pos2(100., 85.);
    for pressed in [true, false] {
        frame(
            d,
            c,
            vec![
                Input::PointerMoved(pos),
                Input::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    frame(d, c, vec![Input::Paste(text.into())]);
    assert_eq!(d.url, text);
}
fn enter(d: &mut Desk, c: &Context) {
    frame(
        d,
        c,
        vec![Input::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
}
#[test]
fn paste_enter() {
    let mut d = Desk::new();
    let c = Context::default();
    paste(&mut d, &c, LINK);
    enter(&mut d, &c);
    assert!(d.rx.is_some());
}
#[test]
fn blank_input() {
    let mut d = Desk::new();
    d.scan(None);
    assert!(d.rx.is_none());
}
