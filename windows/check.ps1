# Starts a bundle the way a double click does, and looks whether there is a game to play: CI runs
# this before it hands the bundle out. Not for a machine somebody plays on.
#   pwsh windows/check.ps1 <folder of the bundle>
param([Parameter(Mandatory)][string]$Bundle)
$ErrorActionPreference = 'Stop'

$temp = Join-Path ([IO.Path]::GetTempPath()) "sandtable-check-$PID"
# A folder as a download may leave it: with blanks, brackets and Korean letters.
$folder = Join-Path $temp '새 폴더 (1)'
$saves = Join-Path $temp '기록'
New-Item -ItemType Directory $temp, $saves | Out-Null
Copy-Item -Recurse $Bundle $folder
$env:LOCALAPPDATA = $saves
$launcher = Join-Path $folder 'sandtable.cmd'
$port = [regex]::Match((Get-Content -Raw $launcher), 'set "PORT=(\d+)"').Groups[1].Value
$url = "http://127.0.0.1:$port/"
$nothing = Join-Path $temp 'nothing' # for `pause`: nobody presses a key here
New-Item $nothing | Out-Null

function Start-Launcher([string]$name) {
  # 949 is the code page that a Korean Windows opens a console with.
  Start-Process cmd.exe -ArgumentList "/d /c `"chcp 949 >nul & call `"$launcher`"`"" -WorkingDirectory $temp -PassThru `
    -NoNewWindow -RedirectStandardInput $nothing -RedirectStandardOutput (Join-Path $temp "$name.out") -RedirectStandardError (Join-Path $temp "$name.err")
}

# Only what is ours: the browser that the launcher opens keeps its files next to it.
$ours = Join-Path $saves 'sandtable'
function Read-Log { Get-Content -Raw -Encoding utf8 (Get-ChildItem -Recurse $ours -Filter server.log).FullName }

function Show([string]$name) {
  foreach ($end in 'out', 'err') { Get-Content -Encoding utf8 (Join-Path $temp "$name.$end") | ForEach-Object { Write-Host "  $name.$end | $_" } }
}

function Assert([bool]$ok, [string]$what) {
  if (-not $ok) { throw "Not so: $what" }
  Write-Host "ok: $what"
}

# What the page gives, once the server answers.
function Wait-Page($launched) {
  foreach ($i in 1..60) {
    try { return (Invoke-WebRequest $url -TimeoutSec 5).Content } catch { if ($launched.HasExited) { break } }
    Start-Sleep 1
  }
  throw 'The server never answered'
}

function Stop-Launcher($launched) {
  taskkill /T /F /PID $launched.Id | Out-Null
  Start-Sleep 1
}

$first = $again = $null
try {
  $first = Start-Launcher 'first'
  $page = Wait-Page $first
  Assert ($page -match '<title>sandtable</title>') 'the first page comes'
  $files = [regex]::Matches($page, '(?:src|href)="/(assets/[^"]+)"') | ForEach-Object { $_.Groups[1].Value }
  Assert ($files.Count -ge 2) 'it names its script and its style'
  foreach ($file in $files) { Assert ((Invoke-WebRequest "$url$file").StatusCode -eq 200) "$file comes" }
  Assert ((Invoke-WebRequest "${url}api/match?id=default").StatusCode -eq 200) 'there is a match'
  $seed = [regex]::Match((Read-Log), 'seed=(\d+)').Groups[1].Value
  Assert ($seed -ne '') "it has a seed ($seed)"
  Assert (-not (Get-ChildItem -Recurse $folder -Filter '*.log')) 'nothing is written into the bundle'

  $second = Start-Launcher 'second'
  Assert ($second.WaitForExit(60000)) 'a second one ends by itself while the first runs'
  Assert ((Get-Content -Raw -Encoding utf8 (Join-Path $temp 'second.out')) -match "포트 $port") 'and says why'

  Stop-Launcher $first
  $again = Start-Launcher 'again'
  Wait-Page $again | Out-Null
  Assert ((Read-Log) -match "seed=$seed\b") 'started again it goes on with the same match'
} finally {
  foreach ($launched in $first, $again) { if ($launched -and -not $launched.HasExited) { Stop-Launcher $launched } }
  foreach ($name in 'first', 'second', 'again') { if (Test-Path (Join-Path $temp "$name.out")) { Show $name } }
  if (Test-Path $ours) { Get-ChildItem -Recurse $ours | ForEach-Object { Write-Host "  $($_.FullName)" } }
}
exit 0
