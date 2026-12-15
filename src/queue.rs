use crate::{
    course::{Api, Row, Variant},
    transfer,
};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    thread,
    time::Duration,
};

pub struct Job {
    pub index: usize,
    pub row: Row,
    pub variant: Option<Variant>,
}
pub enum Notice {
    Progress(usize, f32, f64),
    Done(usize, Result<usize, String>),
}

fn inspect(path: &Path) -> Option<(u32, u64)> {
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut bytes = vec![0; len.min(65536) as usize];
    f.read_exact(&mut bytes).ok()?;
    if bytes.get(4..8)? != b"ftyp" {
        return None;
    }
    if let Some(h) = track_height(&bytes) {
        return Some((h, len));
    }
    let mut pos = 0u64;
    for _ in 0..128 {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut header = [0; 8];
        f.read_exact(&mut header).ok()?;
        let mut size = u32::from_be_bytes(header[..4].try_into().ok()?) as u64;
        if size == 1 {
            let mut wide = [0; 8];
            f.read_exact(&mut wide).ok()?;
            size = u64::from_be_bytes(wide);
        }
        if size < 8 {
            break;
        }
        if &header[4..] == b"moov" {
            bytes.clear();
            f.take(size.min(4 * 1024 * 1024))
                .read_to_end(&mut bytes)
                .ok()?;
            return Some((track_height(&bytes)?, len));
        }
        pos = pos.checked_add(size)?;
    }
    None
}

pub fn local(root: &Path, row: &Row) -> Vec<(u32, u64)> {
    let mut files: Vec<_> = fs::read_dir(root.join(&row.dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str()?;
            if name == "视频.mp4" || (name.starts_with("视频-") && name.ends_with(".mp4")) {
                inspect(&entry.path())
            } else {
                None
            }
        })
        .collect();
    files.sort_unstable();
    files
}

use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Condvar, Mutex},
};

#[derive(Default)]
struct Slots {
    limit: usize,
    active: HashSet<String>,
    turns: VecDeque<usize>,
}
#[derive(Default)]
pub struct Pool {
    slots: Mutex<Slots>,
    wake: Condvar,
}
impl Pool {
    pub fn set_limit(&self, limit: usize) {
        self.slots.lock().unwrap().limit = limit.clamp(1, 6);
        self.wake.notify_all();
    }
}
pub struct Control {
    pool: Arc<Pool>,
    paused: AtomicBool,
    cancelled: AtomicBool,
    id: usize,
}
impl Control {
    pub fn new(pool: Arc<Pool>) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        Self {
            pool,
            paused: false.into(),
            cancelled: false.into(),
            id: NEXT.fetch_add(1, Relaxed),
        }
    }
    pub fn set_paused(&self, value: bool) {
        let _lock = self.pool.slots.lock().unwrap();
        self.paused.store(value, Relaxed);
        self.pool.wake.notify_all()
    }
    pub fn cancel(&self) {
        let _lock = self.pool.slots.lock().unwrap();
        self.cancelled.store(true, Relaxed);
        self.pool.wake.notify_all()
    }
    pub(crate) fn stopped(&self) -> bool {
        self.paused.load(Relaxed) || self.cancelled.load(Relaxed)
    }
    fn enter(&self, key: &str) -> Option<Slot<'_>> {
        let mut state = self.pool.slots.lock().unwrap();
        loop {
            if self.stopped() {
                state.turns.retain(|id| *id != self.id);
                self.pool.wake.notify_all();
                if self.cancelled.load(Relaxed) {
                    return None;
                }
            } else if !state.active.contains(key) {
                if !state.turns.contains(&self.id) {
                    state.turns.push_back(self.id)
                }
                let limit = if state.limit == 0 { 3 } else { state.limit };
                if state.active.len() < limit && state.turns.front() == Some(&self.id) {
                    state.turns.pop_front();
                    state.active.insert(key.into());
                    self.pool.wake.notify_all();
                    return Some(Slot {
                        pool: &self.pool,
                        key: key.into(),
                    });
                }
            } else if state.turns.front() == Some(&self.id) {
                // Never leave a blocked path at the head of the round-robin queue.
                state.turns.pop_front();
                self.pool.wake.notify_all();
            }
            state = self.pool.wake.wait(state).unwrap();
        }
    }
}
struct Slot<'a> {
    pool: &'a Pool,
    key: String,
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.pool.slots.lock().unwrap().active.remove(&self.key);
        self.pool.wake.notify_all();
    }
}

