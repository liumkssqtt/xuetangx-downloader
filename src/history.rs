use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Default)]
pub struct Record {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub dest: PathBuf,
    pub ids: Vec<String>,
    pub height: u32,
    pub kinds: [bool; 3],
    pub threads: usize,
    pub status: String,
}
pub struct History {
    pub records: Vec<Record>,
    path: PathBuf,
    next_id: u64,
}

impl Record {
    fn sanitize(mut self) -> Option<Self> {
        let mut url = reqwest::Url::parse(self.url.trim()).ok()?;
        if url.origin().ascii_serialization() != "https://next.xuetangx.com"
            || !url.path().starts_with("/learn/space/")
            || !url.username().is_empty()
            || url.password().is_some()
            || !self.dest.is_absolute()
        {
            return None;
        }
        url.set_query(None);
        url.set_fragment(None);
        self.url = url.to_string();
        self.threads = self.threads.clamp(1, 8);
        self.ids.retain(|s| s.parse::<u64>().is_ok());
        if self.ids.is_empty() || !self.kinds.contains(&true) || self.height > 16384 {
            return None;
        }
        Some(self)
    }
    fn decode(v: Value) -> Option<Self> {
        Self {
            id: v["id"].as_u64().unwrap_or(0),
            title: v["title"].as_str()?.into(),
            url: v["url"].as_str()?.into(),
            dest: v["dest"].as_str()?.into(),
            ids: serde_json::from_value(v["ids"].clone()).ok()?,
            height: v["height"].as_u64()?.try_into().ok()?,
            kinds: serde_json::from_value(v["kinds"].clone()).ok()?,
            threads: v["threads"].as_u64()?.try_into().ok()?,
            status: v["status"].as_str()?.into(),
        }
        .sanitize()
    }
}
impl History {
    pub fn load(home: &Path) -> Self {
        let path = home.join("下载历史.json");
        let read = |p: &Path| {
            fs::read(p)
                .ok()
                .and_then(|data| serde_json::from_slice::<Vec<Value>>(&data).ok())
        };
        let mut records: Vec<Record> = read(&path)
            .or_else(|| read(&path.with_extension("json.bak")))
            .unwrap_or_default()
            .into_iter()
            .filter_map(Record::decode)
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut next_id = records
            .iter()
            .map(|r| r.id)
            .max()
            .unwrap_or(0)
            .wrapping_add(1)
            .max(1);
        for r in &mut records {
            if r.id == 0 || !seen.insert(r.id) {
                r.id = 0;
            }
        }
        for r in records.iter_mut().filter(|r| r.id == 0) {
            while !seen.insert(next_id) {
                next_id = next_id.wrapping_add(1).max(1);
            }
            r.id = next_id;
            next_id = next_id.wrapping_add(1).max(1);
        }
        Self {
            records,
            path,
            next_id,
        }
    }
    fn save(&mut self, records: Vec<Record>) -> Result<()> {
        let data:Vec<_>=records.iter().map(|r|json!({"id":r.id,"title":r.title,"url":r.url,"dest":r.dest,"ids":r.ids,"height":r.height,"kinds":r.kinds,"threads":r.threads,"status":r.status})).collect();
        let temp = self
            .path
            .with_extension(format!("{}.tmp", std::process::id()));
        let bytes = serde_json::to_vec(&data)?;
        let write = |path: &Path| -> Result<()> {
            let mut f = fs::File::create(&temp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&temp, path)?;
            Ok(())
        };
        write(&self.path)?;
        if write(&self.path.with_extension("json.bak")).is_err() {
            let _ = fs::remove_file(self.path.with_extension("json.bak"));
        }
        self.records = records;
        Ok(())
    }
    pub fn push(&mut self, r: Record) -> Result<u64> {
        let mut r = r.sanitize().context("下载记录参数无效")?;
        let mut records = self.records.clone();
        let mut id = self.next_id;
        while records.iter().any(|r| r.id == id) {
            id = id.wrapping_add(1).max(1);
        }
        r.id = id;
        r.status = "未完成".into();
        records.insert(0, r);
        self.save(records)?;
        self.next_id = id.wrapping_add(1).max(1);
        Ok(id)
    }
    pub fn finish(&mut self, id: u64, status: &str) -> Result<()> {
        let mut records = self.records.clone();
        records
            .iter_mut()
            .find(|r| r.id == id)
            .context("下载记录不存在")?
            .status = status.into();
        self.save(records)
    }
    pub fn remove(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.records.len(), "下载记录不存在");
        let mut records = self.records.clone();
        records.remove(index);
        self.save(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_order_and_legacy_recovery() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("coursebox-legacy-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let row = json!({"title":"旧任务", "url":"https://next.xuetangx.com/learn/space/A/B/12", "dest":dir, "ids":["7"], "height":0, "kinds":[true,false,false], "threads":3,"status":"未完成"});
        let path = dir.join("下载历史.json");
        fs::write(&path, serde_json::to_vec(&[&row, &row])?)?;
        let mut h = History::load(&dir);
        let old = h.records[0].id;
        assert_ne!(old, 0);
        assert_ne!(old, h.records[1].id);
        let newer = h.push(h.records[0].clone())?;
        assert_ne!(old, newer);
        h.finish(old, "完成")?;
        let mut h = History::load(&dir);
        assert_eq!(h.records[0].status, "未完成");
        assert_eq!(h.records[1].status, "完成");
        h.remove(1)?;
        let latest = h.push(h.records[0].clone())?;
        assert_ne!(latest, old);
        assert!(h.finish(old, "失败").is_err());
        h.finish(newer, "已取消")?;
        fs::write(&path, "[")?;
        let h = History::load(&dir);
        assert_eq!(h.records[0].id, latest);
        assert_eq!(h.records[0].status, "未完成");
        assert_eq!(h.records[1].status, "已取消");
        fs::remove_dir_all(dir)?;
        Ok(())
    }
    #[test]
    fn recover_last_good_snapshot_after_truncated_write() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("coursebox-restore-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let mut h = History::load(&dir);
        h.push(Record {
            url: "https://next.xuetangx.com/learn/space/A/B/12".into(),
            dest: dir.clone(),
            ids: vec!["7".into()],
            kinds: [true, false, false],
            status: "未完成".into(),
            ..Default::default()
        })?;
        fs::write(&h.path, "[{\"title\":")?;
        let mut recovered = History::load(&dir);
        assert_eq!(recovered.records.len(), 1);
        assert_eq!(recovered.records[0].status, "未完成");
        recovered.remove(0)?;
        fs::write(&h.path, "[")?;
        assert!(History::load(&dir).records.is_empty());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
    #[test]
    fn history_roundtrip() -> Result<()> {
        let home = std::env::temp_dir().join(format!("coursebox-test-{}", std::process::id()));
        fs::create_dir_all(&home)?;
        let mut h = History::load(&home);
        let task = Record {
            url: "https://next.xuetangx.com/learn/space/A/B/12/video/34?token=secret#fragment"
                .into(),
            dest: home.clone(),
            ids: vec!["34".into()],
            kinds: [true, false, true],
            height: 576,
            threads: 99,
            ..Default::default()
        };
        h.push(task.clone())?;
        let id = h.push(Record {
            title: "第二次".into(),
            ..task
        })?;
        h.finish(id, "完成")?;
        assert!(!fs::read_to_string(&h.path)?.contains("secret"));
        let mut h = History::load(&home);
        assert_eq!(h.records[0].title, "第二次");
        assert_eq!(h.records[0].status, "完成");
        assert_eq!(h.records[0].threads, 8);
        assert_eq!(h.records[0].height, 576);
        assert_eq!(h.records[0].kinds, [true, false, true]);
        h.remove(0)?;
        assert_eq!(History::load(&home).records.len(), 1);
        fs::remove_file(h.path.with_extension("json.bak"))?;
        fs::remove_file(h.path)?;
        fs::remove_dir(home)?;
        Ok(())
    }
}
