//! 让 AI 和别的程序操作清单:普通接口(HTTP)、MCP,和设置里的"接口"页。
//!
//! 接口的线程只负责收发;操作都交给界面线程做([`MainWindow::on_job`]),和用户自己点的走同一条路:
//! 同一个数据库连接,做完马上刷新界面、通知同步。

pub mod http;
pub mod mcp;
pub mod ops;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use serde_json::Value;
use sync::engine::Cmd;

use crate::db::random32;
use crate::theme_ui::{BtnKind, text_btn};
use crate::window::MainWindow;

/// `qingyuplan.exe mcp`
pub const MCP_ARG: &str = "mcp";
/// 等界面线程做完最多多久
const WAIT: Duration = Duration::from_secs(30);

type Outcome = Result<Value, ops::Fail>;

/// 接口的线程交给界面线程做的一件事
pub(crate) struct Job {
    name: String,
    args: Value,
    back: SyncSender<Outcome>,
}

#[derive(Default)]
pub(crate) struct ApiUi {
    pub server: Option<http::Server>,
    token: String,
    /// 刚复制了哪一项
    copied: Option<&'static str>,
    copied_n: u64,
    /// 有这个时,任务留在这里等测试来取
    #[cfg(test)]
    pub jobs: Option<async_channel::Receiver<Job>>,
}

fn new_token() -> String {
    random32().iter().map(|b| format!("{b:02x}")).collect()
}

