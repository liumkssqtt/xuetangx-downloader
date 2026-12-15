use super::*;
enum Update {
    File(Notice),
    End(String),
}
pub(super) struct Task {
    pub id: u64,
    pub record: Record,
    pub root: PathBuf,
    pub paused: bool,
    pub cancelled: bool,
    pub finished: bool,
    pub status: String,
    pub items: Vec<Item>,
    rx: mpsc::Receiver<Update>,
    control: Arc<queue::Control>,
}
impl Task {
    pub fn set_paused(&mut self, v: bool) {
        self.paused = v;
        self.control.set_paused(v);
        self.status = if v { "已暂停" } else { "下载中" }.into();
        for e in &mut self.items {
            e.speed = 0.
        }
    }
    pub fn cancel(&mut self) {
        self.control.cancel();
        self.cancelled = true;
        self.paused = false;
        self.status = "取消中".into()
    }
    fn poll(&mut self) -> bool {
        if self.finished {
            return false;
        }
        loop {
            match self.rx.try_recv() {
                Ok(Update::File(Notice::Progress(i, p, s))) => {
                    let e = &mut self.items[i];
                    e.p = p;
                    e.speed = s;
                    e.note = format!("{:.0}%", 100. * p)
                }
                Ok(Update::File(Notice::Done(i, r))) => {
                    let e = &mut self.items[i];
                    e.done = true;
                    e.p = 1.;
                    e.speed = 0.;
                    e.note = match r {
                        Ok(0) => "无新增".into(),
                        Ok(n) => format!("新增 {n} 个"),
                        Err(err) => format!("失败：{err}"),
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                end => {
                    self.finished = true;
                    self.paused = false;
                    let failures = self
                        .items
                        .iter()
                        .filter(|i| !i.done || i.note.starts_with("失败"))
                        .count();
                    self.status = if self.cancelled {
                        "已取消".into()
                    } else {
                        match end {
                            Ok(Update::End(e)) if !e.is_empty() => e,
                            Err(_) => "任务异常停止".into(),
                            _ if failures > 0 => format!("失败 {failures} 节"),
                            _ => "已完成".into(),
                        }
                    };
                    for i in &mut self.items {
                        i.speed = 0.;
                        if !i.done {
                            i.note = self.status.clone()
                        }
                    }
                    return true;
                }
            }
        }
    }
}
impl Desk {
    pub(super) fn enqueue(&mut self, mut record: Record, mut jobs: Vec<Job>) {
        let root = self.root();
        if self.tasks.iter().any(|t| {
            !t.finished
                && t.root == root
                && t.record.ids == record.ids
                && t.record.height == record.height
                && t.record.kinds == record.kinds
        }) {
            self.msg = "相同任务已在下载管理中".into();
            return;
        }
        let id = match self.book.push(record.clone()) {
            Ok(id) => id,
            Err(e) => {
                self.msg = format!("无法保存任务：{e}");
                return;
            }
        };
        record.id = id;
        let items = jobs
            .iter_mut()
            .enumerate()
            .map(|(index, j)| {
                j.index = index;
                Item {
                    title: j.row.title.clone(),
                    bytes: j.variant.as_ref().map_or(0, |v| v.bytes),
                    note: "等待".into(),
                    ..Default::default()
                }
            })
            .collect();
        let (tx, rx) = mpsc::channel();
        self.pool.set_limit(self.threads);
        let control = Arc::new(queue::Control::new(self.pool.clone()));
        let cookie = self.cookie.clone();
        let url = record.url.clone();
        let kinds = record.kinds;
        self.tasks.push(Task {
            id,
            record,
            root: root.clone(),
            paused: false,
            cancelled: false,
            finished: false,
            status: "下载中".into(),
            items,
            rx,
            control: control.clone(),
        });
        self.running = true;
        self.msg = "已加入下载管理，可继续粘贴其他课程链接".into();
        thread::spawn(move || {
            let result = Api::new(&url, &cookie).map(|a| {
                queue::run(&a, &root, jobs, kinds, &control, |n| {
                    let _ = tx.send(Update::File(n));
                })
            });
            let _ = tx.send(Update::End(
                result.err().map(|e| e.to_string()).unwrap_or_default(),
            ));
        });
    }
    pub(super) fn poll_tasks(&mut self) {
        self.pool.set_limit(self.threads);
        let mut refresh = false;
        for t in &mut self.tasks {
            if t.poll() {
                if self.book.finish(t.id, &t.status).is_err() {
                    t.status.push_str("，历史保存失败")
                }
                if self.url == t.record.url && self.dest == t.record.dest && self.rx.is_none() {
                    refresh = true;
                    if let Some(c) = &self.course {
                        for (r, e) in c.rows.iter().zip(&mut self.items) {
                            if let Some(i) = t.record.ids.iter().position(|id| id == &r.id) {
                                e.note = t.items[i].note.clone()
                            }
                        }
                    }
                }
            }
        }
        if refresh {
            self.local()
        }
        self.running = self.tasks.iter().any(|t| !t.finished);
    }
}
