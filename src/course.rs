use anyhow::{Context, Result, bail, ensure};
use reqwest::{Url, blocking::Client, header::HeaderValue, redirect::Policy};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const SITE: &str = "https://next.xuetangx.com";
#[derive(Clone)]
pub struct Api {
    client: Client,
    cookie: HeaderValue,
    sign: String,
    cid: String,
    referer: String,
}
#[derive(Clone)]
pub struct Course {
    pub title: String,
    pub folder: String,
    pub rows: Vec<Row>,
}
#[derive(Clone)]
pub struct Row {
    pub chapter: String,
    pub title: String,
    pub id: String,
    pub video: bool,
    pub locked: bool,
    pub dir: PathBuf,
}

pub fn normalize(input: &str) -> Result<String> {
    let mut found = None;
    for part in
        input.split(|c: char| !c.is_ascii() || c.is_ascii_whitespace() || "<>()[]\"'".contains(c))
    {
        let raw = part
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim_end_matches(['.', ',', ';', '!']);
        let Some((host, path)) = raw.split_once("/learn/space/") else {
            continue;
        };
        let host = host.to_ascii_lowercase();
        let host = host
            .strip_prefix("https://")
            .or_else(|| host.strip_prefix("http://"))
            .or_else(|| host.strip_prefix("//"))
            .unwrap_or(&host);
        if !matches!(
            host,
            "www.xuetangx.com" | "next.xuetangx.com" | "xuetangx.com"
        ) {
            continue;
        }
        let url = format!("{SITE}/learn/space/{}", path.trim_end_matches('/'));
        if parse(&url).is_ok() {
            ensure!(
                found.as_ref().is_none_or(|prev| prev == &url),
                "检测到多个不同链接，请一次粘贴一个"
            );
            found = Some(url);
        }
    }
    found.context("未识别到学习空间链接，请打开课程内任意课时后复制地址")
}

fn parse(input: &str) -> Result<(String, String)> {
    const ERR: &str = "请粘贴学堂在线学习空间的 HTTPS 课时链接";
    let input = input.trim();
    ensure!(
        !input.contains('\\') && !input.chars().any(char::is_control),
        ERR
    );
    let url = Url::parse(input).context(ERR)?;
    let path: Vec<_> = url.path().trim_matches('/').split('/').collect();
    ensure!(
        url.origin().ascii_serialization() == SITE
            && url.username().is_empty()
            && url.password().is_none()
            && matches!(path.len(), 5 | 7)
            && path[..2] == ["learn", "space"],
        ERR
    );
    ensure!(
        path[2..4].iter().all(|s| !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)))
            && positive_id(path[4])
            && (path.len() == 5
                || (!path[5].is_empty()
                    && path[5]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
                    && positive_id(path[6]))),
        ERR
    );
    Ok((path[2].into(), path[4].into()))
}

fn positive_id(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u64>().is_ok_and(|n| n > 0)
}

fn cookies(text: &str) -> Result<String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let mut pairs = vec![];
    let mut session = false;
    for line in text.lines() {
        let fields: Vec<_> = line
            .trim_start_matches('\u{feff}')
            .trim_start_matches("#HttpOnly_")
            .split('\t')
            .collect();
        if fields.len() != 7
            || fields[6].is_empty()
            || fields[6].contains(';')
            || fields[5].is_empty()
            || fields[5].contains([';', '='])
        {
            continue;
        }
        let domain = fields[0].strip_prefix('.').unwrap_or(fields[0]);
        let valid_domain = domain.eq_ignore_ascii_case("next.xuetangx.com")
            || (domain.eq_ignore_ascii_case("xuetangx.com")
                && fields[1].eq_ignore_ascii_case("TRUE"));
        let valid_path = matches!(
            fields[2],
            "/" | "/api" | "/api/" | "/api/v1" | "/api/v1/" | "/api/v1/lms" | "/api/v1/lms/"
        );
        if !valid_domain
            || !valid_path
            || !fields[4].parse::<u64>().is_ok_and(|t| t == 0 || t > now)
        {
            continue;
        }
        session |= fields[5] == "sessionid";
        pairs.push(format!("{}={}", fields[5], fields[6]));
    }
    ensure!(
        session,
        "未找到有效登录信息，请重新导出 Netscape 格式 Cookie"
    );
    Ok(pairs.join("; "))
}