pub fn run(
    api: &Api,
    root: &Path,
    jobs: Vec<Job>,
    kinds: [bool; 3],
    control: &Control,
    notify: impl Fn(Notice) + Sync,
) {
    schedule(jobs, root, control, &notify, |job, count| {
        process(api, root, job, kinds, control, &notify, count)
    });
}
fn schedule(
    jobs: Vec<Job>,
    root: &Path,
    control: &Control,
    notify: &(impl Fn(Notice) + Sync),
    process: impl Fn(&Job, &mut usize) -> anyhow::Result<()> + Sync,
) {
    let mut paths = std::collections::HashSet::new();
    let jobs: Vec<_> = jobs
        .into_iter()
        .filter(|job| {
            if paths.insert(
                job.row
                    .dir
                    .to_string_lossy()
                    .replace('/', "\\")
                    .to_lowercase(),
            ) {
                return true;
            }
            notify(Notice::Done(
                job.index,
                Err("与其他课时保存路径重复".into()),
            ));
            false
        })
        .collect();
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..6.min(jobs.len()) {
            scope.spawn(|| {
                while let Some(job) = jobs.get(next.fetch_add(1, Relaxed)) {
                    let key = root
                        .join(&job.row.dir)
                        .components()
                        .collect::<std::path::PathBuf>()
                        .to_string_lossy()
                        .replace('/', "\\")
                        .to_lowercase();
                    let mut count = 0;
                    let mut attempts = 0;
                    let status = loop {
                        let Some(slot) = control.enter(&key) else {
                            break Err("已取消".into());
                        };
                        notify(Notice::Progress(job.index, 0., 0.));
                        let result = process(job, &mut count);
                        drop(slot);
                        let Err(err) = result else { break Ok(count) };
                        if control.stopped() || err.is::<transfer::Interrupted>() {
                            continue;
                        }
                        attempts += 1;
                        if attempts == 3 {
                            break Err(err.to_string());
                        }
                        let lock = control.pool.slots.lock().unwrap();
                        let _wait = control
                            .pool
                            .wake
                            .wait_timeout_while(lock, Duration::from_secs(attempts), |_| {
                                !control.stopped()
                            })
                            .unwrap();
                    };
                    notify(Notice::Done(job.index, status));
                }
            });
        }
    });
}

fn process(
    api: &Api,
    root: &Path,
    job: &Job,
    mut kinds: [bool; 3],
    control: &Control,
    notify: &impl Fn(Notice),
    count: &mut usize,
) -> anyhow::Result<()> {
    let row = &job.row;
    let target = job
        .variant
        .as_ref()
        .filter(|v| kinds[0] && !matches_video(&local(root, row), v.height, v.bytes));
    kinds[0] = target.is_some();
    if !kinds.contains(&true) {
        return Ok(());
    }
    let files = api.selected(row, kinds, target.map_or("", |v| v.key.as_str()))?;
    anyhow::ensure!(
        !kinds[0] || files.iter().any(|(name, _)| name == "视频.mp4"),
        "所选画质不可用"
    );
    let dir = root.join(&row.dir);
    let total = files.len() as f32;
    for (index, (name, url)) in files.into_iter().enumerate() {
        let video = name == "视频.mp4";
        let path = if video {
            let Some(v) = target else { continue };
            let key: String = v
                .key
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .take(24)
                .collect();
            dir.join(format!("视频-{}p-{key}-{}.mp4", v.height, v.bytes))
        } else {
            dir.join(name)
        };
        if path.metadata().is_ok_and(|m| m.len() > 0) {
            anyhow::ensure!(!video, "该画质已有文件但校验不符，请先移走异常文件");
            continue;
        }
        transfer::download(&url, &path, control, |done, size, speed| {
            let fraction = if size == 0 {
                0.
            } else {
                done as f32 / size as f32
            };
            notify(Notice::Progress(
                job.index,
                (index as f32 + fraction) / total,
                speed,
            ));
        })?;
        if let Some(v) = target.filter(|_| video) {
            let actual = inspect(&path).unwrap_or((0, path.metadata()?.len()));
            anyhow::ensure!(
                actual.0 > 0
                    && (v.height == 0 || actual.0 == v.height)
                    && (v.bytes == 0 || v.bytes == actual.1),
                "视频规格变化，请重新解析"
            );
        }
        *count += 1;
    }
    Ok(())
}

