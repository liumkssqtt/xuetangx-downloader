use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};
#[cfg(test)]
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

fn range_total(header: &str, offset: u64, len: Option<u64>) -> Option<u64> {
    let (span, total) = header.strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = span.split_once('-')?;
    let start = start.parse::<u64>().ok()?;
    let end = end.parse::<u64>().ok()?;
    let total = total.parse::<u64>().ok()?;
    (start == offset && end >= start && end < total && len.is_none_or(|n| n == end - start + 1))
        .then_some(total)
}

#[derive(Debug)]
pub struct Interrupted;
impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("任务已暂停或取消")
    }
}
impl std::error::Error for Interrupted {}
pub trait Checkpoint {
    fn check(&self) -> Result<()>;
}
impl Checkpoint for crate::queue::Control {
    fn check(&self) -> Result<()> {
        if self.stopped() {
            return Err(Interrupted.into());
        }
        Ok(())
    }
}
#[cfg(test)]
impl Checkpoint for AtomicBool {
    fn check(&self) -> Result<()> {
        wait(self);
        Ok(())
    }
}
#[cfg(test)]
fn wait(paused: &AtomicBool) {
    while paused.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(120));
    }
}

pub fn download(
    url: &str,
    path: &Path,
    paused: &impl Checkpoint,
    mut progress: impl FnMut(u64, u64, f64),
) -> Result<()> {
    if let Ok(meta) = path.metadata()
        && meta.is_file()
        && meta.len() > 0
    {
        progress(meta.len(), meta.len(), 0.0);
        return Ok(());
    }
    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(90))
        .build()?;
    fetch(&client, url, path, paused, progress)
}
fn fetch(
    client: &Client,
    url: &str,
    path: &Path,
    paused: &impl Checkpoint,
    mut progress: impl FnMut(u64, u64, f64),
) -> Result<()> {
    paused.check()?;
    let part = path.with_added_extension("part");
    let tag = part.with_added_extension("validator");
    let saved = fs::read_to_string(&tag).unwrap_or_default();
    let mut offset = part.metadata().map_or(0, |m| m.len());
    if saved.is_empty() || !saved.is_ascii() || saved.bytes().any(|b| b.is_ascii_control()) {
        offset = 0;
    }
    let mut req = client
        .get(url)
        .header("Referer", "https://next.xuetangx.com/")
        .header("Accept-Encoding", "identity");
    if offset > 0 {
        req = req
            .header("Range", format!("bytes={offset}-"))
            .header("If-Range", &*saved);
    }
    let mut res = req.send().map_err(|e| e.without_url())?;
    paused.check()?;
    let header = |key: &str| {
        res.headers()
            .get(key)
            .and_then(|h| h.to_str().ok())
            .unwrap_or("")
    };
    let mime = header("content-type").to_ascii_lowercase();
    ensure!(
        !res.status().is_success()
            || !["html", "json", "mpegurl"]
                .iter()
                .any(|s| mime.contains(*s)),
        "未收到有效文件，请刷新课程"
    );
    let etag = header("etag");
    let validator = if etag.starts_with('"') {
        etag
    } else {
        header("last-modified")
    };
    let total = match res.status().as_u16() {
        200 => {
            offset = 0;
            res.content_length().unwrap_or(0)
        }
        206 if offset > 0 => {
            if !validator.is_empty() && validator != saved {
                fs::remove_file(&tag)?;
                bail!("资源已更新，请重试");
            }
            let Some(total) = range_total(header("content-range"), offset, res.content_length())
            else {
                fs::remove_file(&tag)?;
                bail!("续传范围不匹配，请重试");
            };
            total
        }
        416 if offset > 0 => {
            fs::remove_file(&tag)?;
            bail!("续传范围失效，请重试");
        }
        code => bail!("下载请求失败：HTTP {code}"),
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut out = OpenOptions::new()
        .create(true)
        .write(true)
        .append(offset > 0)
        .truncate(offset == 0)
        .open(&part)?;
    if offset == 0 {
        fs::write(&tag, validator)?;
    }
    let mut size = offset;
    let mut last = Instant::now();
    let mut prev = size;
    let mut buf = vec![0; 128 * 1024];
    loop {
        paused.check()?;
        let n = res.read(&mut buf).context("网络中断")?;
        paused.check()?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        size += n as u64;
        let dt = last.elapsed().as_secs_f64();
        if dt >= 0.2 {
            progress(size, total, (size - prev) as f64 / dt);
            last = Instant::now();
            prev = size;
        }
    }
    out.flush()?;
    drop(out);
    ensure!(size > 0 && (total == 0 || size == total), "文件下载不完整");
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("mp4"))
    {
        let mut head = [0; 8];
        if File::open(&part)?.read_exact(&mut head).is_err()
            || &head[4..] != b"ftyp"
            || !(16..size).contains(&(u32::from_be_bytes(head[..4].try_into().unwrap()) as u64))
        {
            fs::remove_file(&tag)?;
            bail!("文件不是标准 MP4");
        }
    }
    fs::rename(&part, path)?;
    let _ = fs::remove_file(tag);
    progress(size, size, 0.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_damaged_restart_metadata() {
        let temp = Scratch::new();
        let path = temp.0.join("课件.txt");
        fs::write(path.with_added_extension("part"), b"stale").unwrap();
        fs::write(path.with_added_extension("part.validator"), "bad\nheader").unwrap();
        let (result, request) = exchange(&path, "200 OK\r\nContent-Length: 5\r\n\r\nfresh");
        result.unwrap();
        assert!(!request.contains("range:"));
        assert_eq!(fs::read(&path).unwrap(), b"fresh");
    }

    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "课程测试-{}-{:?}",
                std::process::id(),
                thread::current().id()
            ));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn exchange(path: &Path, reply: &str) -> (Result<()>, String) {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let http = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        thread::scope(|s| {
            let client = s.spawn(|| {
                fetch(
                    &http,
                    &format!("http://{addr}/lesson?sign=secret"),
                    path,
                    &AtomicBool::new(false),
                    |_, _, _| {},
                )
            });
            listener.set_nonblocking(true).unwrap();
            let mut socket = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(_) if client.is_finished() => {
                        return (client.join().unwrap(), String::new());
                    }
                    Err(_) => thread::sleep(Duration::from_millis(2)),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut req = Vec::new();
            while !req.ends_with(b"\r\n\r\n") {
                let mut b = [0];
                socket.read_exact(&mut b).unwrap();
                req.push(b[0]);
            }
            write!(socket, "HTTP/1.1 {reply}").unwrap();
            drop(socket);
            (
                client.join().unwrap(),
                String::from_utf8(req).unwrap().to_ascii_lowercase(),
            )
        })
    }

    #[test]
    fn disconnect_then_resume_with_matching_etag() {
        let t = Scratch::new();
        let path = t.0.join("笔记.txt");
        let (r, _) = exchange(
            &path,
            "200 OK\r\nETag: \"abc\"\r\nContent-Length: 8\r\n\r\nstart",
        );
        assert!(r.is_err() && !path.exists());
        let part = path.with_added_extension("part");
        assert_eq!(fs::read(&part).unwrap(), b"start");
        let (r, request) = exchange(
            &path,
            "206 Partial Content\r\nContent-Range: bytes 5-7/8\r\nETag: \"abc\"\r\nContent-Length: 3\r\n\r\nend",
        );
        r.unwrap();
        assert!(
            request.contains("range: bytes=5-\r\n") && request.contains("if-range: \"abc\"\r\n")
        );
        assert_eq!(fs::read(&path).unwrap(), b"startend");
        assert!(!part.exists() && !part.with_added_extension("validator").exists());
    }
    #[test]
    fn rejects_stale_range_and_restarts_on_full_response() {
        let t = Scratch::new();
        let path = t.0.join("lecture.txt");
        let part = path.with_added_extension("part");
        let tag = part.with_added_extension("validator");
        for reply in [
            "416 Range Not Satisfiable\r\n\r\n",
            "206 Partial Content\r\nETag: \"new\"\r\nContent-Range: bytes 3-4/5\r\n\r\nxx",
            "206 Partial Content\r\nContent-Range: bytes 2-4/5\r\n\r\nxxx",
        ] {
            fs::write(&part, b"old").unwrap();
            fs::write(&tag, "\"old\"").unwrap();
            assert!(exchange(&path, reply).0.is_err());
            assert!(!path.exists());
            assert_eq!(fs::read(&part).unwrap(), b"old");
            assert!(!tag.exists());
        }
        fs::write(&tag, "\"old\"").unwrap();
        exchange(&path, "200 OK\r\nContent-Length: 3\r\n\r\nnew")
            .0
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
    #[test]
    fn rejects_error_and_invalid_content_without_leaking_url() {
        let t = Scratch::new();
        let path = t.0.join("video.mp4");
        for reply in [
            "500 Server Error\r\n\r\n",
            "403 Forbidden\r\n\r\n",
            "200 OK\r\nContent-Type: text/html\r\n\r\nlogin",
            "200 OK\r\nContent-Length: 0\r\n\r\n",
            "200 OK\r\n\r\nbadvideo",
            "200 OK\r\n\r\nxxxxftyp",
        ] {
            let err = exchange(&path, reply).0.unwrap_err();
            assert!(!format!("{err:#}").contains("secret"));
            assert!(!path.exists());
        }
        assert!(
            download(
                "http://127.0.0.1:1/",
                &path,
                &AtomicBool::new(false),
                |_, _, _| {}
            )
            .is_err()
        );
    }
    #[test]
    fn pause_blocks_until_released() {
        let flag = AtomicBool::new(true);
        let (tx, rx) = std::sync::mpsc::channel();
        thread::scope(|s| {
            s.spawn(|| {
                wait(&flag);
                tx.send(()).unwrap()
            });
            let before = rx.recv_timeout(Duration::from_millis(50));
            flag.store(false, Ordering::Relaxed);
            assert!(before.is_err());
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
        });
    }
    #[test]
    fn rejects_wrong_resume_position_or_length() {
        assert_eq!(range_total("bytes 5-7/8", 5, Some(3)), Some(8));
        assert_eq!(range_total("bytes 4-7/8", 5, Some(4)), None);
        assert_eq!(range_total("bytes 5-7/8", 5, Some(2)), None);
        assert_eq!(range_total("bytes 5-8/8", 5, None), None);
        assert_eq!(range_total("bytes 5-3/8", 5, None), None);
    }

    #[test]
    fn skips_existing_file_before_network_access() {
        let path = Path::new(file!());
        let mut count = 0;
        download("invalid", path, &AtomicBool::new(false), |n, total, _| {
            assert_eq!(n, total);
            count = n;
        })
        .unwrap();
        assert_eq!(count, path.metadata().unwrap().len());
    }
}
