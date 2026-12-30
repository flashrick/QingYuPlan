//! GitHub "最新发布"的解析,和可信的地址。

use serde_json::Value;
use url::{Host, Url};

use crate::{Version, asset_name};

/// 安装包大小的上限
pub const MAX_ASSET: u64 = 200 * 1024 * 1024;

/// 哪些地址可信
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// `https://github.com`、`https://api.github.com` 和 `https://*.githubusercontent.com`
    GitHub,
    /// 只信本机;测试用的假 GitHub。正式版里没有
    #[cfg(debug_assertions)]
    Loopback,
}

impl Trust {
    pub fn allows(self, url: &str) -> bool {
        let Ok(u) = Url::parse(url) else { return false };
        if !u.username().is_empty() || u.password().is_some() {
            return false;
        }
        match (self, u.host()) {
            (Trust::GitHub, Some(Host::Domain(h))) => {
                u.scheme() == "https" && u.port().is_none() && (h == "github.com" || h == "api.github.com" || h.ends_with(".githubusercontent.com"))
            }
            #[cfg(debug_assertions)]
            (Trust::Loopback, Some(Host::Ipv4(ip))) => u.scheme() == "http" && ip.is_loopback(),
            _ => false,
        }
    }
}

/// 一个可以安装的发布
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub asset: String,
    pub url: String,
    pub size: u64,
    /// 小写十六进制
    pub sha256: String,
}

/// 检查的结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    UpToDate,
    Available(Release),
    /// 有更高的版本,但安装包不合格:不安装
    Rejected(String),
}

/// 解析 `releases/latest` 的回应
pub fn parse_latest(status: u16, body: &str, trust: Trust, current: Version) -> Result<Check, String> {
    match status {
        200 => {}
        // 还没有任何发布
        404 => return Ok(Check::UpToDate),
        403 | 429 => return Err("GitHub 暂时不让访问（次数太多），过一会儿再试".into()),
        s => return Err(format!("GitHub 的回应不对（{s}）")),
    }
    let root: Value = serde_json::from_str(body).map_err(|_| "GitHub 的回应不对（不是 JSON）")?;
    if root["draft"] == true || root["prerelease"] == true {
        return Ok(Check::UpToDate);
    }
    let tag = root["tag_name"].as_str().unwrap_or_default();
    let Some(version) = Version::parse_tag(tag) else { return Ok(Check::Rejected(format!("版本号 {tag} 看不懂"))) };
    if version <= current {
        return Ok(Check::UpToDate);
    }
    let reject = |why: &str| Ok(Check::Rejected(format!("新版本 {tag} 还不能用：{why}")));
    let asset = asset_name(tag);
    let Some(a) = root["assets"].as_array().and_then(|a| a.iter().find(|a| a["name"] == asset.as_str())) else {
        return reject("安装包还没有传上去");
    };
    let url = a["browser_download_url"].as_str().unwrap_or_default();
    if !trust.allows(url) {
        return reject("下载地址不可信");
    }
    let sha = a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).unwrap_or_default().to_ascii_lowercase();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return reject("没有 SHA-256 校验值");
    }
    let size = a["size"].as_u64().unwrap_or(0);
    if size == 0 || size > MAX_ASSET {
        return reject("安装包的大小不对");
    }
    Ok(Check::Available(Release { version, asset, url: url.into(), size, sha256: sha }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHA: &str = "7f3aa62cfac7340cb79120a404e1da1fe8ae0017e71974225641b33478022519";
    const CUR: Version = Version::new(0, 1, 0);

    fn sample(tag: &str) -> Value {
        json!({
            "tag_name": tag, "draft": false, "prerelease": false,
            "assets": [
                { "name": "other.txt", "browser_download_url": "https://github.com/x", "size": 3, "digest": format!("sha256:{SHA}") },
                { "name": asset_name(tag), "browser_download_url": format!("https://github.com/flashrick/QingYuPlan/releases/download/{tag}/{}", asset_name(tag)), "size": 1234, "digest": format!("sha256:{}", SHA.to_uppercase()) },
            ],
        })
    }

    fn parse(v: &Value) -> Check {
        parse_latest(200, &v.to_string(), Trust::GitHub, CUR).unwrap()
    }

    #[test]
    fn latest() {
        let Check::Available(r) = parse(&sample("v0.1.1")) else { panic!() };
        assert_eq!((r.version, r.asset.as_str(), r.size, r.sha256.as_str()), (Version::new(0, 1, 1), "QingYuPlan-v0.1.1-win-x64.zip", 1234, SHA));
        for tag in ["v0.1.0", "v0.0.9"] {
            assert_eq!(parse(&sample(tag)), Check::UpToDate, "{tag}");
        }
        for flag in ["draft", "prerelease"] {
            let mut v = sample("v0.2.0");
            v[flag] = true.into();
            assert_eq!(parse(&v), Check::UpToDate, "{flag}");
        }
        assert_eq!(parse_latest(404, "", Trust::GitHub, CUR), Ok(Check::UpToDate));
        for (status, body) in [(403, ""), (429, ""), (502, ""), (200, "<html>")] {
            assert!(parse_latest(status, body, Trust::GitHub, CUR).is_err(), "{status}");
        }
    }

    #[test]
    fn rejected() {
        for (field, value) in [
            ("name", json!("QingYuPlan-v0.2.0-win-arm64.zip")),
            ("browser_download_url", json!("https://evil.example/x.zip")),
            ("digest", Value::Null),
            ("digest", json!("md5:abc")),
            ("digest", json!(format!("sha256:{}", &SHA[1..]))),
            ("size", json!(0)),
            ("size", json!(MAX_ASSET + 1)),
        ] {
            let mut v = sample("v0.2.0");
            v["assets"][1][field] = value.clone();
            assert!(matches!(parse(&v), Check::Rejected(_)), "{field} {value}");
        }
        assert!(matches!(parse(&sample("v0.2")), Check::Rejected(_)));
    }

    #[test]
    fn trust() {
        for good in ["https://github.com/a/b/releases/download/v1/x.zip", "https://GitHub.com/x", "https://release-assets.githubusercontent.com/x?sig=1"] {
            assert!(Trust::GitHub.allows(good), "{good}");
        }
        for bad in [
            "http://github.com/x",
            "https://evilgithub.com/x",
            "https://githubusercontent.com.evil.com/x",
            "https://user@github.com/x",
            "https://github.com:8443/x",
            "https://140.82.112.3/x",
            "ftp://github.com/x",
            "",
        ] {
            assert!(!Trust::GitHub.allows(bad), "{bad}");
        }
        assert!(Trust::Loopback.allows("http://127.0.0.1:80/x"));
        assert!(!Trust::Loopback.allows("http://localhost/x") && !Trust::Loopback.allows("https://github.com/x"));
    }
}
