use super::*;

fn eta(bytes: f64, speed: f64) -> String {
    if bytes <= 0. || speed <= 0. {
        return String::new();
    }
    let secs = (bytes / speed).ceil() as u64;
    match secs {
        0..60 => format!("约 {secs} 秒"),
        60..3600 => format!("约 {} 分 {} 秒", secs / 60, secs % 60),
        _ => format!("约 {} 小时 {} 分", secs / 3600, secs / 60 % 60),
    }
}

impl Desk {
    pub(super) fn manager_ui(&mut self, ui: &mut Ui) {
        let speed = |items: &[Item]| {
            items
                .iter()
                .filter(|e| !e.done)
                .map(|e| e.speed)
                .sum::<f64>()
        };
        let rate: f64 = self
            .tasks
            .iter()
            .filter(|t| !t.finished && !t.cancelled && !t.paused)
            .map(|t| speed(&t.items))
            .sum();
        ui.horizontal(|ui| {
            ui.strong("全局并发上限");
            ComboBox::from_id_salt("global_limit")
                .selected_text(format!("{} 个文件", self.threads))
                .show_ui(ui, |ui| {
                    for n in 1..=6 {
                        ui.selectable_value(&mut self.threads, n, format!("{n} 个文件"));
                    }
                });
            ui.colored_label(BLUE, format!("总速度  {:.2} MiB/s", rate / 1048576.));
            ui.weak("所有课程共享下载名额");
        });
        ui.separator();
        if self.tasks.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(80.);
                ui.label(RichText::new("还没有下载任务").size(21.).color(BLUE));
                ui.label(
                    "在「新建任务」中解析课程、选择课时并加入下载。下载时可以继续添加其他课程。",
                );
            });
            return;
        }
        let mut retry = None;
        let mut remove = None;
        let can_retry = self.rx.is_none();
        ScrollArea::vertical()
            .id_salt("course_tasks")
            .show(ui, |ui| {
                for t in &mut self.tasks {
                    ui.push_id(t.id, |ui| {
                        egui::Frame::new()
                            .fill(Color32::WHITE)
                            .inner_margin(14)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                let total = t.items.len();
                                let finished = t.items.iter().filter(|e| e.done).count();
                                let failed =
                                    t.items.iter().filter(|e| e.note.contains("失败")).count();
                                let active = !t.finished && !t.paused && !t.cancelled;
                                let rate = if active { speed(&t.items) } else { 0. };
                                let color = if failed > 0 || t.status.contains("失败") {
                                    Color32::DARK_RED
                                } else if t.paused || t.cancelled {
                                    Color32::DARK_GRAY
                                } else if t.finished {
                                    GREEN
                                } else {
                                    BLUE
                                };
                                ui.horizontal(|ui| {
                                    ui.add_sized(
                                        [ui.available_width() - 290., 28.],
                                        Label::new(
                                            RichText::new(&t.record.title).size(18.).strong(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&t.record.title);
                                    if t.finished {
                                        if ui
                                            .add_enabled(can_retry, Button::new("重新解析"))
                                            .on_hover_text("恢复本次选课及目录，已下载的视频会跳过")
                                            .clicked()
                                        {
                                            retry = Some(t.record.clone());
                                        }
                                        if ui
                                            .button("移除")
                                            .on_hover_text("仅从本页移除，保留文件与历史")
                                            .clicked()
                                        {
                                            remove = Some(t.id);
                                        }
                                    } else if !t.cancelled {
                                        if ui
                                            .button(if t.paused { "继续" } else { "暂停" })
                                            .clicked()
                                        {
                                            t.set_paused(!t.paused);
                                        }
                                        if ui
                                            .button("取消任务")
                                            .on_hover_text("停止本任务，保留已下载的文件")
                                            .clicked()
                                        {
                                            t.cancel();
                                        }
                                    }
                                    if ui
                                        .add_enabled(t.root.is_dir(), Button::new("查看文件"))
                                        .on_hover_text(t.root.display().to_string())
                                        .clicked()
                                        && crate::platform::open(&t.root).is_err()
                                    {
                                        ui.colored_label(Color32::DARK_RED, "打开失败");
                                    }
                                });
                                let fraction = t
                                    .items
                                    .iter()
                                    .map(|e| if e.done { 1. } else { e.p.clamp(0., 1.) })
                                    .sum::<f32>()
                                    / total.max(1) as f32;
                                ui.add(ProgressBar::new(fraction).desired_height(7.).fill(color));
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(color, &t.status);
                                    ui.label(format!("已处理 {finished}/{total} 节"));
                                    ui.weak(quality(t.record.height));
                                    if rate > 0. {
                                        ui.label(format!("{:.2} MiB/s", rate / 1048576.));
                                        if t.record.kinds == [true, false, false]
                                            && t.items.iter().all(|e| e.done || e.bytes > 0)
                                        {
                                            let remaining = t
                                                .items
                                                .iter()
                                                .filter(|e| !e.done)
                                                .map(|e| {
                                                    e.bytes as f64 * (1. - e.p.clamp(0., 1.) as f64)
                                                })
                                                .sum();
                                            ui.label(eta(remaining, rate));
                                        }
                                    }
                                });
                                if let Some(e) = t.items.iter().find(|e| e.note.contains("失败"))
                                {
                                    ui.colored_label(
                                        Color32::DARK_RED,
                                        format!("{}：{}", e.title, e.note),
                                    );
                                }
                                CollapsingHeader::new("课时明细")
                                    .id_salt("items")
                                    .show(ui, |ui| {
                                        ui.weak(t.root.display().to_string());
                                        for e in &t.items {
                                            ui.horizontal(|ui| {
                                                ui.add_sized(
                                                    [ui.available_width() * 0.43, 21.],
                                                    Label::new(&e.title).truncate(),
                                                )
                                                .on_hover_text(&e.title);
                                                if active && !e.done && e.speed > 0. {
                                                    ui.label(format!(
                                                        "{:.2} MiB/s",
                                                        e.speed / 1048576.
                                                    ));
                                                }
                                                if e.note.contains("失败") {
                                                    ui.colored_label(Color32::DARK_RED, &e.note);
                                                } else {
                                                    ui.label(&e.note);
                                                }
                                            });
                                        }
                                    });
                            });
                    });
                }
            });
        if let Some(id) = remove {
            self.tasks.retain(|t| t.id != id || !t.finished);
        }
        if let Some(record) = retry {
            self.scan(Some(record));
        }
    }
}

#[test]
fn eta_handles_unknown_speed_and_long_courses() {
    assert_eq!(eta(500., 0.), "");
    assert_eq!(eta(121., 2.), "约 1 分 1 秒");
    assert_eq!(eta(7320., 2.), "约 1 小时 1 分");
}