fn track_height(bytes: &[u8]) -> Option<u32> {
    for (i, word) in bytes.windows(4).enumerate() {
        if word != b"tkhd" || i < 4 {
            continue;
        }
        let len = u32::from_be_bytes(bytes[i - 4..i].try_into().ok()?) as usize;
        if !matches!(len, 92 | 104) {
            continue;
        }
        let end = i - 4 + len;
        if end > bytes.len() {
            continue;
        }
        let h = u16::from_be_bytes([bytes[end - 4], bytes[end - 3]]);
        if h > 0 {
            return Some(h.into());
        }
    }
    None
}
fn matches_video(files: &[(u32, u64)], height: u32, size: u64) -> bool {
    height > 0 && size > 0 && files.contains(&(height, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(i: usize, dir: &str) -> Job {
        Job {
            index: i,
            row: Row {
                chapter: String::new(),
                id: i.to_string(),
                title: String::new(),
                video: true,
                locked: false,
                dir: dir.into(),
            },
            variant: None,
        }
    }
    #[test]
    fn cross_task_limit() {
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let pool = Arc::new(Pool::default());
        pool.set_limit(1);
        thread::scope(|s| {
            for name in ["A", "B"] {
                s.spawn({
                    let active = &active;
                    let peak = &peak;
                    let control = Control::new(pool.clone());
                    move || {
                        schedule(
                            vec![job(0, name)],
                            Path::new(""),
                            &control,
                            &|_| {},
                            |_, _| {
                                peak.fetch_max(active.fetch_add(1, Relaxed) + 1, Relaxed);
                                thread::sleep(Duration::from_millis(50));
                                active.fetch_sub(1, Relaxed);
                                Ok(())
                            },
                        )
                    }
                });
            }
        });
        assert_eq!(peak.load(Relaxed), 1);
    }
    #[test]
    fn dynamic_limit_and_cancellation_while_waiting() {
        let pool = Arc::new(Pool::default());
        pool.set_limit(1);
        let a = Control::new(pool.clone());
        let b = Control::new(pool.clone());
        let _held = a.enter("path").unwrap();
        thread::scope(|s| {
            let (tx, rx) = std::sync::mpsc::channel();
            let b = &b;
            s.spawn(move || {
                let _other = b.enter("other").unwrap();
                tx.send(()).unwrap();
            });
            assert!(rx.recv_timeout(Duration::from_millis(40)).is_err());
            pool.set_limit(2);
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        thread::scope(|s| {
            let waiting = s.spawn(|| b.enter("path").is_none());
            thread::sleep(Duration::from_millis(30));
            b.cancel();
            assert!(waiting.join().unwrap());
        });
    }
    #[test]
    fn duplicate_path_is_not_written_twice() {
        let count = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        schedule(
            vec![job(1, "A"), job(2, "a")],
            Path::new(""),
            &Control::new(Arc::default()),
            &|n| {
                if let Notice::Done(..) = n {
                    done.fetch_add(1, Relaxed);
                }
            },
            |_, _| {
                count.fetch_add(1, Relaxed);
                Ok(())
            },
        );
        assert_eq!(done.load(Relaxed), 2);
        assert_eq!(count.load(Relaxed), 1);
    }
    #[test]
    fn paused_queue_retries_transient_failure() {
        let pause = Control::new(Arc::default());
        pause.set_paused(true);
        let attempts = AtomicUsize::new(0);
        thread::scope(|s| {
            s.spawn(|| {
                thread::sleep(Duration::from_millis(60));
                pause.set_paused(false);
            });
            schedule(
                vec![job(1, "A")],
                Path::new(""),
                &pause,
                &|n| {
                    if let Notice::Done(_, r) = n {
                        assert_eq!(r, Ok(1));
                    }
                },
                |_, count| {
                    assert!(!pause.stopped());
                    if attempts.fetch_add(1, Relaxed) == 0 {
                        anyhow::bail!("transient")
                    }
                    *count += 1;
                    Ok(())
                },
            );
        });
        assert_eq!(attempts.load(Relaxed), 2);
    }
    #[test]
    fn concurrency_cap_and_exactly_once() {
        let active = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        schedule(
            (0..24).map(|i| job(i, &i.to_string())).collect(),
            Path::new(""),
            &{
                let pool = Arc::new(Pool::default());
                pool.set_limit(99);
                Control::new(pool)
            },
            &|n| {
                if let Notice::Done(i, Ok(_)) = n {
                    assert_eq!(done.fetch_or(1 << i, Relaxed) & (1 << i), 0);
                }
            },
            |_, _| {
                assert!(active.fetch_add(1, Relaxed) < 6);
                thread::sleep(Duration::from_millis(5));
                active.fetch_sub(1, Relaxed);
                Ok(())
            },
        );
        assert_eq!(done.load(Relaxed), (1 << 24) - 1);
    }
    #[test]
    fn track_height_skips_audio_and_rejects_partial_headers() {
        let mut bytes = vec![0u8; 92];
        bytes[..4].copy_from_slice(&92u32.to_be_bytes());
        bytes[4..8].copy_from_slice(b"tkhd");
        let mut video = bytes.clone();
        video[84..88].copy_from_slice(&(1024u32 << 16).to_be_bytes());
        video[88..92].copy_from_slice(&(576u32 << 16).to_be_bytes());
        bytes.extend(video);
        assert_eq!(track_height(&bytes[..180]), None);
        assert_eq!(track_height(&bytes), Some(576));
    }

    #[test]
    fn skip_only_requested_quality_and_size() {
        let existing = [(360, 123), (576, 456)];
        assert!(matches_video(&existing, 576, 456));
        assert!(!matches_video(&existing, 576, 123));
        assert!(!matches_video(&existing, 720, 456));
        assert!(!matches_video(&existing, 576, 0));
        assert!(!matches_video(&existing, 0, 456));
    }
}
