//! 轻语清单:启动、窗口、退出。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod db;
mod detail;
mod finder;
mod form;
mod remind;
mod schedule;
mod settings;
mod settings_page;
mod sidebar;
mod sync_ui;
mod tasks;
#[cfg(test)]
mod sync_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod time_tests;
mod theme_ui;
mod titlebar;
mod updater;
mod window;

use std::sync::Arc;

use gpui_kit::component::TitleBar;
use gpui_kit::*;

use crate::db::Db;
use crate::settings::{Dirs, SettingsFile};
use crate::titlebar::APP_NAME;
use crate::window::MainWindow;

const WIDTH: f32 = 1040.;
const HEIGHT: f32 = 700.;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 更新时先这样试一下新版本能不能在这台电脑上运行
    if args.first().is_some_and(|a| a == updater::VERSION_ARG) {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let dirs = match Dirs::from_env() {
        Ok(d) => d,
        Err(e) => fail(&e, true),
    };
    // 给 AI 客户端用:没有窗口,只转话。要在单实例之前,它总是和轻语清单同时运行
    if args.first().is_some_and(|a| a == api::MCP_ARG) {
        return api::mcp::stdio(&dirs.root);
    }
    let test = dirs.test;
    // 更新后重新启动的:等旧的退出,不然会以为已经开着一个
    let updated = args.iter().position(|a| a == updater::UPDATED_ARG);
    if let Some(pid) = updated.and_then(|i| args.get(i + 1)?.parse().ok()) {
        ::platform::instance::wait_exit(pid, 15_000);
    }
    match ::platform::instance::acquire(&::platform::instance::instance_key(&dirs.root)) {
        // 锁要一直持有到进程结束
        Ok(::platform::instance::Acquire::First(lock)) => {
            Box::leak(Box::new(lock));
        }
        Ok(::platform::instance::Acquire::AlreadyRunning) => {
            if !test {
                ::platform::instance::activate_window(APP_NAME);
            }
            return;
        }
        // 取不到锁时照常启动,不因此打不开程序
        Err(e) => eprintln!("{APP_NAME}:{e}"),
    }
    if test {
        // 测试模式下密钥只在内存里,不读也不写凭据管理器
        ::platform::secrets::use_memory_store();
    }
    if let Err(e) = std::fs::create_dir_all(&dirs.root) {
        fail(&format!("无法创建数据目录 {}:{e}", dirs.root.display()), test);
    }
    let db = match Db::open(&dirs.db(), &sync_ui::fingerprint(&dirs.root)) {
        Ok(d) => Arc::new(d),
        Err(e) => fail(&format!("清单数据库打不开，没有改动它：\n{}\n\n{e}", dirs.db().display()), test),
    };
    // 开机自动启动时不显示窗口,只待在托盘里
    let hidden = args.iter().any(|a| a == ::platform::autostart::FLAG);
    let cache = dirs.search_cache();
    let settings = SettingsFile::load(&dirs.settings());
    let theme = theme::Theme::preset(settings.now.theme).unwrap_or_default();

    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets::new(""));
    app.run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::set_locale("zh-CN");
        // 打包的字体要在应用主题(选界面字体)之前注册
        theme_ui::register_fonts(cx);
        theme_ui::apply(&theme, cx);
        window::bind_keys(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx))),
            window_min_size: Some(size(px(820.), px(500.))),
            show: !hidden,
            focus: !hidden,
            ..TitleBar::window_options()
        };
        let (handle, main) = gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| {
                let mut w = MainWindow::new(db, settings, test, window, cx);
                w.start_sync(window, cx);
                w.start_search(cache, cx);
                w.start_tray(cx);
                w.start_reminders(cx);
                w.start_api(cx);
                w.start_update(updated.is_some(), cx);
                w
            })
        })
        .expect("打开窗口失败");
        let _ = handle.update(cx, |_, window, cx| {
            // 标题栏是自己画的,但任务栏、Alt+Tab 显示的是它
            window.set_window_title(APP_NAME);
            if hidden {
                match remind::hwnd(window) {
                    // 之后不管从哪里显示它,大小都是对的
                    Some(h) if main.read(cx).tray.is_some() => remind::after(cx, move || ::platform::win::center(h, WIDTH, HEIGHT)),
                    // 没有托盘就没有地方能打开它
                    _ => window.activate_window(),
                }
            }
            let main = main.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let done = main.update(cx, |w, cx| {
                    let quit = w.closing(window, cx);
                    if quit {
                        w.quit(cx);
                    }
                    quit
                });
                done.unwrap_or(true)
            });
        });
        if !test && !hidden {
            cx.activate(true);
        }
    });
}

/// 启动不了:说明原因后退出
fn fail(text: &str, quiet: bool) -> ! {
    eprintln!("{APP_NAME}:{text}");
    if !quiet {
        ::platform::message(APP_NAME, text);
    }
    std::process::exit(2);
}
