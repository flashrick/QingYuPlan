//! 检查和下载。都会阻塞,由界面一侧放到后台线程上调用。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::release::{Check, Release, Trust, parse_latest};
use crate::{LATEST_URL, Version};

const MAX_REDIRECTS: usize = 5;

pub struct Client {
    http: reqwest::Client,
    url: String,
    trust: Trust,
}

fn why(e: reqwest::Error) -> String {
    // 跳转被拦下时,reqwest 把策略返回的错误包在里面
    let mut from: Option<&dyn std::error::Error> = Some(&e);
    while let Some(s) = from {
        if let Some(u) = s.downcast_ref::<Untrusted>() {
            return u.to_string();
        }
        from = s.source();
    }
    if e.is_timeout() { "连接 GitHub 超时".into() } else { "连不上 GitHub，检查一下网络".into() }
}

#[derive(Debug)]
struct Untrusted;

impl std::fmt::Display for Untrusted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("下载被转到了不可信的地址，已经停下")
    }
}

impl std::error::Error for Untrusted {}

fn run<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?.block_on(work)
}

impl Client {
    pub fn github(current: Version) -> Result<Client, String> {
        Self::new(LATEST_URL, Trust::GitHub, current)
    }

    /// `url`:最新发布的接口。请求里只带程序名和版本号
    pub fn new(url: &str, trust: Trust, current: Version) -> Result<Client, String> {
        let policy = reqwest::redirect::Policy::custom(move |a| {
            if a.previous().len() <= MAX_REDIRECTS && trust.allows(a.url().as_str()) { a.follow() } else { a.error(Untrusted) }
        });
        let http = reqwest::Client::builder()
            .user_agent(format!("QingYuPlan/{current}"))
            .redirect(policy)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(why)?;
        if !trust.allows(url) {
            return Err(Untrusted.to_string());
        }
        Ok(Client { http, url: url.into(), trust })
    }

    /// 有没有比 `current` 新的
    pub fn check(&self, current: Version) -> Result<Check, String> {
        run(async {
            let get = self.http.get(&self.url).header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28");
            let r = get.timeout(Duration::from_secs(30)).send().await.map_err(why)?;
            let status = r.status().as_u16();
            parse_latest(status, &r.text().await.map_err(why)?, self.trust, current)
        })
    }

    /// 下载安装包到 `dir`,边下边算 SHA-256。不一致、超长、出错时删掉写了一半的文件。`progress`:下载了多少字节
    pub fn download(&self, r: &Release, dir: &Path, progress: &dyn Fn(u64)) -> Result<PathBuf, String> {
        let io = |e: std::io::Error| format!("安装包没能保存：{e}");
        std::fs::create_dir_all(dir).map_err(io)?;
        let dest = dir.join(&r.asset);
        // 已经下好了
        if sha256_file(&dest).is_ok_and(|s| s == r.sha256) {
            progress(r.size);
            return Ok(dest);
        }
        if !self.trust.allows(&r.url) {
            return Err(Untrusted.to_string());
        }
        let part = dir.join(format!("{}.part", r.asset));
        let done = run(self.fetch(r, &part, progress)).and_then(|()| std::fs::rename(&part, &dest).map_err(io));
        if done.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        done.map(|()| dest)
    }

    async fn fetch(&self, r: &Release, part: &Path, progress: &dyn Fn(u64)) -> Result<(), String> {
        let io = |e: std::io::Error| format!("安装包没能保存：{e}");
        let mut resp = self.http.get(&r.url).send().await.map_err(why)?;
        if resp.status().as_u16() != 200 {
            return Err(format!("安装包下载不了（{}）", resp.status().as_u16()));
        }
        let mut file = std::fs::File::create(part).map_err(io)?;
        let mut hash = Sha256::new();
        let mut got = 0;
        while let Some(chunk) = resp.chunk().await.map_err(why)? {
            got += chunk.len() as u64;
            if got > r.size {
                return Err("安装包比说好的大，已经停下".into());
            }
            hash.update(&chunk);
            file.write_all(&chunk).map_err(io)?;
            progress(got);
        }
        file.sync_all().map_err(io)?;
        if hex(&hash.finalize()) == r.sha256 { Ok(()) } else { Err("安装包校验不对，已经删掉".into()) }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// 文件的 SHA-256(小写十六进制)
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut h)?;
    Ok(hex(&h.finalize()))
}
