# 在沙盒里运行:打开程序、点击、截图。由 shots.ps1 调用,不单独使用。
# Parts:First、Pages、Themes、Search、Remind、Close、Api、Update,用逗号隔开,一次启动依次跑完。
# First 要在没有数据时跑,放在 Remind、Close、Api、Update 前面
param([string]$Parts = 'First,Pages,Themes')
$ErrorActionPreference = 'Stop'
$log = 'C:\qy\log.txt'
function Log($t) { Add-Content $log $t -Encoding UTF8 }
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class W {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool p);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
}
'@
# 按真实像素取坐标和截图;点击的坐标用逻辑像素写,乘上缩放
[void][W]::SetThreadDpiAwarenessContext([IntPtr](-4))
$script:k = 1.0
$script:p = $null
$script:r = New-Object W+RECT
function Open([int]$theme, [string]$extra = '') {
    $dir = "C:\qy\data-$theme"
    New-Item -ItemType Directory -Force $dir | Out-Null
    Copy-Item C:\qy\demo.db "$dir\plan.db" -Force
    [System.IO.File]::WriteAllText("$dir\settings.toml", "theme = $theme`nkeep_running = false`n$extra")
    $env:QINGYU_PLAN_DATA_DIR = $dir
    $script:p = Start-Process C:\qy\qingyuplan.exe -PassThru -NoNewWindow -RedirectStandardError "C:\qy\err-$theme.txt"
    for ($i = 0; $i -lt 60 -and $script:p.MainWindowHandle -eq 0; $i++) { Start-Sleep -Milliseconds 250; $script:p.Refresh(); if ($script:p.HasExited) { throw "程序退出了 $($script:p.ExitCode)" } }
    if ($script:p.MainWindowHandle -eq 0) { throw "主题 ${theme}:15 秒内没有窗口,用了 $($script:p.TotalProcessorTime.TotalSeconds) 秒 CPU" }
    [void][W]::SetForegroundWindow($script:p.MainWindowHandle)
    $script:k = [W]::GetDpiForWindow($script:p.MainWindowHandle) / 96
    [void][W]::MoveWindow($script:p.MainWindowHandle, 0, 0, [int](1040 * $script:k), [int](700 * $script:k), $true)
    [void][W]::GetWindowRect($script:p.MainWindowHandle, [ref]$script:r)
    Start-Sleep -Milliseconds 1000
}
function Close-App { if (-not $script:p.HasExited) { [void]$script:p.CloseMainWindow(); if (-not $script:p.WaitForExit(5000)) { Log "关不掉 $($script:p.Id)"; $script:p.Kill() } } }
function Click([int]$x, [int]$y, [switch]$Right) {
    [void][W]::SetCursorPos($script:r.L + [int]($x * $script:k), $script:r.T + [int]($y * $script:k)); Start-Sleep -Milliseconds 120
    if ($Right) { [W]::mouse_event(8, 0, 0, 0, 0); [W]::mouse_event(16, 0, 0, 0, 0) } else { [W]::mouse_event(2, 0, 0, 0, 0); [W]::mouse_event(4, 0, 0, 0, 0) }
    Start-Sleep -Milliseconds 450
}
function Keys([string]$k) { [System.Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 450 }
function Shot([string]$name) {
    [void][W]::GetWindowRect($script:p.MainWindowHandle, [ref]$script:r)
    $w = $script:r.R - $script:r.L; $h = $script:r.B - $script:r.T
    $b = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($b)
    $g.CopyFromScreen($script:r.L, $script:r.T, 0, 0, $b.Size)
    $b.Save("C:\qy\shots\$name.png"); $g.Dispose(); $b.Dispose()
}
function Find-Task([string]$q) { Keys '^f'; Keys '^a'; [System.Windows.Forms.Clipboard]::SetText($q); Keys '^v'; Start-Sleep -Milliseconds 700 }
function Shoot-Search {
    $n = 0
    foreach ($t in 9, 5, 1, 12, 17) {
        Open $t; Start-Sleep -Milliseconds 1500
        foreach ($q in $(if ($t -eq 9) { '过年的车票', '季报', '代码审查', '导出的数据', 'yayi', '看牙', '上网课' } else { '季报', '过年的车票' })) { Find-Task $q; $n++; Shot ('search-{0:00}-{1:00}' -f $t, $n) }
        if ($t -eq 12) { Click 201 322; [System.Windows.Forms.Clipboard]::SetText('新清单'); Keys '^v'; Shot 'search-12-list'; Keys '{ESC}' }
        $script:p.Refresh()
        Log ("主题 ${t}:内存 {0:0} MB,CPU {1:0.0} 秒,缓存 {2} 字节" -f ($script:p.WorkingSet64 / 1MB), $script:p.TotalProcessorTime.TotalSeconds, (Get-Item "C:\qy\data-$t\search.cache").Length)
        if ($t -eq 9) { Start-Sleep -Seconds 65; $script:p.Refresh(); Log ("闲置一分钟后内存 {0:0} MB" -f ($script:p.WorkingSet64 / 1MB)); Find-Task '季报'; Shot 'search-09-idle' }
        Close-App
    }
}
# 整个屏幕
function Screen([string]$name) {
    $s = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $b = New-Object System.Drawing.Bitmap $s.Width, $s.Height
    $g = [System.Drawing.Graphics]::FromImage($b)
    $g.CopyFromScreen(0, 0, 0, 0, $b.Size)
    $b.Save("C:\qy\shots\$name.png"); $g.Dispose(); $b.Dispose()
}
function Popup { [W]::FindWindow([NullString]::Value, '轻语清单提醒') }
function Wait-Popup([int]$seconds) {
    for ($i = 0; $i -lt $seconds * 4; $i++) { $h = Popup; if ($h -ne 0 -and [W]::IsWindowVisible($h)) { Start-Sleep -Milliseconds 900; return $h }; Start-Sleep -Milliseconds 250 }
    throw "$seconds 秒内没有提醒弹窗"
}
# 弹窗里的坐标:x 从左边算,y 从下边算
function Click-Popup($h, [int]$x, [int]$up) {
    $o = New-Object W+RECT; [void][W]::GetWindowRect($h, [ref]$o)
    $keep = $script:r; $script:r = New-Object W+RECT; $script:r.L = $o.L; $script:r.T = $o.B - [int]($up * $script:k)
    Click $x 0; $script:r = $keep
}
# 提醒、托盘、后台启动
function Shoot-Remind {
    # 像用户那样启动,不用测试模式
    $dir = "$env:APPDATA\QingYuPlan"
    Remove-Item Env:QINGYU_PLAN_DATA_DIR -ErrorAction SilentlyContinue
    # 首次启动留下的数据库日志会盖住演示数据,先清掉(只在沙盒里)
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
    New-Item -ItemType Directory -Force $dir | Out-Null
    Copy-Item C:\qy\demo.db "$dir\plan.db" -Force
    [System.IO.File]::WriteAllText("$dir\settings.toml", "theme = 9")
    $other = Start-Process cmd.exe -ArgumentList '/k title other' -PassThru
    Start-Sleep -Seconds 2
    $script:p = Start-Process C:\qy\qingyuplan.exe -ArgumentList '--hidden' -PassThru -NoNewWindow -RedirectStandardError 'C:\qy\err-remind.txt'
    for ($i = 0; $i -lt 40; $i++) { $main = [W]::FindWindow([NullString]::Value, '轻语清单'); if ($main -ne 0) { break }; Start-Sleep -Milliseconds 250 }
    Start-Sleep -Seconds 1
    $script:k = [W]::GetDpiForWindow($main) / 96
    Log "后台启动:主窗口句柄 $main,看得见 $([W]::IsWindowVisible($main))"
    $front = [W]::GetForegroundWindow()
    $h = Wait-Popup 240
    Log "弹窗出现:主窗口看得见 $([W]::IsWindowVisible($main));没有抢走焦点 $([W]::GetForegroundWindow() -eq $front)"
    Screen 'remind-1-popup'
    Click-Popup $h 110 25; Start-Sleep -Milliseconds 500; Screen 'remind-2-later'
    # 点最下面那一条的文字
    Click-Popup $h 110 130; Start-Sleep -Milliseconds 1200; Screen 'remind-3-located'
    Log "点了提醒:主窗口看得见 $([W]::IsWindowVisible($main)),在最前面 $([W]::GetForegroundWindow() -eq $main)"
    # 关窗口:留在托盘里
    [void]$script:p.CloseMainWindow(); [void][W]::PostMessage($main, 0x10, 0, 0); Start-Sleep -Seconds 2
    $script:p.Refresh()
    Log "关窗口:还在运行 $(-not $script:p.HasExited),看得见 $([W]::IsWindowVisible($main))"
    Screen 'remind-4-tray'
    # 点托盘图标(NIN_SELECT)
    $tray = [W]::FindWindow('QingYuPlan.Tray', [NullString]::Value)
    [void][W]::PostMessage($tray, 0x8001, 0, 0x400); Start-Sleep -Milliseconds 1200
    Log "点托盘:看得见 $([W]::IsWindowVisible($main))"
    [void][W]::PostMessage($main, 0x10, 0, 0); Start-Sleep -Seconds 1
    # 再启动一次:把藏着的窗口显示出来
    $second = Start-Process C:\qy\qingyuplan.exe -PassThru -NoNewWindow
    [void]$second.WaitForExit(5000); Start-Sleep -Milliseconds 800
    Log "再启动一次:第二个退出 $($second.HasExited),看得见 $([W]::IsWindowVisible($main))"
    Screen 'remind-5-again'
    # 托盘右键菜单 → 退出
    [void][W]::PostMessage($tray, 0x8001, [IntPtr](600 -bor (500 -shl 16)), 0x7B); Start-Sleep -Milliseconds 800; Screen 'remind-6-menu'
    Keys '{UP}'; Keys '{ENTER}'
    Log "菜单退出:$($script:p.WaitForExit(5000)),退出码 $($script:p.ExitCode)"
    if (-not $other.HasExited) { $other.Kill() }
}
# 任务栏上某个按钮的位置(按名字找)
function Taskbar-Button([string]$like) {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $bar = $root.FindFirst('Children', (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, 'Shell_TrayWnd')))
    foreach ($b in $bar.FindAll('Descendants', (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)))) {
        if ($b.Current.Name -match $like) { return $b.Current.BoundingRectangle }
    }
}
# 真的用鼠标点右上角的关闭:各种状态下都要藏到托盘
function Shoot-Close {
    $dir = "$env:APPDATA\QingYuPlan"
    Remove-Item Env:QINGYU_PLAN_DATA_DIR -ErrorAction SilentlyContinue
    # 首次启动留下的数据库日志会盖住演示数据,先清掉(只在沙盒里)
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
    New-Item -ItemType Directory -Force $dir | Out-Null
    Copy-Item C:\qy\demo.db "$dir\plan.db" -Force
    [System.IO.File]::WriteAllText("$dir\settings.toml", "theme = 9")
    $script:p = Start-Process C:\qy\qingyuplan.exe -PassThru -NoNewWindow -RedirectStandardError 'C:\qy\err-close.txt'
    for ($i = 0; $i -lt 40; $i++) { $main = [W]::FindWindow([NullString]::Value, '轻语清单'); if ($main -ne 0) { break }; Start-Sleep -Milliseconds 250 }
    Start-Sleep -Seconds 2
    $script:k = [W]::GetDpiForWindow($main) / 96
    $tray = [W]::FindWindow('QingYuPlan.Tray', [NullString]::Value)
    $w = 0
    function Close-By-Mouse([string]$state) {
        [void][W]::GetWindowRect($main, [ref]$script:r)
        $right = ($script:r.R - $script:r.L) / $script:k
        Click ([int]($right - 30)) 20; Start-Sleep -Milliseconds 900
        $script:p.Refresh()
        Log "点关闭($state):运行 $(-not $script:p.HasExited),看得见 $([W]::IsWindowVisible($main))"
        if ([W]::IsWindowVisible($main)) { Screen "close-failed-$state" }
        [void][W]::PostMessage($tray, 0x8001, 0, 0x400); Start-Sleep -Milliseconds 900
    }
    Close-By-Mouse '刚打开'
    Close-By-Mouse '再开一次'
    Keys '{DOWN}'; Keys '{ENTER}'; Close-By-Mouse '开着详情'
    Keys '^d'; Screen 'close-pop'; Close-By-Mouse '开着时间弹层'; Keys '{ESC}'
    Click 860 206; Screen 'close-menu'; Close-By-Mouse '开着菜单'; Keys '{ESC}'
    Click 500 190 -Right; Screen 'close-context'; Close-By-Mouse '开着右键菜单'; Keys '{ESC}'
    Click 201 322; Screen 'close-form'; Close-By-Mouse '开着新清单对话框'; Keys '{ESC}'
    # 右键"工作",菜单最后一项是删除
    Click 100 435 -Right; Keys '{UP}'; Keys '{ENTER}'; Screen 'close-ask'; Close-By-Mouse '开着删除确认'; Keys '{ESC}'
    Keys '^,'; Close-By-Mouse '在设置里'; Keys '{ESC}'
    $o = Taskbar-Button '隐藏的图标|hidden icons'
    if ($o) { [void][W]::SetCursorPos([int]($o.X + $o.Width / 2), [int]($o.Y + $o.Height / 2)); [W]::mouse_event(2, 0, 0, 0, 0); [W]::mouse_event(4, 0, 0, 0, 0); Start-Sleep -Milliseconds 1500 } else { Log '没找到折叠区按钮' }
    Screen 'close-tray'
    $script:p.Kill()
}
# 一个主题里的各个页面
function Shoot-Pages {
    Open 9
    Log "窗口 $($script:r.R - $script:r.L) x $($script:r.B - $script:r.T),缩放 $script:k"
    Shot '09-main'
    Keys '{DOWN}'; Shot '09-cursor'
    Keys '{ENTER}'; Shot '09-detail'
    Keys '{ESC}'; Keys '^d'; Shot '09-date'; Keys '{ESC}'; Keys '{ESC}'
    # 勾掉一个:停留的样子和撤销条,然后撤销
    Keys '{DOWN}'; [System.Windows.Forms.SendKeys]::SendWait(' '); Start-Sleep -Milliseconds 120; Shot '09-check'; Start-Sleep -Milliseconds 900; Shot '09-checked'; Keys '^z'
    Click 100 137; Shot '09-week'
    Click 100 173; Shot '09-planned'
    Click 100 363; Keys '^n'
    # 沙盒里开着中文输入法:从剪贴板粘贴,不逐字输入
    [System.Windows.Forms.Clipboard]::SetText('打印登机牌'); Keys '^v'; Keys '{ENTER}'; Shot '09-added'
    Click 500 190 -Right; Shot '09-menu'; Keys '{ESC}'
    Click 201 322; [System.Windows.Forms.Clipboard]::SetText('健康'); Keys '^v'; Shot '09-form'; Keys '{ESC}'
    Keys '^,'; Shot '09-settings'
    foreach ($t in @('look', 94), @('remind', 126), @('sync', 158), @('api', 190), @('about', 222)) { Click 100 $t[1]; Shot "09-set-$($t[0])" }
    Close-App
}
# 别的主题
function Shoot-Themes {
    foreach ($n in 5, 3, 1, 8, 10, 12, 15, 17) {
        Open $n; Keys '{DOWN}'; Keys '{ENTER}'; Shot ('{0:00}-detail' -f $n)
        Keys '{ESC}'; Keys '^d'; Shot ('{0:00}-date' -f $n); Keys '{ESC}'
        if ($n -eq 10 -or $n -eq 1) {
            Click 860 172; Shot ('{0:00}-remind' -f $n); Keys '{ESC}'
            Click 860 206; Shot ('{0:00}-repeat' -f $n); Keys '{ESC}'
        }
        Close-App
    }
}
# 像用户那样启动:数据在 %APPDATA%,第二次启动只激活已有的窗口
function Shoot-First {
    Remove-Item Env:QINGYU_PLAN_DATA_DIR -ErrorAction SilentlyContinue
    $first = Start-Process C:\qy\qingyuplan.exe -PassThru -NoNewWindow
    Start-Sleep -Seconds 3
    $second = Start-Process C:\qy\qingyuplan.exe -PassThru -NoNewWindow
    $gone = $second.WaitForExit(5000)
    $first.Refresh(); $script:p = $first; Shot 'first-run'
    # 默认关窗口后留在托盘里,所以直接结束
    $first.Kill(); $first.WaitForExit()
    Log "正式启动:第二个自己退出 $gone;文件 $((Get-ChildItem $env:APPDATA\QingYuPlan).Name -join '、')"
}
# 像 AI 客户端那样启动 qingyuplan.exe mcp:只给几个环境变量,一行一行地说话
function Ask-Mcp([string[]]$lines) {
    $i = New-Object System.Diagnostics.ProcessStartInfo 'C:\qy\qingyuplan.exe', 'mcp'
    $i.UseShellExecute = $false; $i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.CreateNoWindow = $true
    $i.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $i.EnvironmentVariables.Clear()
    foreach ($n in 'APPDATA', 'SYSTEMROOT', 'USERNAME', 'USERPROFILE') { $i.EnvironmentVariables[$n] = [Environment]::GetEnvironmentVariable($n) }
    $m = [System.Diagnostics.Process]::Start($i)
    $out = @()
    foreach ($l in $lines) {
        $b = [System.Text.Encoding]::UTF8.GetBytes($l + "`n")
        $m.StandardInput.BaseStream.Write($b, 0, $b.Length); $m.StandardInput.BaseStream.Flush()
        if ($l -match '"id"') { $out += ($m.StandardOutput.ReadLine() | ConvertFrom-Json) }
    }
    $m.StandardInput.Close()
    if (-not $m.WaitForExit(3000)) { Log 'mcp 没有自己退出'; $m.Kill() }
    if ($m.ExitCode -ne 0) { throw "mcp 退出码 $($m.ExitCode)" }
    , $out
}
function Mcp-Call([string]$tool, [string]$arguments) { '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"' + $tool + '","arguments":' + $arguments + '}}' }
# 设置里打开接口,再用 HTTP 和 MCP 各操作一遍
function Shoot-Api {
    $dir = "$env:APPDATA\QingYuPlan"
    Remove-Item Env:QINGYU_PLAN_DATA_DIR -ErrorAction SilentlyContinue
    if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
    New-Item -ItemType Directory -Force $dir | Out-Null
    Copy-Item C:\qy\demo.db "$dir\plan.db" -Force
    [System.IO.File]::WriteAllText("$dir\settings.toml", "theme = 9")
    $r = Ask-Mcp @((Mcp-Call 'list_lists' '{}'))
    Log "没打开接口时:$($r[0].result.isError) $($r[0].result.content[0].text)"
    $script:p = Start-Process C:\qy\qingyuplan.exe -PassThru -NoNewWindow -RedirectStandardError 'C:\qy\err-api.txt'
    for ($i = 0; $i -lt 40; $i++) { $main = [W]::FindWindow([NullString]::Value, '轻语清单'); if ($main -ne 0) { break }; Start-Sleep -Milliseconds 250 }
    Start-Sleep -Seconds 2; $script:p.Refresh()
    [void][W]::SetForegroundWindow($main)
    $script:k = [W]::GetDpiForWindow($main) / 96
    [void][W]::MoveWindow($main, 0, 0, [int](1040 * $script:k), [int](700 * $script:k), $true)
    [void][W]::GetWindowRect($main, [ref]$script:r)
    Keys '^,'; Click 100 190; Shot 'api-off'
    Log "默认:有 api.json $(Test-Path "$dir\api.json")"
    Click 400 140; Start-Sleep -Milliseconds 500; Shot 'api-on'
    $f = Get-Content "$dir\api.json" -Raw | ConvertFrom-Json
    Log "打开后:$($f.url),只在本机监听 $(-not (Get-NetTCPConnection -State Listen -OwningProcess $script:p.Id | Where-Object LocalAddress -ne '127.0.0.1'))"
    $h = @{ Authorization = "Bearer $($f.token)" }
    function Go([string]$method, [string]$path, [string]$body) {
        $a = @{ Method = $method; Uri = "$($f.url)$path"; Headers = $h; UseBasicParsing = $true }
        if ($body) { $a.Body = [System.Text.Encoding]::UTF8.GetBytes($body); $a.ContentType = 'application/json' }
        [System.Text.Encoding]::UTF8.GetString((Invoke-WebRequest @a).RawContentStream.ToArray()) | ConvertFrom-Json
    }
    $l = Go 'POST' '/api/lists' '{"name":"程序建的","emoji":"🤖"}'
    $t = Go 'POST' '/api/tasks' ('{"title":"从 HTTP 来的任务","list":"' + $l.id + '","due":"2027-01-05","time":"09:30","remind":[0],"steps":["一","二"]}')
    Log "HTTP:清单 $($l.name),任务 $($t.title) $($t.due) $($t.time),子任务 $($t.steps.Count)"
    try { [void](Invoke-WebRequest "$($f.url)/api/lists" -UseBasicParsing); Log '没有令牌也进来了!' } catch { Log "没有令牌:$([int]$_.Exception.Response.StatusCode)" }
    $r = Ask-Mcp @(
        '{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}',
        '{"jsonrpc":"2.0","method":"notifications/initialized"}',
        '{"jsonrpc":"2.0","id":1,"method":"tools/list"}',
        (Mcp-Call 'create_task' ('{"title":"从 MCP 来的任务","list":"程序建的","star":true}')),
        (Mcp-Call 'update_task' ('{"id":"' + $t.id + '","title":"改过名字的任务"}')),
        (Mcp-Call 'find_tasks' '{"list":"程序建的"}')
    )
    $all = $r[4].result.content[0].text | ConvertFrom-Json
    Log "MCP:$($r[0].result.serverInfo.title) $($r[0].result.protocolVersion),工具 $($r[1].result.tools.Count) 个,清单里有 $($all.tasks.title -join '、')"
    Keys '{ESC}'; Shot 'api-sidebar'
    # 新清单在侧栏最下面
    Click 100 579; Shot 'api-list'
    # 关到托盘里照样能用
    [void][W]::PostMessage($main, 0x10, 0, 0); Start-Sleep -Seconds 1
    $r = Ask-Mcp @((Mcp-Call 'delete_list' ('{"id":"' + $l.id + '"}')), (Mcp-Call 'restore' ('{"id":"' + $l.id + '"}')))
    Log "在托盘里(看得见 $([W]::IsWindowVisible($main))):删除 $($r[0].result.content[0].text);恢复 $(($r[1].result.content[0].text | ConvertFrom-Json).tasks_restored) 个任务"
    $w = Get-Date; for ($i = 0; $i -lt 200; $i++) { [void](Go 'GET' '/api/tasks?done=any' '') }
    Log ('读 200 次全部任务:每次 {0:0.0} 毫秒' -f (((Get-Date) - $w).TotalMilliseconds / 200))
    $script:p.Kill(); $script:p.WaitForExit()
    $r = Ask-Mcp @((Mcp-Call 'list_lists' '{}'))
    Log "程序退出后:$($r[0].result.isError) $($r[0].result.content[0].text)"
}
# 本机的假 GitHub:/latest 是发布信息,别的都是安装包。在另一个进程里运行
$feed = @'
param($json, $zip)
$l = New-Object System.Net.Sockets.TcpListener ([System.Net.IPAddress]::Loopback), 8799
$l.Start()
while ($true) {
    $c = $l.AcceptTcpClient(); $s = $c.GetStream()
    $r = New-Object System.IO.StreamReader $s
    $first = $r.ReadLine(); while ($r.ReadLine()) { }
    $b = [System.IO.File]::ReadAllBytes($(if ($first -match ' /latest ') { $json } else { $zip }))
    $h = [System.Text.Encoding]::ASCII.GetBytes("HTTP/1.1 200 OK`r`nContent-Length: $($b.Length)`r`nConnection: close`r`n`r`n")
    try { $s.Write($h, 0, $h.Length); $s.Write($b, 0, $b.Length); $s.Flush() } catch { }
    $c.Close()
}
'@
# 按名字点窗口里的按钮
function Click-Named([string]$name) {
    Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
    $w = [System.Windows.Automation.AutomationElement]::FromHandle($script:main)
    $q = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $name)
    for ($i = 0; $i -lt 40; $i++) {
        $e = $w.FindFirst('Descendants', $q)
        if ($e) { $o = $e.Current.BoundingRectangle; [void][W]::SetCursorPos([int]($o.X + $o.Width / 2), [int]($o.Y + $o.Height / 2)); Start-Sleep -Milliseconds 120; [W]::mouse_event(2, 0, 0, 0, 0); [W]::mouse_event(4, 0, 0, 0, 0); return }
        Start-Sleep -Milliseconds 250
    }
    throw "10 秒内没有按钮 $name"
}
# 真的更新:旧版在 C:\app,从假 GitHub 下载 release.ps1 打的包
function Shoot-Update {
    $zip = (Get-Item C:\qy\QingYuPlan-v*-win-x64.zip).FullName
    $new = [regex]::Match($zip, 'v(\d+\.\d+\.\d+)').Groups[1].Value
    @{ tag_name = "v$new"; assets = @(@{ name = (Split-Path $zip -Leaf); browser_download_url = 'http://127.0.0.1:8799/zip'; size = (Get-Item $zip).Length; digest = "sha256:$((Get-FileHash $zip).Hash.ToLower())" }) } |
        ConvertTo-Json -Depth 5 | Set-Content C:\qy\latest.json -Encoding ASCII
    [System.IO.File]::WriteAllText('C:\qy\feed.ps1', $feed)
    $server = Start-Process powershell.exe -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File C:\qy\feed.ps1 C:\qy\latest.json $zip" -PassThru -WindowStyle Hidden
    Add-Type -AssemblyName System.IO.Compression.FileSystem; [System.IO.Compression.ZipFile]::ExtractToDirectory($zip, 'C:\unzipped')
    $newHash = (Get-FileHash C:\unzipped\qingyuplan.exe).Hash
    $exe = 'C:\app\qingyuplan.exe'
    $dir = "$env:APPDATA\QingYuPlan"
    Remove-Item Env:QINGYU_PLAN_DATA_DIR -ErrorAction SilentlyContinue
    $env:QINGYU_PLAN_UPDATE_FEED = 'http://127.0.0.1:8799/latest'; $env:QINGYU_PLAN_UPDATE_AS = '0.0.9'
    function Is-New { (Get-FileHash $exe).Hash -eq $newHash }
    # 正在运行的(不算 mcp)
    function Running { @(Get-CimInstance Win32_Process -Filter "Name='qingyuplan.exe'" | Where-Object CommandLine -notmatch ' mcp$') }
    function Start-Old([string]$settings, [string]$arg) {
        if (Test-Path $dir) { Remove-Item $dir -Recurse -Force }
        New-Item -ItemType Directory -Force $dir, C:\app | Out-Null
        Copy-Item C:\qy\demo.db "$dir\plan.db" -Force
        Copy-Item C:\qy\qingyuplan.exe $exe -Force
        [System.IO.File]::WriteAllText("$dir\settings.toml", "theme = 9`n$settings")
        $a = @{ FilePath = $exe; PassThru = $true; NoNewWindow = $true; RedirectStandardError = 'C:\qy\err-update.txt' }
        if ($arg) { $a.ArgumentList = $arg }
        $script:p = Start-Process @a
        Find-Main
    }
    function Find-Main {
        for ($i = 0; $i -lt 60; $i++) { $script:main = [W]::FindWindow([NullString]::Value, '轻语清单'); if ($script:main -ne 0) { break }; Start-Sleep -Milliseconds 250 }
        if ($script:main -eq 0) { throw '没有窗口' }
        Start-Sleep -Milliseconds 1500
        $script:k = [W]::GetDpiForWindow($script:main) / 96
        [void][W]::MoveWindow($script:main, 0, 0, [int](1040 * $script:k), [int](700 * $script:k), $true)
        [void][W]::GetWindowRect($script:main, [ref]$script:r)
        if ([W]::IsWindowVisible($script:main)) { [void][W]::SetForegroundWindow($script:main) }
    }
    # 等旧的退出、新的启动
    function Wait-New {
        $at = Get-Date
        if (-not $script:p.WaitForExit(90000)) { Screen 'update-stuck'; throw '90 秒内没有更新' }
        for ($i = 0; $i -lt 40; $i++) { $n = @(Running); if ($n.Count -eq 1) { break }; Start-Sleep -Milliseconds 250 }
        if ($n.Count -ne 1) { throw "更新后有 $($n.Count) 个程序在运行" }
        $script:p = Get-Process -Id $n[0].ProcessId
        Find-Main
        Log ('  等了 {0:0} 秒;换成新的 {1};参数 {2};看得见 {3}' -f ((Get-Date) - $at).TotalSeconds, (Is-New), ($n[0].CommandLine -replace '^"[^"]*"\s*'), [W]::IsWindowVisible($script:main))
    }
    function End-New { $script:p.Kill(); $script:p.WaitForExit() }
    try {
        # 藏在托盘里:自己下载、换上、藏着重新启动。AI 客户端启动的 mcp 一直开着,占着程序文件
        New-Item -ItemType Directory -Force C:\app | Out-Null
        Copy-Item C:\qy\qingyuplan.exe $exe -Force
        $i = New-Object System.Diagnostics.ProcessStartInfo $exe, 'mcp'
        $i.UseShellExecute = $false; $i.RedirectStandardInput = $true; $i.RedirectStandardOutput = $true; $i.CreateNoWindow = $true
        $mcp = [System.Diagnostics.Process]::Start($i)
        Remove-Item $exe -ErrorAction SilentlyContinue
        Log "mcp 占着程序文件,删不掉:$(Test-Path $exe)"
        $at = Get-Date
        New-Item -ItemType Directory -Force $dir | Out-Null
        Copy-Item C:\qy\demo.db "$dir\plan.db" -Force
        [System.IO.File]::WriteAllText("$dir\settings.toml", "theme = 9`napi = true")
        $script:p = Start-Process $exe -ArgumentList '--hidden' -PassThru -NoNewWindow -RedirectStandardError 'C:\qy\err-update.txt'
        Log '藏在托盘里:'; Wait-New
        Log "  mcp 还开着 $(-not $mcp.HasExited);C:\app 里有 $((Get-ChildItem C:\app).Name -join '、');下载目录还在 $(Test-Path "$dir\updates")"
        $b = [System.Text.Encoding]::UTF8.GetBytes((Mcp-Call 'list_lists' '{}') + "`n")
        $mcp.StandardInput.BaseStream.Write($b, 0, $b.Length); $mcp.StandardInput.BaseStream.Flush()
        Log "  旧的 mcp 连新的程序:出错 $([bool]($mcp.StandardOutput.ReadLine() | ConvertFrom-Json).result.isError)"
        [void][W]::PostMessage([W]::FindWindow('QingYuPlan.Tray', [NullString]::Value), 0x8001, 0, 0x400); Start-Sleep -Milliseconds 1200
        $script:p.Refresh(); Keys '^,'; Click 100 222; Screen 'update-1-done'
        Click 100 78; Screen 'update-2-switch'
        End-New; $mcp.StandardInput.Close(); [void]$mcp.WaitForExit(3000)

        # 自动更新关着:手动检查,点了才下载
        Start-Old 'auto_update = false'
        Keys '^,'; Click 100 222; Start-Sleep -Seconds 6; Screen 'update-3-off'
        Log "关着时不会自己检查:还是旧的 $(-not (Is-New)),下载目录 $(Test-Path "$dir\updates")"
        Click-Named '检查更新'; Start-Sleep -Seconds 2; Screen 'update-4-found'
        Click-Named "更新到 $new"; Start-Sleep -Milliseconds 700; Screen 'update-5-downloading'
        Log '手动更新:'; Wait-New
        Log "  C:\app 里有 $((Get-ChildItem C:\app).Name -join '、')"
        Screen 'update-6-restarted'
        End-New

        # 窗口开着:只在标题栏提示,不打断;退出时换上
        Start-Old ''
        Start-Sleep -Seconds 25; Screen 'update-7-badge'
        Log "窗口开着:没有重启 $(-not $script:p.HasExited),还是旧的 $(-not (Is-New))"
        [void][W]::PostMessage([W]::FindWindow('QingYuPlan.Tray', [NullString]::Value), 0x8001, [IntPtr](600 -bor (500 -shl 16)), 0x7B); Start-Sleep -Milliseconds 800
        Keys '{UP}'; Keys '{ENTER}'
        $gone = $script:p.WaitForExit(15000); Start-Sleep -Seconds 1
        Log "退出时换上:退出 $gone,换成新的 $(Is-New),没有再启动 $(@(Running).Count -eq 0)"
    }
    finally {
        Get-Process qingyuplan -ErrorAction SilentlyContinue | Stop-Process -Force
        $server.Kill()
        Remove-Item Env:QINGYU_PLAN_UPDATE_FEED, Env:QINGYU_PLAN_UPDATE_AS
    }
}
$fail = $false
foreach ($name in $Parts -split ',') {
    $at = Get-Date
    try { & "Shoot-$name" }
    catch { $fail = $true; Log "$name 出错:$_"; if ($script:p -and -not $script:p.HasExited) { $script:p.Kill() } }
    Log ('{0} 用了 {1:0} 秒' -f $name, ((Get-Date) - $at).TotalSeconds)
}
if (-not $fail) { Set-Content C:\qy\done 'ok' }