impl MainWindow {
    /// 按设置打开或关掉接口
    pub(crate) fn start_api(&mut self, cx: &mut Context<Self>) {
        self.api.server = None;
        let dir = self.settings.dir().to_path_buf();
        if self.api.token.is_empty() {
            self.api.token = http::saved_token(&dir).unwrap_or_else(new_token);
        }
        if !self.settings.now.api {
            // 没开过的不留下文件
            if http::saved_token(&dir).is_some() {
                self.note_error(http::save(&dir, None, &self.api.token));
            }
            return;
        }
        let (tx, rx) = async_channel::unbounded::<Job>();
        let call: http::Caller = Arc::new(move |name: &str, args: Value| {
            let (back, done) = sync_channel(1);
            let job = Job { name: name.into(), args, back };
            let gone = || ops::Fail::Inner("轻语清单正在退出".into());
            tx.send_blocking(job).map_err(|_| gone())?;
            done.recv_timeout(WAIT).unwrap_or_else(|_| Err(ops::Fail::Inner("轻语清单没有及时回答，不知道这次有没有写成，请先查一下".into())))
        });
        match http::Server::start(self.settings.now.api_port, self.api.token.clone(), call) {
            Ok(s) => {
                self.note_error(http::save(&dir, Some(&s.url()), &self.api.token));
                self.api.server = Some(s);
            }
            Err(e) => {
                self.note_error(Err(e));
                return;
            }
        }
        // 测试的界面线程不许别的线程叫醒它,由测试自己来取
        #[cfg(test)]
        if let Some(keep) = &mut self.api.jobs {
            *keep = rx;
            return;
        }
        cx.spawn(async move |this, cx| {
            while let Ok(job) = rx.recv().await {
                if this.update(cx, |this, cx| this.on_job(job, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn note_error(&mut self, r: Result<(), String>) {
        if let Err(e) = r {
            self.error = Some(e.into());
        }
    }

    pub(crate) fn on_job(&mut self, job: Job, cx: &mut Context<Self>) {
        let r = self.run_op(&job.name, job.args, cx);
        // 对方不等了也没关系
        let _ = job.back.try_send(r);
    }

    /// 做一件事;有改动时刷新界面、通知同步
    pub(crate) fn run_op(&mut self, name: &str, args: Value, cx: &mut Context<Self>) -> Outcome {
        let at = ops::At { now: self.clock(), ms: self.clock_ms(), all_day: self.settings.now.all_day() };
        let (v, applied) = ops::call(&self.db, at, self.finder.index(), name, args)?;
        if applied.recorded {
            self.sync_send(Cmd::LocalChanged);
        }
        if applied.changed {
            self.reload(cx);
        }
        Ok(v)
    }

    pub(crate) fn toggle_api(&mut self, cx: &mut Context<Self>) {
        self.change_settings(cx, |s| s.api = !s.api);
        self.start_api(cx);
        if self.settings.now.api && self.api.server.is_none() {
            // 没能打开:开关回到关着,原因在下面的提示里
            self.change_settings(cx, |s| s.api = false);
        }
    }

    fn change_token(&mut self, cx: &mut Context<Self>) {
        self.api.token = new_token();
        let Some(s) = &self.api.server else { return };
        s.set_token(self.api.token.clone());
        let r = http::save(self.settings.dir(), Some(&s.url()), &self.api.token);
        self.note_error(r);
        self.mark_copied("api-new-token", cx);
    }

    fn copy(&mut self, id: &'static str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.mark_copied(id, cx);
    }

    /// 按钮上的字变成"已复制",过两秒变回来
    fn mark_copied(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.api.copied = Some(id);
        self.api.copied_n += 1;
        let n = self.api.copied_n;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                if this.api.copied_n == n {
                    this.api.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn render_api(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let page = v_flex().child(self.toggle(
            "set-api",
            self.settings.now.api,
            "允许 AI 和程序操作清单",
            "可以查看、添加、修改和删除清单和任务。只有这台电脑上的程序能连，而且要有令牌。轻语清单要开着，在托盘里也行",
            cx,
            Self::toggle_api,
        ));
        let Some(server) = &self.api.server else { return page };
        let copy = |id: &'static str, label: &'static str, text: String, cx: &mut Context<Self>| {
            let label = if self.api.copied == Some(id) { "已复制" } else { label };
            text_btn(id, label, BtnKind::Plain, true, look).on_click(cx.listener(move |this, _, _, cx| this.copy(id, text.clone(), cx)))
        };
        let part = |s: &'static str| div().pt(px(20.)).pb(px(2.)).text_size(px(12.)).text_color(look.paper_muted).child(s);
        let exe = std::env::current_exe().map(|e| e.display().to_string()).unwrap_or_default();
        let new_token = if self.api.copied == Some("api-new-token") { "已更换" } else { "更换" };
        page.child(part("AI（MCP）"))
            .child(self.setting("Claude Code", "复制命令，在终端里运行一次", copy("api-claude", "复制命令", claude_command(&exe), cx)))
            .child(self.setting("Claude 桌面版、Cursor 等", "复制配置，加进它的 MCP 配置文件，再重新打开它", copy("api-config", "复制配置", mcp_config(&exe), cx)))
            .child(part("其他程序（HTTP）"))
            .child(self.setting("接口地址", format!("{}/api，打开它能看到全部用法", server.url()), copy("api-url", "复制地址", format!("{}/api", server.url()), cx)))
            .child(self.setting(
                "令牌",
                "放在请求头里：Authorization: Bearer 令牌。拿到它就能改你的清单，不要发给别人；更换后旧的马上失效",
                h_flex()
                    .gap(px(8.))
                    .child(text_btn("api-new-token", new_token, BtnKind::Plain, true, look).on_click(cx.listener(|this, _, _, cx| this.change_token(cx))))
                    .child(copy("api-token", "复制令牌", self.api.token.clone(), cx)),
            ))
    }
}

/// `claude mcp add` 的用法:名字、命令、参数
fn claude_command(exe: &str) -> String {
    format!("claude mcp add --scope user qingyuplan \"{exe}\" {MCP_ARG}")
}

fn mcp_config(exe: &str) -> String {
    serde_json::to_string_pretty(&serde_json::json!({ "mcpServers": { "qingyuplan": { "command": exe, "args": [MCP_ARG] } } })).unwrap_or_default()
}
