//! 数据目录和设置文件(`settings.toml`)。

use std::path::{Path, PathBuf};

use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

/// 设置后改用这个目录,并进入测试模式:密钥只在内存里,不连 Dropbox,不抢前台
pub const DATA_DIR_VAR: &str = "QINGYU_PLAN_DATA_DIR";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub root: PathBuf,
    pub test: bool,
}

impl Dirs {
    /// `%APPDATA%\QingYuPlan`,或环境变量指定的目录(必须是绝对路径,不对时报错,不退回真实目录)
    pub fn from_env() -> Result<Dirs, String> {
        Self::decide(std::env::var_os(DATA_DIR_VAR).map(PathBuf::from), std::env::var_os("APPDATA").map(PathBuf::from))
    }

    fn decide(test: Option<PathBuf>, appdata: Option<PathBuf>) -> Result<Dirs, String> {
        match (test, appdata) {
            (Some(d), _) if d.is_absolute() => Ok(Dirs { root: d, test: true }),
            (Some(d), _) => Err(format!("{DATA_DIR_VAR} 应为绝对路径，而不是 {}", d.display())),
            (None, Some(a)) if a.is_absolute() => Ok(Dirs { root: a.join("QingYuPlan"), test: false }),
            _ => Err("找不到用户数据目录（APPDATA）".into()),
        }
    }

    pub fn db(&self) -> PathBuf {
        self.root.join("plan.db")
    }
    /// 搜索用的向量,可以删,会重新生成
    pub fn search_cache(&self) -> PathBuf {
        self.root.join("search.cache")
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.toml")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 主题编号(1 ~ 20)
    pub theme: u8,
    /// 清单里展开"已完成"
    pub show_done: bool,
    /// 收起来的文件夹
    pub closed_folders: Vec<String>,
    /// 没有准确时间的任务几点提醒(`HH:MM`)
    pub remind_at: String,
    /// 提醒时响一声
    pub chime: bool,
    /// 完成任务时的音效
    pub cheer: bool,
    /// 关掉窗口后留在托盘里,到时间照常提醒
    pub keep_running: bool,
    /// 说过一次"还在后台运行"了
    pub told_tray: bool,
    /// 自动检查、下载、换上新版本
    pub auto_update: bool,
    /// 让 AI 和别的程序连进来
    pub api: bool,
    /// 接口的端口;被占了时用后面的
    pub api_port: u16,
    /// 自动同步
    pub auto_sync: bool,
    /// 自己登记的 Dropbox 应用的 App key(不是秘密)
    pub dropbox_app_key: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: theme::DEFAULT_PRESET,
            show_done: true,
            closed_folders: Vec::new(),
            remind_at: "09:00".into(),
            chime: true,
            cheer: true,
            keep_running: true,
            told_tray: false,
            auto_update: true,
            api: false,
            api_port: 8737,
            auto_sync: true,
            dropbox_app_key: String::new(),
        }
    }
}

impl Settings {
    /// 没有准确时间的任务几点提醒
    pub fn all_day(&self) -> NaiveTime {
        NaiveTime::parse_from_str(&self.remind_at, "%H:%M").unwrap_or(NaiveTime::from_hms_opt(9, 0, 0).expect("合法的时间"))
    }
}

/// 设置和它的文件。读不出来时用默认值,并且不覆盖那个文件,留给用户检查
pub struct SettingsFile {
    pub now: Settings,
    path: PathBuf,
    pub error: Option<String>,
}

impl SettingsFile {
    pub fn load(path: &Path) -> SettingsFile {
        let (now, error) = match std::fs::read_to_string(path) {
            Ok(t) => match toml::from_str(&t) {
                Ok(s) => (s, None),
                Err(e) => (Settings::default(), Some(format!("设置文件读不出来，这次用默认设置，改动不会保存：{}", e.message()))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), None),
            Err(e) => (Settings::default(), Some(format!("设置文件读不出来，这次用默认设置，改动不会保存：{e}"))),
        };
        SettingsFile { now, path: path.to_path_buf(), error }
    }

    /// 数据目录
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(&self.path)
    }

    /// 先写临时文件再改名:中途断电不会留下半个文件
    pub fn save(&self) -> Result<(), String> {
        if self.error.is_some() {
            return Ok(());
        }
        let text = toml::to_string(&self.now).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &self.path)).map_err(|e| format!("设置没能保存：{e}"))
    }
}

/// App key 的样子:Dropbox 给的是 15 个小写字母和数字
pub fn clean_app_key(s: &str) -> Option<String> {
    let s = s.trim();
    ((8..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirs() {
        let d = |t: Option<&str>, a: Option<&str>| Dirs::decide(t.map(PathBuf::from), a.map(PathBuf::from));
        assert_eq!(d(None, Some(r"C:\Users\x\AppData\Roaming")).unwrap(), Dirs { root: r"C:\Users\x\AppData\Roaming\QingYuPlan".into(), test: false });
        assert_eq!(d(Some(r"E:\t"), Some(r"C:\a")).unwrap(), Dirs { root: r"E:\t".into(), test: true });
        assert!(d(Some("t"), Some(r"C:\a")).is_err());
        assert!(d(None, None).is_err());
    }

    #[test]
    fn file() {
        let dir = std::env::temp_dir().join(format!("qyplan-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.toml");
        let mut f = SettingsFile::load(&p);
        assert_eq!(f.now, Settings::default());
        f.now.theme = 17;
        f.now.remind_at = "08:30".into();
        f.save().unwrap();
        let now = SettingsFile::load(&p).now;
        assert_eq!((now.theme, now.all_day().to_string().as_str()), (17, "08:30:00"));
        // 旧版本的文件:新的设置用默认值
        std::fs::write(&p, "theme = 5\nremind_at = \"乱写的\"").unwrap();
        let now = SettingsFile::load(&p).now;
        assert_eq!((now.theme, now.keep_running, now.all_day().to_string().as_str()), (5, true, "09:00:00"));
        // 坏文件:用默认值,不覆盖
        std::fs::write(&p, "theme = [").unwrap();
        let mut f = SettingsFile::load(&p);
        assert!(f.error.is_some());
        f.now.theme = 3;
        f.save().unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "theme = [");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn app_key() {
        assert_eq!(clean_app_key(" abc123def456ghi \n"), Some("abc123def456ghi".into()));
        assert_eq!(clean_app_key("短"), None);
        assert_eq!(clean_app_key("has space in it"), None);
    }
}
