#![cfg_attr(windows, windows_subsystem = "windows")]
mod choice;
mod manager;
mod platform;
mod tasks;
use tasks::Task;
mod course;
mod history;
mod queue;
mod transfer;
use course::{Api, Course, Variant};
use eframe::egui::{self, *};
use history::{History, Record};
use queue::{Job, Notice};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
#[test]
fn paste_ready() {
    assert!(Desk::new().url.is_empty());
}
#[cfg(test)]
const LINK: &str = "https://next.xuetangx.com/learn/space/buaaP0854KC008076/buaaP0854KC008076/31381071/video/85559851";
const COOKIE: &str = "next.xuetangx.com_cookies.txt";
const BLUE: Color32 = Color32::from_rgb(31, 76, 171);
const GREEN: Color32 = Color32::from_rgb(0, 115, 94);
fn quality(h: u32) -> String {
    if h == 0 {
        "自动 · 最高画质".into()
    } else {
        format!("{h}p")
    }
}
fn size(b: u64) -> String {
    if b == 0 {
        "0 B".into()
    } else if b >= 1 << 30 {
        format!("{:.2} GiB", b as f64 / 1073741824.)
    } else {
        format!("{:.1} MiB", b as f64 / 1048576.)
    }
}
#[derive(Default)]
struct Item {
    title: String,
    bytes: u64,
    done: bool,
    on: bool,
    tiers: Vec<Variant>,
    local: Vec<(u32, u64)>,
    note: String,
    p: f32,
    speed: f64,
}
impl Item {
    fn pick(&self, h: u32) -> Option<&Variant> {
        let t: Vec<_> = self.tiers.iter().map(|v| (v.height, v.bytes)).collect();
        choice::pick(&t, h).map(|i| &self.tiers[i])
    }
    fn upgrade(&self) -> bool {
        self.local
            .iter()
            .map(|l| l.0)
            .max()
            .is_some_and(|h| h > 0 && self.pick(0).is_some_and(|v| v.height > h))
    }
}
enum Event {
    Catalog(Course),
    Scan(usize, Result<Vec<Variant>, String>),
    End(String),
}
struct Desk {
    url: String,
    cookie: PathBuf,
    dest: PathBuf,
    book: History,
    history: bool,
    course: Option<Course>,
    items: Vec<Item>,
    kinds: [bool; 3],
    height: u32,
    threads: usize,
    rx: Option<mpsc::Receiver<Event>>,
    pool: Arc<queue::Pool>,
    tasks: Vec<Task>,
    managing: bool,
    msg: String,
    running: bool,
    restore: Option<Vec<String>>,
    scanned: usize,
}
impl Desk {
    fn new() -> Self {
        let home = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_owned();
        let (data, downloads) = platform::dirs(&home);
        let book = History::load(&data);
        let dest = book
            .records
            .first()
            .map(|r| r.dest.clone())
            .unwrap_or(downloads);
        Self {
            url: String::new(),
            cookie: home.join(COOKIE),
            dest,
            book,
            history: false,
            course: None,
            items: vec![],
            kinds: [true, false, false],
            height: 0,
            threads: 3,
            rx: None,
            pool: Arc::default(),
            tasks: vec![],
            managing: false,
            msg: "解析课程后选择画质和保存位置".into(),
            running: false,
            restore: None,
            scanned: 0,
        }
    }
    fn root(&self) -> PathBuf {
        self.course.as_ref().map_or_else(
            || self.dest.clone(),
            |c| {
                let old = self.dest.join(&c.folder);
                if old.is_dir() || c.title.trim().is_empty() {
                    return old;
                }
                self.dest.join(course::clean(&c.title))
            },
        )
    }
    fn local(&mut self) {
        let root = self.root();
        if let Some(c) = &self.course {
            for (e, r) in self.items.iter_mut().zip(&c.rows) {
                e.local = queue::local(&root, r);
            }
        }
    }
    fn scan(&mut self, record: Option<Record>) {
        if self.rx.is_some() {
            return;
        }
        if record.is_none() && self.url.trim().is_empty() {
            self.msg = "请先粘贴课程链接".into();
            return;
        }
        self.course = None;
        self.items.clear();
        self.scanned = 0;
        self.height = 0;
        self.restore = None;
        self.history = false;
        self.managing = false;
        if let Some(r) = record {
            self.url = r.url;
            self.dest = r.dest;
            self.height = r.height;
            self.kinds = r.kinds;
            self.restore = Some(r.ids)
        }
        match course::normalize(&self.url) {
            Ok(url) => self.url = url,
            Err(e) => {
                self.msg = e.to_string();
                return;
            }
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.msg = "正在读取课程…".into();
        let url = self.url.trim().to_owned();
        let cookie = self.cookie.clone();
        thread::spawn(move || {
            let result = (|| -> anyhow::Result<()> {
                let api = Api::new(&url, &cookie)?;
                let c = api.catalog()?;
                let rows = c.rows.clone();
                let _ = tx.send(Event::Catalog(c));
                thread::scope(|s| {
                    for n in 0..3 {
                        let (tx, api, rows) = (&tx, &api, &rows);
                        s.spawn(move || {
                            for (i, r) in rows.iter().enumerate().skip(n).step_by(3) {
                                if r.video && !r.locked {
                                    let probe = api.probe(r).map_err(|e| e.to_string());
                                    if tx.send(Event::Scan(i, probe)).is_err() {
                                        break;
                                    }
                                }
                            }
                        });
                    }
                });
                Ok(())
            })();
            let _ = tx.send(Event::End(
                result.err().map(|e| e.to_string()).unwrap_or_default(),
            ));
        });
    }
    fn start(&mut self) {
        let Some(c) = &self.course else { return };
        if self.rx.is_some() {
            return;
        }
        if !self.dest.is_absolute() || fs::create_dir_all(&self.dest).is_err() {
            self.msg = "保存路径无效或不可写，请用浏览选择文件夹".into();
            return;
        }
        let mut jobs = vec![];
        let mut ids = vec![];
        for (i, (e, r)) in self.items.iter_mut().zip(&c.rows).enumerate() {
            e.p = 0.;
            e.speed = 0.;
            if !e.on || r.locked {
                continue;
            }
            let variant = if self.kinds[0] && r.video {
                e.pick(self.height).cloned()
            } else {
                None
            };
            if variant.is_none() && !self.kinds[1] && !self.kinds[2] {
                continue;
            }
            ids.push(r.id.clone());
            e.note = "等待".into();
            jobs.push(Job {
                index: i,
                row: r.clone(),
                variant,
            });
        }
        if jobs.is_empty() {
            self.msg = "所选课时没有对应资源，请更改画质或选择范围".into();
            return;
        }
        let required = jobs
            .iter()
            .filter_map(|j| {
                j.variant
                    .as_ref()
                    .filter(|v| !self.items[j.index].local.contains(&(v.height, v.bytes)))
            })
            .map(|v| v.bytes)
            .fold(0u64, u64::saturating_add);
        if fs2::available_space(&self.dest).is_ok_and(|free| free < required) {
            self.msg = format!("磁盘空间不足，预计需要 {}，请选择其他目录", size(required));
            return;
        }
        let record = Record {
            id: 0,
            title: c.title.clone(),
            url: self.url.trim().into(),
            dest: self.dest.clone(),
            ids,
            height: self.height,
            kinds: self.kinds,
            threads: self.threads,
            status: "未完成".into(),
        };
        self.enqueue(record, jobs);
    }
    fn events(&mut self) {
        self.poll_tasks();
        while let Some(rx) = &self.rx {
            let event = match rx.try_recv() {
                Ok(e) => e,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => Event::End("任务异常停止".into()),
            };
            match event {
                Event::Catalog(c) => {
                    self.items = c
                        .rows
                        .iter()
                        .map(|r| Item {
                            on: !r.locked
                                && self.restore.as_ref().is_none_or(|ids| ids.contains(&r.id)),
                            ..Default::default()
                        })
                        .collect();
                    self.course = Some(c);
                    self.local()
                }
                Event::Scan(i, res) => {
                    self.scanned += 1;
                    match res {
                        Ok(v) => self.items[i].tiers = v,
                        Err(e) => self.items[i].note = format!("检测失败：{e}"),
                    }
                    self.msg = format!("已检测 {} 节视频…", self.scanned)
                }
                Event::End(err) => {
                    self.rx = None;
                    {
                        self.msg = if err.is_empty() {
                            format!("已检测 {} 节视频；空间预估不含附件", self.scanned)
                        } else {
                            err
                        }
                    }
                }
            }
        }
    }
    fn history_ui(&mut self, ui: &mut Ui) {
        let mut restore = None;
        let mut remove = None;
        ScrollArea::vertical().show(ui, |ui| {
            if self.book.records.is_empty() {
                ui.label("开始下载后，任务将保存在这里。");
            }
            for (i, r) in self.book.records.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(self.rx.is_none(), Button::new("恢复设置与选课"))
                        .clicked()
                    {
                        restore = Some(r.clone())
                    }
                    if ui
                        .add_enabled(
                            !self.tasks.iter().any(|t| !t.finished && t.id == r.id),
                            Button::new("移除记录"),
                        )
                        .clicked()
                    {
                        remove = Some(i)
                    }
                    ui.strong(format!(
                        "{}   {} 节   {}",
                        r.title,
                        r.ids.len(),
                        quality(r.height)
                    ));
                    ui.label(&r.status);
                });
                ui.weak(r.dest.display().to_string());
                ui.separator();
            }
        });
        if let Some(r) = restore {
            self.scan(Some(r))
        }
        if let Some(i) = remove
            && let Err(e) = self.book.remove(i)
        {
            self.msg = e.to_string();
            self.history = false
        }
    }
}
fn primary(t: &str) -> Button<'static> {
    Button::new(RichText::new(t.to_owned()).color(Color32::WHITE).size(16.))
        .fill(BLUE)
        .min_size(vec2(115., 34.))
}
impl eframe::App for Desk {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}
#[cfg(test)]
mod desktop_tests;
impl Desk {
    fn draw(&mut self, ui: &mut Ui) {
        self.events();
        let busy = self.rx.is_some();
        if busy || self.running {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        egui::Frame::new()
            .fill(Color32::from_rgb(241, 246, 252))
            .inner_margin(18)
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.spacing_mut().item_spacing = vec2(10., 8.);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("学堂在线下载器").size(24.).color(BLUE));
                    if ui.selectable_label(!self.history&&!self.managing,"新建任务").clicked(){self.history=false;self.managing=false}
                    if ui.selectable_label(self.managing,format!("下载管理 ({})",self.tasks.iter().filter(|t|!t.finished).count())).clicked(){self.managing=true;self.history=false}
                    if ui.selectable_label(self.history,format!("任务历史 ({})",self.book.records.len())).clicked(){self.managing=false;self.history=true}
                    ui.add_enabled_ui(!busy, |ui| {
                        if ui
                            .button(if self.cookie.is_file() {
                                "更换 Cookie"
                            } else {
                                "选择 Cookie"
                            })
                            .clicked()
                            && let Some(p) = rfd::FileDialog::new().pick_file() {
                                self.cookie = p;
                                self.items.clear();
                                self.course = None;
                                self.msg = "请重新解析课程".into()
                            }
                    });
                });
                ui.separator();
                if self.managing{self.manager_ui(ui);return;}
                if self.history {
                    self.history_ui(ui);
                    return;
                }
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        let field = ui.add_sized(
                            [ui.available_width() - 235., 34.],
                            TextEdit::singleline(&mut self.url).hint_text("粘贴课程链接（Ctrl+V）"),
                        );
                        let mut paste = ui.add_sized([92., 34.], Button::new("粘贴链接")).clicked();
                        field.context_menu(|ui| {
                            if ui.button("粘贴链接").clicked() {
                                paste = true;
                                ui.close();
                            }
                        });
                        let mut changed = field.changed();
                        if paste && !busy {
                            match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                                Ok(text) if !text.trim().is_empty() => {
                                    self.url = text.trim().to_owned();
                                    changed = true;
                                }
                                _ => self.msg = "未读到剪贴板文字，请重新复制课程链接".into(),
                            }
                        }
                        if changed {
                            self.msg = "点击解析课程读取目录".into();
                            self.course = None;
                            self.items.clear();
                            self.height = 0;
                        }
                        if ui.add(primary(if busy{"解析中…"}else{"解析课程"})).clicked()
                            || (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                        {
                            self.scan(None)
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.strong("保存到");
                    let mut path = self.dest.to_string_lossy().into_owned();
                    let field = ui.add_enabled(
                        !busy,
                        TextEdit::singleline(&mut path)
                            .desired_width(ui.available_width() - 218.)
                            .hint_text("输入完整保存路径"),
                    );
                    if field.changed() {
                        self.dest = PathBuf::from(path.trim_matches('"'));
                        for e in &mut self.items {
                            e.local.clear();
                            e.note.clear();
                        }
                    }
                    if field.lost_focus() && self.dest.is_absolute() {
                        self.local();
                    }
                    if ui.add_enabled(!busy, Button::new("浏览…")).clicked()
                        && let Some(p) = rfd::FileDialog::new().pick_folder() {
                            self.dest = p;
                            self.local();
                            for e in &mut self.items {
                                e.note.clear()
                            }
                        }
                    if ui
                        .add_enabled(self.dest.is_absolute(), Button::new("查看已下载文件"))
                        .on_hover_text(self.root().display().to_string())
                        .clicked()
                    {
                        let p = self.root();
                        if fs::create_dir_all(&p)
                            .and_then(|_| platform::open(&p))
                            .is_err()
                        {
                            self.msg = "无法打开目录".into()
                        }
                    }
                });
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        ui.strong("画质");
                        let mut hs = vec![0];
                        hs.extend(
                            self.items
                                .iter()
                                .flat_map(|e| e.tiers.iter().map(|v| v.height)),
                        );
                        hs.sort();
                        hs.dedup();
                        ComboBox::from_id_salt("quality")
                            .selected_text(quality(self.height))
                            .show_ui(ui, |ui| {
                                for h in hs {
                                    ui.selectable_value(&mut self.height, h, quality(h));
                                }
                            });
                        for (i, t) in ["视频", "字幕", "课件与附件"].iter().enumerate() {
                            ui.checkbox(&mut self.kinds[i], *t);
                        }
                        ui.label("并发");
                        ComboBox::from_id_salt("workers")
                            .selected_text(self.threads.to_string())
                            .show_ui(ui, |ui| {
                                for n in 1..=6 {
                                    ui.selectable_value(&mut self.threads, n, n.to_string());
                                }
                            });
                    });
                });
                let mut upgrade = false;
                let height = (ui.available_height() - 125.).max(155.);
                egui::Frame::new()
                    .fill(Color32::WHITE)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_height(height);
                        ui.set_min_width(ui.available_width());
                        if let Some(c) = &self.course {
                            ui.horizontal(|ui| {
                                ui.add_enabled_ui(!busy, |ui| {
                                    for (t, v) in [("全选", true), ("清空", false)] {
                                        if ui.button(t).clicked() {
                                            for (e, r) in self.items.iter_mut().zip(&c.rows) {
                                                e.on = v && !r.locked
                                            }
                                        }
                                    }
                                    let n = self.items.iter().filter(|e| e.upgrade()).count();
                                    if n > 0
                                        && ui
                                            .button(format!("升级 {n} 节低清视频"))
                                            .on_hover_text("下载最高画质，保留原文件")
                                            .clicked()
                                    {
                                        upgrade = true
                                    }
                                    if self.items.iter().any(|e| e.note.starts_with("失败"))
                                        && ui.button("只选失败项").clicked()
                                    {
                                        for e in &mut self.items {
                                            e.on = e.note.starts_with("失败")
                                        }
                                    }
                                });
                                ui.strong(&c.title);
                            });
                            ui.separator();
                            ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let mut i = 0;
                                    for group in c.rows.chunk_by(|a, b| a.chapter == b.chapter) {
                                        let entries = &mut self.items[i..i + group.len()];
                                        i += group.len();
                                        let mut all = entries
                                            .iter()
                                            .zip(group)
                                            .all(|(e, r)| e.on || r.locked);
                                        if ui
                                            .add_enabled(
                                                !busy,
                                                Checkbox::new(
                                                    &mut all,
                                                    RichText::new(&group[0].chapter)
                                                        .color(BLUE)
                                                        .strong(),
                                                ),
                                            )
                                            .changed()
                                        {
                                            for (e, r) in entries.iter_mut().zip(group) {
                                                e.on = all && !r.locked
                                            }
                                        }
                                        for (e, r) in entries.iter_mut().zip(group) {
                                            ui.horizontal(|ui| {
                                                ui.add_space(18.);
                                                ui.add_enabled(
                                                    !busy && !r.locked,
                                                    Checkbox::without_text(&mut e.on),
                                                );
                                                ui.add_sized(
                                                    [ui.available_width() - 500., 23.],
                                                    Label::new(&r.title).truncate(),
                                                )
                                                .on_hover_text(&r.title);
                                                let spec = if r.locked {
                                                    "未开放".into()
                                                } else if !r.video {
                                                    "非视频课时".into()
                                                } else if let Some(v) = e.pick(self.height) {
                                                    format!(
                                                        "{}×{}    {} kb/s    {}",
                                                        v.width,
                                                        v.height,
                                                        v.kbps,
                                                        if v.bytes == 0 {
                                                            "大小未知".into()
                                                        } else {
                                                            size(v.bytes)
                                                        }
                                                    )
                                                } else if busy {
                                                    "检测中…".into()
                                                } else {
                                                    "该档不可用".into()
                                                };
                                                ui.add_sized(
                                                    [275., 22.],
                                                    Label::new(spec).truncate(),
                                                );
                                                let h =
                                                    e.local.iter().map(|v| v.0).max().unwrap_or(0);
                                                if h > 0 {
                                                    ui.colored_label(GREEN, format!("本地 {h}p"));
                                                }
                                                ui.add(Label::new(&e.note).truncate())
                                                    .on_hover_text(&e.note);
                                            });
                                        }
                                        ui.separator();
                                    }
                                });
                        } else {
                            ui.vertical_centered(|ui| {
                                ui.add_space(height * 0.16);
                                if self.rx.is_some(){ui.spinner();ui.label(RichText::new("正在读取课程目录…").size(21.).color(BLUE));ui.label("链接已识别，正在等待学堂在线响应。无需重复点击。");return;}
                                if !matches!(self.msg.as_str(),"解析课程后选择画质和保存位置"|"点击解析课程读取目录"|"请重新解析课程") {
                                    let access=self.msg.contains("80019");
                                    let title=if access{"链接已识别，但学堂在线未返回课程目录"}else if self.msg.contains("Cookie"){"请检查登录文件"}else if course::normalize(&self.url).is_err(){"请检查课程链接"}else{"未能读取课程目录"};
                                    ui.label(RichText::new(title).size(20.).color(Color32::DARK_RED));
                                    ui.label(&self.msg);
                                    if access{ui.label("请在浏览器中确认当前账号能打开本期课程。若网页正常，请重新导出并更换 Cookie。");}
                                    if ui.add(primary("重新解析")).clicked(){self.scan(None)}
                                    if (access||self.msg.contains("Cookie"))&&ui.button("更换 Cookie 并重试").clicked()&& let Some(p)=rfd::FileDialog::new().pick_file(){self.cookie=p;self.scan(None)}
                                    return;
                                }
                                ui.label(
                                    RichText::new("先解析课程，再选择画质")
                                        .size(22.)
                                        .color(BLUE),
                                );
                                ui.label("按课时检测分辨率、平均码率和大小，不会自动开始下载。");
                            });
                        }
                    });
                let (mut total, mut extra, mut missing) = (0u64, 0u64, 0);
                if let Some(c) = &self.course {
                    for (e, r) in self.items.iter().zip(&c.rows) {
                        if !r.video || r.locked {
                            continue;
                        }
                        if let Some(v) = e.pick(self.height) {
                            total += v.bytes;
                            if e.on && self.kinds[0] && !e.local.contains(&(v.height, v.bytes)) {
                                extra += v.bytes
                            }
                            if v.bytes == 0 {
                                missing += 1
                            }
                        } else {
                            missing += 1
                        }
                    }
                }
                ui.strong(format!(
                    "整课视频 {}    已选预计新增 {}    未计入 {missing} 节（未知或缺档）",
                    size(total),
                    size(extra)
                ));
                let count = self.items.iter().filter(|e| e.on).count();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !busy && count > 0 && self.kinds.contains(&true),
                            primary("开始下载"),
                        )
                        .clicked()
                    {
                        self.start()
                    }
                    ui.strong(format!("已选 {count} 节"));
                    ui.add(Label::new(&self.msg).truncate())
                        .on_hover_text(&self.msg);
                });
                if upgrade {
                    self.height = 0;
                    self.kinds = [true, false, false];
                    for e in &mut self.items {
                        e.on = e.upgrade()
                    }
                    self.start()
                }
            });
    }
}
fn main() -> eframe::Result {
    let opts = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1040., 750.])
            .with_min_inner_size([840., 600.]),
        ..Default::default()
    };
    eframe::run_native(
        concat!("学堂在线下载器 v", env!("CARGO_PKG_VERSION")),
        opts,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(Visuals::light());
            let mut fonts = FontDefinitions::default();
            for name in platform::FONTS {
                if let Ok(bytes) = fs::read(name) {
                    fonts
                        .font_data
                        .insert("zh".into(), Arc::new(FontData::from_owned(bytes)));
                    fonts
                        .families
                        .get_mut(&FontFamily::Proportional)
                        .unwrap()
                        .insert(0, "zh".into());
                    break;
                }
            }
            cc.egui_ctx.set_fonts(fonts);
            Ok(Box::new(Desk::new()))
        }),
    )
}
#[test]
#[ignore]
fn live() {
    let api = Api::new(LINK, std::path::Path::new(COOKIE)).unwrap();
    let c = api.catalog().unwrap();
    let row = &c.rows[0];
    let e = Item {
        tiers: api.probe(row).unwrap(),
        local: queue::local(&PathBuf::from("downloads").join(&c.folder), row),
        ..Default::default()
    };
    println!("{:?} {:?}", e.tiers, e.local);
    assert!(e.upgrade());
    assert_eq!(e.pick(360).unwrap().bytes, 51961876);
    assert_eq!(e.pick(0).unwrap().height, 576);
    assert!(e.pick(0).unwrap().kbps > 0);
}