pub(crate) fn clean(name: &str) -> String {
    let name: String = name
        .chars()
        .take(55)
        .map(|c| {
            if c < ' ' || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() {
        "未命名".into()
    } else {
        name.into()
    }
}
fn number(v: &Value) -> Option<String> {
    v.as_u64().map(|n| n.to_string()).or_else(|| {
        v.as_str()
            .filter(|s| s.parse::<u64>().is_ok())
            .map(str::to_owned)
    })
}
fn list(v: &Value) -> &[Value] {
    match v {
        Value::Array(a) => a,
        Value::Null => &[],
        _ => std::slice::from_ref(v),
    }
}
fn entries<'a>(d: &'a Value, primary: &str, fallback: &str) -> &'a [Value] {
    [primary, fallback]
        .into_iter()
        .find_map(|k| d[k].as_array().filter(|a| !a.is_empty()))
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn locked(d: &Value) -> bool {
    ["is_locked", "is_deleted"]
        .iter()
        .any(|&k| d[k] == true || d[k] == 1 || d[k] == "1" || d[k] == "true")
}
fn rows(d: &Value) -> Vec<Row> {
    let mut result = vec![];
    let mut seen = std::collections::HashSet::new();
    for (i, ch) in entries(d, "course_chapter", "chapter_list")
        .iter()
        .enumerate()
    {
        let chapter = format!(
            "{:02}-{}",
            i + 1,
            clean(ch["name"].as_str().unwrap_or("章节"))
        );
        for sec in entries(ch, "section_leaf_list", "leaf_list") {
            for leaf in list(sec.get("leaf_list").unwrap_or(sec)) {
                let Some(id) = number(&leaf["leaf_id"])
                    .or_else(|| number(&leaf["id"]))
                    .filter(|id| positive_id(id) && seen.insert(id.clone()))
                else {
                    continue;
                };
                let title = clean(leaf["name"].as_str().unwrap_or(&id));
                let dir = Path::new(&chapter).join(format!("{:03}-{title}-{id}", result.len() + 1));
                result.push(Row {
                    chapter: chapter.clone(),
                    title,
                    id,
                    dir,
                    video: number(&leaf["leaf_type"]).as_deref() == Some("0"),
                    locked: [ch, sec, leaf].iter().any(|v| locked(v)),
                });
            }
        }
    }
    result
}

#[derive(Clone, Debug, Default)]
pub struct Variant {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub kbps: u64,
}

fn describe(key: &str, head: &[u8], bytes: u64) -> Variant {
    let mut v = Variant {
        key: key.to_owned(),
        bytes,
        ..Default::default()
    };
    let u32be = |b: &[u8]| u32::from_be_bytes(b[..4].try_into().unwrap());
    for (start, tag) in head.windows(4).enumerate().skip(4) {
        if tag != b"tkhd" && tag != b"mvhd" {
            continue;
        }
        let len = u32be(&head[start - 4..]) as usize;
        let Some(data) = head
            .get(start - 4..)
            .and_then(|b| b.get(..len))
            .filter(|b| b.len() >= 28)
        else {
            continue;
        };
        let extra = match data[8] {
            0 => 0,
            1 => 12,
            _ => continue,
        };
        if tag == b"tkhd" && len == 92 + extra {
            let width = u32be(&data[len - 8..]) >> 16;
            let height = u32be(&data[len - 4..]) >> 16;
            if width as u64 * height as u64 > v.width as u64 * v.height as u64 {
                v.width = width;
                v.height = height;
            }
        } else if tag == b"mvhd" && len >= 28 + extra {
            let scale = u32be(&data[20 + extra.min(8)..]);
            let ticks = if extra == 0 {
                u32be(&data[24..]) as u64
            } else {
                u64::from_be_bytes(data[32..40].try_into().unwrap())
            };
            if ticks > 0 && scale > 0 {
                v.kbps = (bytes as f64 * 0.008 * scale as f64 / ticks as f64).round() as u64;
            }
        }
    }
    v
}

fn sources(data: &Value) -> Vec<(&str, &str)> {
    let Some(src) = data.get("playurl").unwrap_or(data)["sources"].as_object() else {
        return vec![];
    };
    let mut keys: Vec<_> = src
        .keys()
        .filter(|key| {
            key.strip_prefix("quality")
                .is_some_and(|k| k.bytes().all(|b| b.is_ascii_digit()) && k.parse::<u32>().is_ok())
        })
        .collect();
    keys.sort_by_key(|key| {
        std::cmp::Reverse(
            key.strip_prefix("quality")
                .and_then(|n| n.parse::<u32>().ok())
                .unwrap_or(0),
        )
    });
    keys.into_iter()
        .filter_map(|key| {
            let url = list(src.get(key)?)
                .iter()
                .filter_map(Value::as_str)
                .find(|s| {
                    Url::parse(s).is_ok_and(|u| {
                        u.scheme() == "https" && u.path().to_ascii_lowercase().ends_with(".mp4")
                    })
                })?;
            Some((key.as_str(), url))
        })
        .collect()
}
fn pick<'a>(data: &'a Value, key: &str) -> Option<&'a str> {
    sources(data)
        .into_iter()
        .find(|(k, _)| key.is_empty() || *k == key)
        .map(|(_, url)| url)
}
fn files(info: &Value, kinds: [bool; 3], out: &mut Vec<(String, String)>) {
    if info["is_attachment_download"] == false || info["is_attachment_download"] == 0 {
        return;
    }
    for key in ["download", "attachments", "subtitles", "subtitle"] {
        for item in list(&info[key]) {
            let Some(link) = item.as_str().or_else(|| {
                ["url", "file_url", "download_url"]
                    .iter()
                    .find_map(|&k| item[k].as_str())
            }) else {
                continue;
            };
            let Ok(url) = Url::parse(link) else { continue };
            if url.scheme() != "https" || out.iter().any(|(_, v)| v == link) {
                continue;
            }
            let base = url.path().rsplit('/').next().unwrap_or_default();
            let mut name = clean(
                item["name"]
                    .as_str()
                    .or_else(|| item["file_name"].as_str())
                    .unwrap_or(base),
            );
            let ext = |s: &str| {
                Path::new(s)
                    .extension()
                    .and_then(|x| x.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
            };
            let allowed = |e: &str| {
                matches!(
                    e,
                    "pdf"
                        | "ppt"
                        | "pptx"
                        | "doc"
                        | "docx"
                        | "xls"
                        | "xlsx"
                        | "zip"
                        | "rar"
                        | "7z"
                        | "txt"
                        | "srt"
                        | "vtt"
                        | "mp4"
                )
            };
            if !allowed(&ext(&name)) {
                let e = ext(base);
                name.push('.');
                name.push_str(if allowed(&e) { &e } else { "bin" });
            }
            let index = match ext(&name).as_str() {
                "mp4" => 0,
                "srt" | "vtt" => 1,
                _ if key.starts_with("subtitle") => 1,
                _ => 2,
            };
            if kinds[index] {
                let ordinal = out.iter().filter(|(n, _)| n != "视频.mp4").count() + 1;
                out.push((format!("{ordinal:02}-{name}"), link.to_owned()));
            }
        }
    }
}
impl Api {
    pub fn new(url: &str, cookie: &Path) -> Result<Self> {
        let (sign, cid) = parse(url)?;
        let mut header = HeaderValue::from_str(&cookies(
            &fs::read_to_string(cookie).context("请先选择本机 Cookie 文件")?,
        )?)
        .context("Cookie 文件格式无效")?;
        header.set_sensitive(true);
        let client = Client::builder()
            .https_only(true)
            .redirect(Policy::none())
            .timeout(Duration::from_secs(25))
            .build()
            .context("网络初始化失败")?;
        Ok(Self {
            client,
            cookie: header,
            sign,
            cid,
            referer: url
                .trim()
                .split(['?', '#'])
                .next()
                .unwrap_or_default()
                .to_owned(),
        })
    }
    fn get(&self, path: &str, params: &[(&str, &str)]) -> Result<Value> {
        let r = self
            .client
            .get(format!("{SITE}/api/v1/lms/{path}"))
            .header("xtbz", "xt")
            .header("Referer", &self.referer)
            .header("Cookie", self.cookie.clone())
            .query(&[("sign", self.sign.as_str())])
            .query(params)
            .send()
            .map_err(|_| anyhow::anyhow!("请求失败，请检查网络"))?;
        let status = r.status();
        ensure!(
            !status.is_redirection() && !matches!(status.as_u16(), 401 | 403),
            "请检查课程权限或更新 Cookie"
        );
        let mut obj: Value = r
            .json()
            .map_err(|_| anyhow::anyhow!("未收到课程数据，请检查登录状态"))?;
        if obj["error_code"] == 80019 {
            bail!("请检查是否已加入本期课程，或重新导出 Cookie（80019）");
        }
        ensure!(
            status.is_success() && obj["success"] != false && obj["data"].is_object(),
            "资源不可用，请检查登录状态和选课权限（{}）",
            number(&obj["error_code"]).unwrap_or_else(|| status.to_string())
        );
        Ok(obj["data"].take())
    }
    pub fn catalog(&self) -> Result<Course> {
        let params = [("cid", self.cid.as_str())];
        let d = self.get("learn/course/chapter", &params)?;
        let rows = rows(&d);
        ensure!(!rows.is_empty(), "课程目录为空，请确认本期课程是否开放");
        let title = d["course_name"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                self.get("learn/product/info", &params)
                    .ok()
                    .and_then(|p| p["classroom_name"].as_str().map(str::to_owned))
            })
            .unwrap_or_else(|| self.sign.clone());
        Ok(Course {
            title,
            folder: format!("{}-{}", clean(&self.sign), self.cid),
            rows,
        })
    }
    fn inspect(&self, key: &str, url: &str) -> Result<Variant> {
        use std::io::Read;
        let res = self
            .client
            .get(url)
            .header("Range", "bytes=0-65535")
            .header("Referer", format!("{SITE}/"))
            .header("Accept-Encoding", "identity")
            .send()
            .map_err(|e| e.without_url())?;
        let bytes = match res.status().as_u16() {
            206 => res
                .headers()
                .get("Content-Range")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("bytes 0-"))
                .and_then(|s| s.split_once('/'))
                .and_then(|(_, total)| total.parse::<u64>().ok())
                .unwrap_or(0),
            200 => res.content_length().unwrap_or(0),
            _ => bail!("视频信息暂不可用"),
        };
        let mut head = Vec::new();
        res.take(65536).read_to_end(&mut head)?;
        ensure!(
            head.get(4..8) == Some(b"ftyp".as_slice()),
            "未返回 MP4 文件"
        );
        Ok(describe(key, &head, bytes))
    }
    pub fn probe(&self, row: &Row) -> Result<Vec<Variant>> {
        if !row.video || row.locked {
            return Ok(vec![]);
        }
        let (_, video) = self.details(row, [true, false, false])?;
        let mut result = vec![];
        for (key, url) in sources(&video) {
            result.push(self.inspect(key, url).unwrap_or_else(|_| Variant {
                key: key.to_owned(),
                ..Default::default()
            }));
        }
        ensure!(!result.is_empty(), "未提供可下载的 MP4");
        Ok(result)
    }
    fn details(&self, row: &Row, kinds: [bool; 3]) -> Result<(Value, Value)> {
        ensure!(!row.locked, "课时未开放");
        let d = self.get(&format!("learn/leaf_info/{}/{}/", self.cid, row.id), &[])?;
        ensure!(!locked(&d), "课时未开放");
        let info = &d["content_info"];
        if (kinds[0] || kinds[1]) && (row.video || number(&d["leaf_type"]).as_deref() == Some("0"))
        {
            let cc = info["media"]["ccid"].as_str().unwrap_or("");
            if !cc.is_empty()
                && cc
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
            {
                let course = number(&d["course_id"]).context("缺少课程编号")?;
                let video = self.get(
                    &format!("service/playurl/{cc}/"),
                    &[
                        ("appid", "10000"),
                        ("cid", &course),
                        ("classroom_id", &self.cid),
                        ("leaf_id", &row.id),
                    ],
                )?;
                return Ok((info.clone(), video));
            }
            ensure!(!kinds[0], "课时缺少视频标识");
        }
        Ok((info.clone(), Value::Null))
    }
    pub fn selected(
        &self,
        row: &Row,
        kinds: [bool; 3],
        key: &str,
    ) -> Result<Vec<(String, String)>> {
        let (info, video) = self.details(row, kinds)?;
        let mut result = vec![];
        if kinds[0] && !video.is_null() {
            result.push((
                "视频.mp4".into(),
                pick(&video, key)
                    .context("所选画质不可用，请重新解析")?
                    .to_owned(),
            ));
        }
        files(&info, kinds, &mut result);
        files(&video, kinds, &mut result);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn malformed_links_do_not_open_unrelated_catalogs() {
        for tail in [
            "+12",
            "1/video/abc",
            "1//3",
            "1/video/0",
            "1/video/3\ntext",
            "1/video/3\\",
            "0",
        ] {
            assert!(
                parse(&format!("{SITE}/learn/space/a/b/{tail}")).is_err(),
                "{tail}"
            );
        }
        assert!(parse(&format!("  {SITE}/learn/space/a/b/12/  ")).is_ok());
    }
    #[test]
    fn cookie_jar_respects_scope_and_rejects_invalid_expiry() {
        for record in [
            "xuetangx.com\tFALSE\t/\tTRUE\t0",
            "next.xuetangx.com\tFALSE\t/other\tTRUE\t0",
            "next.xuetangx.com\tFALSE\t/\tTRUE\t1",
            "next.xuetangx.com\tFALSE\t/\tTRUE\toops",
        ] {
            assert!(
                cookies(&format!("{record}\tsessionid\tdummy")).is_err(),
                "{record}"
            );
        }
        assert_eq!(
            cookies(
                "\u{feff}#HttpOnly_next.xuetangx.com\tFALSE\t/api\tTRUE\t0\tsessionid\tgood\r\n"
            )
            .unwrap(),
            "sessionid=good"
        );
    }
    #[test]
    fn invalid_or_duplicate_lesson_ids_do_not_schedule_duplicate_downloads() {
        let data = json!({"course_chapter":null,"chapter_list":[{"section_leaf_list":[],"leaf_list":[{"id":0},{"id":null},{"id":"+9"},{"id":"9","is_locked":1},{"id":9},{"id":10,"is_deleted":"1"}]}]});
        let entries = rows(&data);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, "9");
        assert!(entries.iter().all(|r| r.locked));
        assert!(rows(&json!({"course_chapter":[]})).is_empty());
    }
    #[test]
    fn attachments_keep_names_when_video_is_also_selected() {
        let info = json!({"download":[{"name":"../讲义?.pdf","url":"https://example.org/a.pdf"},"https://example.org/b.exe"]});
        let mut only = vec![];
        files(&info, [false, false, true], &mut only);
        assert_eq!(only[0].0, "01-_讲义_.pdf");
        assert!(only[1].0.ends_with(".bin"));
        let mut all = vec![("视频.mp4".into(), "https://example.org/v.mp4".into())];
        files(&info, [true, true, true], &mut all);
        assert_eq!(&all[1..], only);
    }
    #[test]
    fn bad_quality_keys_and_invalid_media_are_not_substitutes() {
        let v = json!({"sources":{"quality+90":"https://example.org/fake.mp4","quality30":"https://example.org/list.m3u8","quality10":"https://example.org/actual.MP4?x"}});
        assert_eq!(pick(&v, ""), Some("https://example.org/actual.MP4?x"));
        assert_eq!(pick(&v, "quality30"), None);
    }
    #[test]
    fn rejects_other_origins() {
        assert!(parse("https://example.org/learn/space/a/b/1").is_err());
        assert_eq!(
            parse("https://next.xuetangx.com/learn/space/A/B/12/video/34?x=1").unwrap(),
            ("A".into(), "12".into())
        );
    }
    #[test]
    fn old_layout() {
        let r = rows(
            &json!({"course_chapter":[{"name":"a/b","section_leaf_list":[{"leaf_list":[{"id":7,"name":"示例","leaf_type":0}]},{"id":8,"is_locked":true}]}]}),
        );
        assert_eq!(r[0].dir, Path::new("01-a_b").join("001-示例-7"));
        assert!(r[0].video && r[1].locked);
    }
    #[test]
    fn scopes_session() {
        assert!(cookies("example.org\tFALSE\t/\tTRUE\t0\tsessionid\tdummy").is_err());
        assert_eq!(
            cookies("#HttpOnly_.xuetangx.com\tTRUE\t/\tTRUE\t0\tsessionid\tdummy").unwrap(),
            "sessionid=dummy"
        );
    }
    #[test]
    fn exact_quality_does_not_substitute() {
        let data = json!({"sources":{"quality20":"https://example.org/576.mp4", "quality10":["http://example.org/a.mp4","https://example.org/360.mp4"]}});
        assert_eq!(
            pick(&data, "quality10"),
            Some("https://example.org/360.mp4")
        );
        assert_eq!(pick(&data, ""), Some("https://example.org/576.mp4"));
        assert_eq!(pick(&data, "quality30"), None);
    }
    #[test]
    fn parses_video_track_and_movie_bitrate() {
        let mut head = [0u8; 200];
        head[..4].copy_from_slice(&108u32.to_be_bytes());
        head[4..8].copy_from_slice(b"mvhd");
        head[20..24].copy_from_slice(&1000u32.to_be_bytes());
        head[24..28].copy_from_slice(&10000u32.to_be_bytes());
        head[108..112].copy_from_slice(&92u32.to_be_bytes());
        head[112..116].copy_from_slice(b"tkhd");
        head[192..194].copy_from_slice(&1024u16.to_be_bytes());
        head[196..198].copy_from_slice(&576u16.to_be_bytes());
        let v = describe("quality20", &head, 1_000_000);
        assert_eq!((v.width, v.height, v.kbps), (1024, 576, 800));
        assert_eq!(describe("quality20", &head[..150], 0).width, 0);
    }
    #[test]
    fn select_resources() {
        let data = json!({"playurl":{"sources":{"quality20":"https://example.org/s.mp4","quality10":["https://example.org/h.mp4?x"]}},"download":[{"name":"a.pdf","url":"https://example.org/a.pdf"}],"subtitle":"https://example.org/b.srt"});
        assert_eq!(pick(&data, ""), Some("https://example.org/s.mp4"));
        let mut out = vec![];
        files(&data, [false, true, false], &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].0.ends_with(".srt"));
    }
}
