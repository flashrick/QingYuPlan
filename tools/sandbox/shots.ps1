<#
.SYNOPSIS
    在 Windows 沙盒里运行轻语清单并截图,不打扰主机桌面(沙盒窗口开在看不见的桌面上)。
.DESCRIPTION
    编译 debug 版,造一份演示数据,在沙盒里按 runner.ps1 的步骤打开各个页面和主题,
    截图写到 target\sandbox\shots\。沙盒没有网络。
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File tools\sandbox\shots.ps1
#>
param(
    [int]$TimeoutMinutes = 6,
    # 要跑哪些,一次启动沙盒依次跑完:First 首次启动、Pages 各个页面、Themes 别的主题、
    # Search 搜索、Remind 提醒弹窗和托盘和后台启动、Close 关闭按钮和托盘图标、Api 接口和 MCP、
    # Update 自动更新(从 debug 版更新到 release.ps1 打的包,所以不能和 -Release 一起用)
    [string]$Parts = 'First,Pages,Themes',
    # 用正式版(release)
    [switch]$Release
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$target = Join-Path $repo 'target'
$work = Join-Path $target 'sandbox'
$registry = Join-Path $env:USERPROFILE '.cargo\registry\src'
function Fail($m) { Write-Host "错误:$m" -ForegroundColor Red; exit 2 }

# 在一个单独的、看不见的桌面上启动程序。wsb connect 打开的沙盒窗口继承这个桌面
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class HiddenDesktop {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct STARTUPINFO {
        public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }
    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, int flags, uint access, IntPtr sa);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool CreateProcess(string app, string cmd, IntPtr pa, IntPtr ta, bool inherit, uint flags,
        IntPtr env, string dir, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    static IntPtr desk;
    public static int Start(string cmdline) {
        if (desk == IntPtr.Zero) desk = CreateDesktop("qyplan-sandbox", IntPtr.Zero, IntPtr.Zero, 0, 0x10000000, IntPtr.Zero);
        if (desk == IntPtr.Zero) return Marshal.GetLastWin32Error();
        var si = new STARTUPINFO(); si.cb = Marshal.SizeOf(si); si.lpDesktop = "WinSta0\\qyplan-sandbox";
        PROCESS_INFORMATION pi;
        if (!CreateProcess(null, cmdline, IntPtr.Zero, IntPtr.Zero, false, 0x08000000, IntPtr.Zero, null, ref si, out pi))
            return Marshal.GetLastWin32Error();
        CloseHandle(pi.hThread); CloseHandle(pi.hProcess);
        return 0;
    }
}
'@

if (-not (Get-Command wsb -ErrorAction SilentlyContinue)) { Fail '找不到 wsb 命令(Windows 11 24H2 起的 Windows 沙盒)。' }
$running = (wsb list --raw | ConvertFrom-Json).WindowsSandboxEnvironments
if ($running.Count -gt 0) { Fail "已经有一个沙盒在运行(编号 $($running[0].Id)),一次只能开一个。" }

Push-Location $repo
try {
    $profileName = if ($Release) { 'release' } else { 'debug' }
    & cmd.exe /c "cargo build -p app $(if ($Release) { '--release' }) 2>nul"
    if ($LASTEXITCODE -ne 0) { Fail 'cargo build 失败。' }
    if (Test-Path $work) { Get-ChildItem $work | Remove-Item -Recurse -Force }
    New-Item -ItemType Directory -Force (Join-Path $work 'shots') | Out-Null
    if ($Parts -match 'Update') {
        if ($Release) { Fail '正式版不认测试用的更新地址,试 Update 时去掉 -Release。' }
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $repo 'tools\release.ps1')
        if ($LASTEXITCODE -ne 0) { Fail '打包失败。' }
        Copy-Item (Join-Path $target 'dist\QingYuPlan-v*-win-x64.zip') $work
    }
    Copy-Item (Join-Path $target "$profileName\qingyuplan.exe") $work
    Copy-Item (Join-Path $PSScriptRoot 'runner.ps1') $work
    $env:QINGYU_PLAN_DEMO = Join-Path $work 'demo.db'
    # 从造数据算起几分钟后提醒:要够沙盒启动
    if ($Parts -match 'Remind') { $env:QINGYU_PLAN_DEMO_REMIND = '2' }
    & cmd.exe /c "cargo test -p app -- --ignored demo_db >nul 2>nul"
    if ($LASTEXITCODE -ne 0) { Fail '没能造出演示数据。' }
}
finally { Pop-Location; Remove-Item Env:QINGYU_PLAN_DEMO, Env:QINGYU_PLAN_DEMO_REMIND -ErrorAction SilentlyContinue }

# gpui 的 debug 版在运行时读着色器的源文件,所以映射 cargo 的源码目录(只读)
$cfg = @"
<Configuration>
  <MemoryInMB>4096</MemoryInMB>
  <vGPU>Disable</vGPU>
  <Networking>Disable</Networking>
  <ClipboardRedirection>Disable</ClipboardRedirection>
  <AudioInput>Disable</AudioInput>
  <VideoInput>Disable</VideoInput>
  <PrinterRedirection>Disable</PrinterRedirection>
  <MappedFolders>
    <MappedFolder><HostFolder>$work</HostFolder><SandboxFolder>C:\qy</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$registry</HostFolder><SandboxFolder>$registry</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
  </MappedFolders>
</Configuration>
"@
Write-Host '启动沙盒…'
$id = (wsb start --raw -c $cfg | ConvertFrom-Json).Id
if (-not $id) { Fail '沙盒没有启动。' }
$deadline = (Get-Date).AddMinutes($TimeoutMinutes)
$code = 1
try {
    $e = [HiddenDesktop]::Start("`"$((Get-Command wsb).Source)`" connect --id $id")
    if ($e -ne 0) { Fail "没能在看不见的桌面上打开沙盒窗口(错误 $e)。" }
    $ok = $false
    while (-not $ok -and (Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 1
        & cmd.exe /c "wsb exec --id $id -r ExistingLogin -c `"cmd.exe /c exit 0`" --raw >nul 2>nul"
        $ok = ($LASTEXITCODE -eq 0)
    }
    if (-not $ok) { Fail '沙盒里没有可用的用户会话。' }
    # 沙盒里默认开着"智能应用控制",没签名的程序被拦。只在这个用完即弃的沙盒里关掉它,不碰主机
    & cmd.exe /c "wsb exec --id $id -r System -c `"cmd.exe /c reg add HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy /v VerifiedAndReputablePolicyState /t REG_DWORD /d 0 /f && citool.exe --refresh`" --raw >nul 2>nul"
    Write-Host '截图…'
    & cmd.exe /c "wsb exec --id $id -r ExistingLogin -c `"powershell.exe -NoProfile -ExecutionPolicy Bypass -File C:\qy\runner.ps1 -Parts $Parts`" --raw >nul 2>nul"
    if (Test-Path (Join-Path $work 'log.txt')) { Get-Content (Join-Path $work 'log.txt') -Encoding UTF8 }
    if (Test-Path (Join-Path $work 'done')) { $code = 0 }
    Write-Host "截图在 $work\shots\"
}
finally { & cmd.exe /c "wsb stop --id $id >nul 2>nul" }
exit $code
