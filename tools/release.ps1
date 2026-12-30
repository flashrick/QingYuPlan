# 编译正式版并打包成发布用的 zip。本机和 GitHub Actions 用同一个脚本;只打包,不碰 GitHub。
#
#   powershell -ExecutionPolicy Bypass -File tools\release.ps1
#
# 产物:target\dist\QingYuPlan-v<版本>-win-x64.zip。在 GitHub Actions 里把 zip 和 sha256 写进 $env:GITHUB_OUTPUT。
param(
    # 没有第三方许可就算失败(正式发布时用;它由 cargo about 生成)
    [switch]$NeedNotices
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
function Fail($m) { Write-Host "错误:$m" -ForegroundColor Red; exit 1 }

$m = [regex]::Match((Get-Content -Raw -Encoding UTF8 (Join-Path $root 'Cargo.toml')), '(?ms)^\[workspace\.package\].*?^version\s*=\s*"(\d+\.\d+\.\d+)"')
if (-not $m.Success) { Fail '读不出 Cargo.toml 里的 version' }
$version = $m.Groups[1].Value

Push-Location $root
try {
    # cargo 把进度写到 stderr;Windows PowerShell 会把它当成错误
    $ErrorActionPreference = 'Continue'
    & cargo build --release --locked -p app
    $built = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
}
finally { Pop-Location }
if ($built -ne 0) { Fail 'cargo build 失败' }
$exe = Join-Path $root 'target\release\qingyuplan.exe'

# 更新前程序也这样问新版本
$said = (& $exe --version | Out-String).Trim()
if ($said -ne $version) { Fail "qingyuplan.exe 说自己的版本是 $said,不是 $version" }
$text = [System.Text.Encoding]::ASCII.GetString([System.IO.File]::ReadAllBytes($exe))
if ($text.Contains('QINGYU_PLAN_UPDATE_')) { Fail '正式版里有测试用的更新地址' }
# 别的电脑上不一定有 VC++ 运行库,要静态链接(见 crates\app\build.rs)
if ($text -match '(?i)(VCRUNTIME140(_1)?|MSVCP140)\.dll') { Fail "qingyuplan.exe 依赖 $($Matches[0])" }

$files = [ordered]@{
    'qingyuplan.exe'  = $exe
    'README.txt'      = Join-Path $root 'tools\release\README.txt'
    'LICENSE.txt'     = Join-Path $root 'LICENSE'
    'LICENSE-bge.txt' = Join-Path $root 'crates\search\model\LICENSE'
    'OFL-Inter.txt'   = Join-Path $root 'crates\theme\fonts\OFL-Inter.txt'
    'OFL-Nunito.txt'  = Join-Path $root 'crates\theme\fonts\OFL-Nunito.txt'
}
$dist = Join-Path $root 'target\dist'
New-Item -ItemType Directory -Force $dist | Out-Null
$notices = Join-Path $dist 'THIRD-PARTY-NOTICES.txt'
if (Test-Path $notices) { $files['THIRD-PARTY-NOTICES.txt'] = $notices }
elseif ($NeedNotices) { Fail "没有 $notices" }
else { Write-Host '没有 THIRD-PARTY-NOTICES.txt,这个包只能自己试用' -ForegroundColor Yellow }

$zip = Join-Path $dist "QingYuPlan-v$version-win-x64.zip"
if (Test-Path $zip) { Remove-Item $zip }
Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
$z = [System.IO.Compression.ZipFile]::Open($zip, 'Create')
try { foreach ($n in $files.Keys) { [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($z, $files[$n], $n, 'Optimal') } }
finally { $z.Dispose() }
$sha = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
Write-Host ('{0}:{1:0.0} MB,SHA-256 {2}' -f $zip, ((Get-Item $zip).Length / 1MB), $sha)
if ($env:GITHUB_OUTPUT) { Add-Content -Encoding UTF8 $env:GITHUB_OUTPUT "zip=$zip`nsha256=$sha" }
