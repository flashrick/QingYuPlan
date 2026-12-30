# <img src="docs/logo.svg" width="32" alt=""> 轻语清单

用 [GPUI](https://www.gpui.rs/) 写的 Windows 清单软件:本地优先,可以经你自己的 Dropbox 在几台电脑之间同步。主题和同步方式来自[轻语词典](https://github.com/flashrick/QingYuDict)。

![四款主题下的轻语清单](docs/screenshot.png)

## 功能

- **智能视图**:今天(含已过期)、7 天内、计划(按 已过期 / 今天 / 明天 / 本周 / 以后 分组)、重要、全部、已完成。
- **清单和文件夹**:清单可以选 emoji 头像,上下拖动排序,拖到文件夹上放进去;文件夹可以收起。删掉文件夹,里面的清单还在。
- **任务**:子任务、时间、备注、星标;按住任务拖动可以排序,拖到侧栏可以移到别的清单、排到今天或标为重要;右键有常用操作。
- **时间、提醒、重复**:见[下面](#时间和提醒)。
- **按顺序的子任务**:打开"按顺序完成"后,上面的没做完,下面的就锁着;拖动可以调整先后。
- **搜索**:记不清名字也能找到,见[下面](#搜索)。
- **完成的音效**:勾掉任务时响一小段,子任务的更短;可以在 设置 · 通用 里关掉。
- **撤销**:完成、删除、清除日期后 10 秒内可以撤销。
- **20 款主题**:瑞士排版、日式留白、Linear 风、德式功能主义、可爱风,各四款配色。
- **Dropbox 同步**:离线照常使用,联网后自动合并。
- **给 AI 和程序用的接口**:MCP 和 HTTP 都有,可以增删读改清单和任务,见[下面](#让-ai-和程序操作清单)。
- **自动更新**:后台下载新版本,不打断你;也可以手动检查,见[下面](#更新)。

| 快捷键 | |
| --- | --- |
| `Ctrl+N` | 添加任务 |
| `Ctrl+F` | 搜索 |
| `Ctrl+D` | 给选中的任务选日期 |
| `Ctrl+Z` | 撤销上一步 |
| `↑` `↓`、`空格`、`Enter`、`Delete` | 在列表里移动、完成、打开详情、删除 |
| `Ctrl+,` | 设置 |
| `Esc` | 关闭详情、清空搜索、离开设置 |

## 安装

在 [Releases](https://github.com/flashrick/QingYuPlan/releases/latest) 下载 `QingYuPlan-v…-win-x64.zip`,解压到任意文件夹,运行 `qingyuplan.exe`。需要 Windows 10/11(64 位)。程序没有数字签名,第一次运行时如果出现"Windows 已保护你的电脑",点"更多信息" → "仍要运行"。

从源码运行需要 Rust 1.95 以上:

```powershell
cargo run --release -p app
```

数据在 `%APPDATA%\QingYuPlan\`:`plan.db`(清单)、`settings.toml`(主题等设置)、`search.cache`(搜索用的向量,可以删),打开过接口的还有 `api.json`(接口的地址和令牌)。

## 更新

启动 1 分钟后检查一次,之后每 6 小时一次。有新版本就在后台下载,然后等不打扰你的时候换上:

- 窗口关到托盘里时,过一两分钟自动换上,重新启动后还在托盘里;
- 右键托盘图标退出时换上,下次打开就是新的;
- 不想等,点标题栏上的"重启更新"。

手动检查在 设置 · 关于 里。自动更新可以在 设置 · 通用 里关掉,关掉以后不会自己连 GitHub,手动检查到新版本再点一下才下载。放在 Program Files 这类不能写的文件夹里、或者从源码编译的,只提示有新版本,要自己下载。

只从这个仓库的 GitHub Releases 下载;安装包的 SHA-256 要和 GitHub 给的一致,新程序还要先在这台电脑上试着运行一下,都通过才换。检查时只发送程序的名字和版本号。

## 时间和提醒

在任务详情里设置,默认都不设:

- **日期和时间**:点"添加日期",在月历里选日子;要准确时间就在右边输入,或从列表里选。只选时间的,日期就是今天。
- **提醒**:可以勾好几个 —— 准时、提前 5 / 15 / 30 分钟、1 / 2 小时、1 / 2 / 3 天、1 周。只有日期的任务按早上 9 点算,可以在 设置 · 提醒 里改。
- **重复**:每多少分钟、小时、天、周、月或年。每月按日期算:12 月 26 日的下一次是 1 月 26 日;31 日遇到没有 31 日的月份,用那个月的最后一天,之后再回到 31 日。到了下一次,任务和它的子任务都变回没完成。

到时间后屏幕右下角出现提醒,不抢走正在用的窗口的焦点,处理之前一直在:

<img src="docs/reminder.png" width="373" alt="屏幕右下角的提醒:完成、推迟、今天不做、看详情">

| 按钮 | |
| --- | --- |
| 完成 | 这一次做完了 |
| 推迟 | 5 分钟到 12 小时后,或明天再提醒 |
| 今天不做 / 跳过这次 | 只有重复的任务有:直接换到下一次 |
| 看详情,或点提醒的文字 | 打开主窗口,定位到这个任务,可以看完整的备注 |
| × | 知道了;后面还勾了别的提醒的话,照常提醒 |

程序开着才能提醒,所以关掉窗口后它留在任务栏右下角的托盘里;右键托盘图标可以退出。Windows 11 会把新图标收进 `^` 里,把它拖到任务栏上就会一直显示。设置 · 通用 里可以改成关窗口就退出,或让它开机时自动在后台启动。

电脑关着或睡眠时错过的提醒,打开后会补上。几台电脑同步时,在一台上处理过的提醒,同步后别的电脑上也会消失。

## 搜索

想到什么就搜什么,不用记得原来的名字:

| 记得的 | 搜 | 找到 |
| --- | --- | --- |
| 大概的意思 | 过年的车票 | 订春节回家的火车票 |
| 几个不连着的字 | 牙医复查 | 给牙医打电话预约复查 |
| 简称 | 季报 | 整理季度报告,发给团队确认 |
| 中文,任务是英文写的 | 取消会员 | Cancel Netflix subscription |
| 拼音或首字母 | yayi、xqhz | 给牙医打电话…、续签护照 |
| 写错的字 | 续签护罩、databse | 续签护照、Upgrade the database… |
| 大概的时间、状态 | 上周加的证件、做完的 体检 | 符合的排在前面,别的也留着 |

标题、子任务、备注都会搜。名字对得上的列在上面,意思相近的列在"可能相关"里。

"意思"靠程序自带的语义模型 [bge-small-zh-v1.5](https://huggingface.co/BAAI/bge-small-zh-v1.5),在本机运行,不联网,任务内容不会为此上传。它把任务和搜索词都变成向量,再比方向 —— 就是 RAG 里"检索"的那一半;清单要的是找到原来那条任务,所以没有让大模型再生成回答。向量存在数据目录的 `search.cache`,删了会重新生成,不参与同步。

效果用 `crates/search/tests/` 里 114 个模拟任务、145 个问法来量,改了规则或词表后跑一遍:

```powershell
cargo run --release -p search --example eval -- test
```

近义词和中英对照在 `crates/search/src/words.txt`,一行一组,可以自己加。

## 让 AI 和程序操作清单

默认关着。在 设置 · 接口 里打开"允许 AI 和程序操作清单";轻语清单要开着,关到托盘里也行。只监听本机的 `127.0.0.1`,每个请求都要带令牌(只有用法说明 `/api` 不用),网页上的脚本连不进来。

### AI(MCP)

Claude Code 在终端里运行一次(设置里可以直接复制,路径已经填好):

```powershell
claude mcp add --scope user qingyuplan "C:\路径\qingyuplan.exe" mcp
```

Claude 桌面版、Cursor 等,加进它们的 MCP 配置文件:

```json
{
  "mcpServers": {
    "qingyuplan": { "command": "C:\\路径\\qingyuplan.exe", "args": ["mcp"] }
  }
}
```

然后就可以说"把明天要做的列出来""新建一个旅行清单,加上订票和订酒店,出发前一天提醒我"。支持 HTTP 的客户端也可以直接连 `http://127.0.0.1:8737/mcp`,请求头里带令牌。

工具有 16 个:

| | |
| --- | --- |
| 清单 | `list_lists`、`create_list`、`update_list`、`delete_list` |
| 文件夹 | `create_folder`、`update_folder`、`delete_folder` |
| 任务 | `find_tasks`、`get_task`、`create_task`、`update_task`、`delete_task` |
| 子任务 | `add_step`、`update_step`、`delete_step` |
| 恢复删掉的 | `restore` |

### 普通接口(HTTP + JSON)

地址和令牌在 设置 · 接口 里复制,也写在 `%APPDATA%\QingYuPlan\api.json` 里。端口是 8737,被占了就用后面的;想固定成别的,先退出程序,再改 `settings.toml` 里的 `api_port`。

```powershell
$api = Get-Content "$env:APPDATA\QingYuPlan\api.json" | ConvertFrom-Json
$h = @{ Authorization = "Bearer $($api.token)" }
$body = '{"title": "交房租", "due": "2027-01-05", "time": "09:30", "repeat": {"unit": "month"}, "remind": [0, 30]}'
Invoke-RestMethod "$($api.url)/api/tasks" -Method Post -Headers $h -ContentType 'application/json; charset=utf-8' -Body $body
Invoke-RestMethod "$($api.url)/api/tasks?due_to=2027-01-05" -Headers $h
```

| 地址 | 方法 | |
| --- | --- | --- |
| `/api` | GET | 列出全部地址 |
| `/api/lists` | GET、POST | 全部清单和文件夹;新建:`name`,可选 `emoji`、`folder` |
| `/api/lists/{编号}` | GET、PATCH、DELETE | 删除时里面的任务一起删 |
| `/api/folders`、`/api/folders/{编号}` | POST;PATCH、DELETE | `name`。删除时里面的清单回到最外层 |
| `/api/tasks` | GET、POST | 查找:`q`、`list`、`due_from`、`due_to`、`star`、`done`、`limit`、`offset`;添加用下面的字段 |
| `/api/tasks/{编号}` | GET、PATCH、DELETE | |
| `/api/tasks/{编号}/steps` | POST | 添加子任务:`title` |
| `/api/steps/{编号}` | PATCH、DELETE | 子任务:`title`、`done` |
| `/api/restore/{编号}` | POST | 恢复删掉的清单(连同和它一起删掉的任务)、文件夹、任务、子任务 |
| `/api/call/{工具名}` | POST | 按 MCP 的工具名调用,参数全放在内容里 |

任务的字段,修改时只改给出的几项,`null` 是去掉:

| 字段 | |
| --- | --- |
| `title`、`note`、`star`、`done` | 标题、备注、标为重要、完成了没有 |
| `list` | 清单的编号或名字,收集箱是 `inbox` |
| `due`、`time` | `2026-12-31`、`09:30`,都是本机时间 |
| `repeat` | `{"every": 2, "unit": "week"}`;`unit` 是 `minute`、`hour`、`day`、`week`、`month`、`year` |
| `remind` | 提前几分钟提醒,如 `[0, 30]` |
| `steps`、`ordered` | 子任务的标题(只在添加时)、子任务要按顺序完成 |

`GET /api/tasks` 默认只给没完成的,`done=true` 是已完成的,`done=any` 是全部。写错的字段名、格式不对的日期会返回 400 并说明哪里不对,不会只写进去一半。错误的样子是 `{"error": {"code": "bad_request", "message": "…"}}`,状态码有 400、401、403、404、405、409、413。

## 开启同步

同步用的是你自己的 Dropbox 应用,只能访问它自己的应用文件夹。登记一次,几台电脑填同一个 App key:

1. 打开 <https://www.dropbox.com/developers/apps>,点 **Create app**,选 **Scoped access** 和 **App folder**。
2. 在 **Permissions** 里勾上 `account_info.read`、`files.metadata.read`、`files.content.read`、`files.content.write`,点 **Submit**。
3. 在 **Settings** 里确认 **Allow public clients (Implicit Grant & PKCE)** 是 **Allow**,复制 **App key**(不需要 App secret)。
4. 在轻语清单的 设置 · 同步 里填上 App key,点"连接 Dropbox"。

也可以把 App key 写进 `crates/sync/src/lib.rs` 的 `DROPBOX_APP_KEY` 再编译,使用的人就不用自己填。不要用轻语词典的 App key:两个程序会写同一个文件夹。

**怎么合并**:每台电脑只往自己的日志里追加操作,再读别人的日志。每个字段各自以最后一次修改为准,所以两台电脑同时改同一个任务的标题和日期,两处都会留下。第一次连接时两边的清单合在一起,同名的清单合成一个。

刷新令牌保存在 Windows 凭据管理器里,不写进文件。

## 代码

| crate | |
| --- | --- |
| `crates/sync` | 数据库、操作日志、合并规则、Dropbox 传输和同步线程 |
| `crates/plan` | 清单的数据模型:视图、分组、排序、重复和提醒的时间。不依赖界面 |
| `crates/search` | 搜索:字面、拼音、错字、近义词、时间,以及语义模型的推理和缓存 |
| `crates/update` | 自动更新:检查 GitHub Releases、下载校验、换掉程序文件 |
| `crates/theme` | 20 款主题的数据和打包的字体 |
| `crates/platform` | Windows 接口:凭据管理器、单实例、托盘、开机启动、窗口位置 |
| `crates/app` | 界面,以及给 AI 和程序用的接口(`src/api`) |

```powershell
cargo test                 # 全部测试;界面测试不打开真实窗口,同步测试用本机的假 Dropbox
cargo clippy --all-targets -- -D warnings
powershell -ExecutionPolicy Bypass -File tools\sandbox\shots.ps1   # 在 Windows 沙盒里截图;-Parts Remind,Close 只试提醒、托盘和关闭按钮,Api 试接口和 MCP,Update 真的更新一次
```

环境变量 `QINGYU_PLAN_DATA_DIR`(绝对路径)可以换一个数据目录并进入测试模式:密钥只在内存里,不连 Dropbox。

### 发布新版本

1. 改根 `Cargo.toml` 的 `version`,编译一次(更新 `Cargo.lock`),写 `docs/发布说明/v<版本>.md`,提交到 `main`。
2. 推送标签:

```powershell
git tag v0.2.0
git push origin v0.2.0
```

GitHub Actions(`.github/workflows/release.yml`)会跑检查和测试、打包、创建 Release,大家的程序在 6 小时内就会发现。只想在本机打包试试:`powershell -ExecutionPolicy Bypass -File tools\release.ps1`。

## 许可

MIT。打包的字体 Inter、Nunito 使用 SIL OFL 1.1,许可文件在 `crates/theme/fonts/`。语义模型 bge-small-zh-v1.5(BAAI)使用 MIT,许可文件在 `crates/search/model/`;`tools/gen_model.py` 把原模型压成程序里用的格式。
