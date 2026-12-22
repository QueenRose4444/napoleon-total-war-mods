# Tests the test-build paths of the installer (Napoleon-Borderless-TEST.bat) and checks that the normal
# install is unchanged, all against a fake game folder in the temp folder. GitHub is stubbed: the
# release list and the downloads come from a fake release built here. Never touches the real game,
# Steam or the network.
# Run:  powershell -ExecutionPolicy Bypass -File tests\test-testbat.ps1
$ErrorActionPreference = 'Stop'
$src = Join-Path (Split-Path $PSScriptRoot) 'src'
$script:NapNoMain = $true
. (Join-Path $src 'vdf.ps1'); . (Join-Path $src 'steam.ps1'); . (Join-Path $src 'installer.ps1')

$fail = 0
function Check([string]$Name, [bool]$Ok) { if ($Ok) { Write-Host "ok   $Name" } else { Write-Host "FAIL $Name" -ForegroundColor Red; $script:fail++ } }
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('nap-testbat-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null

# ---- stubs (they replace the real functions of the same name) ----
$script:answers = New-Object Collections.Queue
function Read-Host { param($Prompt) if ($script:answers.Count -eq 0) { throw "unexpected prompt: $Prompt" }; $script:answers.Dequeue() }
function Confirm-GameClosed { }
function Remove-OldMethod { param($SteamPath, $GameDir) }
function Stop-Installer { param([string]$Text) throw "STOP: $Text" }
$script:web = @{}
function Invoke-WebRequest { param($Uri, $OutFile, $Headers, [switch]$UseBasicParsing) Copy-Item -LiteralPath $script:web[$Uri] -Destination $OutFile }
$script:releaseList = @()
$script:latest = $null
function Invoke-GitHubApi { param([string]$Path, [string]$What) if ($Path -eq 'releases/latest') { $script:latest } else { $script:releaseList } }
$script:opened = @()
function Start-Process { param($FilePath, $ArgumentList) $script:opened += , @($FilePath, $ArgumentList) }

# ---- helpers ----
function Run([scriptblock]$Code) { (& $Code *>&1 | Out-String) }
function Bytes([string]$Text) { [Text.Encoding]::ASCII.GetBytes($Text) }
function Put([string]$Dir, [string]$Name, [string]$Text) { [IO.File]::WriteAllBytes((Join-Path $Dir $Name), (Bytes $Text)) }
function Get-Text([string]$Dir, [string]$Name) { $p = Join-Path $Dir $Name; if (Test-Path -LiteralPath $p) { [IO.File]::ReadAllText($p) } else { $null } }
function Has([string]$Dir, [string]$Name) { Test-Path -LiteralPath (Join-Path $Dir $Name) }

# A fake release: a real zip (dinput8.dll, napoleon-fixes.ini, README.txt) plus its .sha256, both
# "downloadable" through the stubbed Invoke-WebRequest. Settings text is 'TEST INI <tag>'.
function New-FakeRelease([string]$Tag, [bool]$Pre, [bool]$WithAssets = $true, [string]$BadSha = '', [string]$IniText = '') {
    $dir = Join-Path $tmp "assets-$Tag"; $pack = Join-Path $dir 'pack'
    New-Item -ItemType Directory -Path $pack -Force | Out-Null
    Put $pack 'dinput8.dll' "MZ napoleon-fixes test dll $Tag"
    Put $pack 'napoleon-fixes.ini' $(if ($IniText) { $IniText } else { "TEST INI $Tag" })
    Put $pack 'README.txt' 'readme'
    $zipName = "napoleon-fixes-$Tag.zip"; $zip = Join-Path $dir $zipName
    Compress-Archive -Path (Join-Path $pack '*') -DestinationPath $zip
    $hash = if ($BadSha) { $BadSha } else { (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLower() }
    $shaPath = "$zip.sha256"; [IO.File]::WriteAllText($shaPath, "$hash  $zipName`n")
    $script:web["https://example.invalid/$Tag/$zipName"] = $zip
    $script:web["https://example.invalid/$Tag/$zipName.sha256"] = $shaPath
    $assets = if ($WithAssets) {
        @([pscustomobject]@{ name = $zipName; browser_download_url = "https://example.invalid/$Tag/$zipName" },
          [pscustomobject]@{ name = "$zipName.sha256"; browser_download_url = "https://example.invalid/$Tag/$zipName.sha256" })
    } else { @([pscustomobject]@{ name = 'something-else.txt'; browser_download_url = 'https://example.invalid/x' }) }
    [pscustomobject]@{ tag_name = $Tag; prerelease = $Pre; draft = $false; assets = $assets }
}

$n = 0
function New-Game { $script:n++; $g = Join-Path $tmp "game$script:n"; New-Item -ItemType Directory -Path $g | Out-Null; $g }
# What a v0.2.1 install leaves: our dll, the user's edited ini, the version file (and a log).
function Add-V021([string]$G) {
    Put $G 'dinput8.dll' 'MZ napoleon-fixes release dll 0.2.1'
    Put $G 'napoleon-fixes.ini' 'USER INI (edited)'
    Put $G 'napoleon-fixes.version' 'v0.2.1'
    Put $G 'napoleon-fixes.log' 'LOG from 0.2.1'
}

$relOld = New-FakeRelease 'v0.2.1' $false
$relTest = New-FakeRelease 'v0.3.0-test' $true
$relTest2 = New-FakeRelease 'v0.3.1-test' $true
$relNoAssets = New-FakeRelease 'v0.3.2-test' $true $false
$relBad = New-FakeRelease 'v0.3.3-test' $true $true ('0' * 64)
$script:latest = $relOld
$script:releaseList = @($relOld)
$script:NapTest = $true
$bk = $script:NapBeforeTestDir

# ---- finding the release ----
Write-Host '-- finding the pre-release'
$list = @($relNoAssets, $relTest2, $relOld, $relTest)
$sel = Select-TestRelease $list
Check 'newest pre-release that has the assets (skips one without assets and the stable release)' ($sel.Tag -eq 'v0.3.1-test' -and $sel.Zip.name -eq 'napoleon-fixes-v0.3.1-test.zip' -and $sel.Sha.name -like '*.sha256')
Check 'a list with no usable pre-release gives nothing' ($null -eq (Select-TestRelease @($relOld, $relNoAssets)))
Check 'a single release (not a list) works' ((Select-TestRelease $relTest).Tag -eq 'v0.3.0-test')
$script:releaseList = $list
Check 'Get-TestRelease asks the API and takes the newest' ((Get-TestRelease).Tag -eq 'v0.3.1-test')
$script:releaseList = @($relOld)
$msg = try { Get-TestRelease | Out-Null; '' } catch { $_.Exception.Message }
Check 'Get-TestRelease stops when there is no test build' ($msg -like 'STOP: No test build*')
$script:releaseList = @($relTest)

# ---- 1. fresh install, nothing before ----
Write-Host '-- fresh install'
$g = New-Game
$out = Run { Install-Nap $null $g }
Check 'fresh: test dll installed' ((Get-Text $g 'dinput8.dll') -eq 'MZ napoleon-fixes test dll v0.3.0-test')
Check 'fresh: test ini installed' ((Get-Text $g 'napoleon-fixes.ini') -eq 'TEST INI v0.3.0-test')
Check 'fresh: version file has the pre-release tag' ((Get-Text $g 'napoleon-fixes.version') -eq 'v0.3.0-test')
Check 'fresh: backup folder exists and is empty (marks "nothing before")' ((Has $g $bk) -and @(Get-ChildItem -LiteralPath (Join-Path $g $bk)).Count -eq 0)
Check 'fresh: output shows before and now' ($out -match 'Before: no dinput8.dll' -and $out -match 'Now:\s+napoleon-fixes dinput8.dll, version v0.3.0-test, settings file')
Check 'fresh: no temp files left in the game folder' (@(Get-ChildItem -LiteralPath $g).Count -eq 4)
Put $g 'napoleon-fixes.log' 'TEST LOG'
$out = Run { Uninstall-Nap $null $g }
Check 'fresh remove: dll, ini and version are gone (there was none before)' (-not (Has $g 'dinput8.dll') -and -not (Has $g 'napoleon-fixes.ini') -and -not (Has $g 'napoleon-fixes.version'))
Check 'fresh remove: log kept as napoleon-fixes-test.log' ((Get-Text $g 'napoleon-fixes-test.log') -eq 'TEST LOG' -and -not (Has $g 'napoleon-fixes.log'))
Check 'fresh remove: backup folder deleted' (-not (Has $g $bk))
Check 'fresh remove: says nothing installed' ($out -match 'back to having no dinput8.dll')

# ---- 2. over v0.2.1 ----
Write-Host '-- over v0.2.1'
$g = New-Game; Add-V021 $g
$out = Run { Install-Nap $null $g }
$b = Join-Path $g $bk
Check 'v021: backup holds our dll, the user ini and the version file' ((Get-Text $b 'dinput8.dll') -eq 'MZ napoleon-fixes release dll 0.2.1' -and (Get-Text $b 'napoleon-fixes.ini') -eq 'USER INI (edited)' -and (Get-Text $b 'napoleon-fixes.version') -eq 'v0.2.1')
Check 'v021: the log is not part of the backup' (-not (Has $b 'napoleon-fixes.log'))
Check 'v021: test files installed' ((Get-Text $g 'dinput8.dll') -like '*test dll v0.3.0-test' -and (Get-Text $g 'napoleon-fixes.ini') -eq 'TEST INI v0.3.0-test' -and (Get-Text $g 'napoleon-fixes.version') -eq 'v0.3.0-test')
Check 'v021: output shows before (v0.2.1) and now (test tag)' ($out -match 'Before: napoleon-fixes dinput8.dll, version v0.2.1' -and $out -match 'Now:\s+napoleon-fixes dinput8.dll, version v0.3.0-test')
Check 'v021: Get-InstalledVersion shows the test tag' ((Get-InstalledVersion $g) -eq 'v0.3.0-test')
Put $g 'napoleon-fixes.log' 'TEST LOG'
$out = Run { Uninstall-Nap $null $g }
Check 'v021 remove: dll, ini and version restored exactly' ((Get-Text $g 'dinput8.dll') -eq 'MZ napoleon-fixes release dll 0.2.1' -and (Get-Text $g 'napoleon-fixes.ini') -eq 'USER INI (edited)' -and (Get-Text $g 'napoleon-fixes.version') -eq 'v0.2.1')
Check 'v021 remove: test log kept under the test name' ((Get-Text $g 'napoleon-fixes-test.log') -eq 'TEST LOG' -and -not (Has $g 'napoleon-fixes.log'))
Check 'v021 remove: backup folder deleted' (-not (Has $g $bk))
Check 'v021 remove: says back to v0.2.1' ($out -match 'back to v0\.2\.1')

# ---- 3. over another mod's dll ----
Write-Host '-- over another mod'
$g = New-Game; Put $g 'dinput8.dll' 'MZ some other mod'
$script:answers.Enqueue('n')
$out = Run { Install-Nap $null $g }
Check 'other mod, answer no: nothing changed' ((Get-Text $g 'dinput8.dll') -eq 'MZ some other mod' -and -not (Has $g $bk) -and -not (Has $g 'dinput8.dll.other-mod-backup') -and -not (Has $g 'napoleon-fixes.ini') -and $out -match 'Nothing changed')
$script:answers.Enqueue('y')
$out = Run { Install-Nap $null $g }
Check 'other mod, answer yes: test dll installed' ((Get-Text $g 'dinput8.dll') -like '*test dll v0.3.0-test')
Check 'other mod: kept as dinput8.dll.other-mod-backup' ((Get-Text $g 'dinput8.dll.other-mod-backup') -eq 'MZ some other mod')
Check 'other mod: backup folder holds the other mod dll and no ini or version' ((Get-Text (Join-Path $g $bk) 'dinput8.dll') -eq 'MZ some other mod' -and -not (Has (Join-Path $g $bk) 'napoleon-fixes.ini') -and -not (Has (Join-Path $g $bk) 'napoleon-fixes.version'))
Check 'other mod: output says another mod before' ($out -match "Before: another mod's dinput8.dll, no settings file")
$out = Run { Uninstall-Nap $null $g }
Check 'other mod remove: the other mod dll is back, test ini and version gone' ((Get-Text $g 'dinput8.dll') -eq 'MZ some other mod' -and -not (Has $g 'napoleon-fixes.ini') -and -not (Has $g 'napoleon-fixes.version'))
Check 'other mod remove: the duplicate other-mod-backup is gone, backup folder deleted' (-not (Has $g 'dinput8.dll.other-mod-backup') -and -not (Has $g $bk))
Check 'other mod remove: says back to the other mod' ($out -match 'other mod''s dinput8.dll')

# ---- 4. installing twice ----
Write-Host '-- installing twice'
$g = New-Game; Add-V021 $g
Run { Install-Nap $null $g } | Out-Null
Put $g 'napoleon-fixes.ini' 'USER EDITED THE TEST INI'
$script:releaseList = @($relTest2, $relTest)
$out = Run { Install-Nap $null $g }
Check 'twice: newest pre-release is used the second time' ((Get-Text $g 'napoleon-fixes.version') -eq 'v0.3.1-test' -and (Get-Text $g 'napoleon-fixes.ini') -eq 'TEST INI v0.3.1-test')
Check 'twice: the backup is still the real original' ((Get-Text (Join-Path $g $bk) 'dinput8.dll') -eq 'MZ napoleon-fixes release dll 0.2.1' -and (Get-Text (Join-Path $g $bk) 'napoleon-fixes.ini') -eq 'USER INI (edited)' -and (Get-Text (Join-Path $g $bk) 'napoleon-fixes.version') -eq 'v0.2.1')
Check 'twice: says the backup is kept' ($out -match 'already in')
Run { Uninstall-Nap $null $g } | Out-Null
Check 'twice: remove goes back to v0.2.1 and the user ini' ((Get-Text $g 'dinput8.dll') -eq 'MZ napoleon-fixes release dll 0.2.1' -and (Get-Text $g 'napoleon-fixes.ini') -eq 'USER INI (edited)' -and (Get-Text $g 'napoleon-fixes.version') -eq 'v0.2.1' -and -not (Has $g $bk))
$script:releaseList = @($relTest)

# ---- 5. removing with no backup ----
Write-Host '-- remove without a backup'
$g = New-Game; Add-V021 $g
$out = Run { Uninstall-Nap $null $g }
Check 'no backup: our dll, ini and version removed' (-not (Has $g 'dinput8.dll') -and -not (Has $g 'napoleon-fixes.ini') -and -not (Has $g 'napoleon-fixes.version'))
Check 'no backup: the log is kept as napoleon-fixes-test.log' ((Get-Text $g 'napoleon-fixes-test.log') -eq 'LOG from 0.2.1' -and -not (Has $g 'napoleon-fixes.log'))
Check 'no backup: says it was a normal uninstall' ($out -match 'no backup')
$g = New-Game; Put $g 'dinput8.dll' 'MZ some other mod'; Put $g 'napoleon-fixes.ini' 'x'
Run { Uninstall-Nap $null $g } | Out-Null
Check 'no backup: another mod''s dll is left alone' ((Get-Text $g 'dinput8.dll') -eq 'MZ some other mod' -and -not (Has $g 'napoleon-fixes.ini'))
$g = New-Game; Put $g 'dinput8.dll' 'MZ napoleon-fixes test'; Put $g 'dinput8.dll.other-mod-backup' 'MZ some other mod'
Run { Uninstall-Nap $null $g } | Out-Null
Check 'no backup: other-mod-backup is put back like the normal uninstall' ((Get-Text $g 'dinput8.dll') -eq 'MZ some other mod' -and -not (Has $g 'dinput8.dll.other-mod-backup'))

# ---- 6. the log ----
Write-Host '-- the log'
$g = New-Game; Add-V021 $g
Run { Install-Nap $null $g } | Out-Null
Put $g 'napoleon-fixes.log' 'FIRST TEST LOG'
Run { Uninstall-Nap $null $g } | Out-Null
Run { Install-Nap $null $g } | Out-Null
Put $g 'napoleon-fixes.log' 'SECOND TEST LOG'
Run { Uninstall-Nap $null $g } | Out-Null
Check 'a second test log does not overwrite the first' ((Get-Text $g 'napoleon-fixes-test.log') -eq 'FIRST TEST LOG' -and (Get-Text $g 'napoleon-fixes-test-2.log') -eq 'SECOND TEST LOG')
$g = New-Game
Run { Install-Nap $null $g } | Out-Null
Run { Uninstall-Nap $null $g } | Out-Null
Check 'no log: nothing invented' (-not (Has $g 'napoleon-fixes-test.log') -and -not (Has $g 'napoleon-fixes.log'))
$script:opened = @()
$g = New-Game; Put $g 'napoleon-fixes-test.log' 'old'
$out = Run { Open-NapLog $g }
Check 'open log: falls back to the test log' ($script:opened.Count -eq 1 -and $script:opened[0][0] -eq 'notepad.exe' -and $script:opened[0][1] -like '*napoleon-fixes-test.log*')
Put $g 'napoleon-fixes.log' 'new'; $script:opened = @()
Run { Open-NapLog $g } | Out-Null
Check 'open log: prefers the current log' ($script:opened[0][1] -like '*napoleon-fixes.log"')
$g = New-Game; $script:opened = @()
$out = Run { Open-NapLog $g }
Check 'open log: none says so' ($script:opened.Count -eq 0 -and $out -match 'no log yet')

# ---- 7. download check ----
Write-Host '-- download check'
$g = New-Game; Add-V021 $g
$script:releaseList = @($relBad)
$msg = try { Run { Install-Nap $null $g } | Out-Null; '' } catch { $_.Exception.Message }
Check 'bad SHA-256: stops before changing anything' ($msg -like 'STOP: Download check failed*' -and (Get-Text $g 'dinput8.dll') -eq 'MZ napoleon-fixes release dll 0.2.1' -and -not (Has $g $bk))
$script:releaseList = @($relTest)

# ---- 8. the normal install is unchanged ----
Write-Host '-- normal install'
$script:NapTest = $false
$script:latest = $relOld
$g = New-Game; Add-V021 $g
Put $g 'napoleon-fixes.version' 'v0.2.0'; Put $g 'dinput8.dll' 'MZ napoleon-fixes release dll 0.2.0'
$out = Run { Install-Nap $null $g }
Check 'normal: installs the latest release, keeps the user ini' ((Get-Text $g 'dinput8.dll') -like '*test dll v0.2.1' -and (Get-Text $g 'napoleon-fixes.ini') -eq 'USER INI (edited)' -and (Get-Text $g 'napoleon-fixes.version') -eq 'v0.2.1')
Check 'normal: no backup folder made, no test-build warning' (-not (Has $g $bk) -and $out -notmatch 'test build backup')
Check 'normal: output has no TEST BUILD wording' ($out -cnotmatch 'TEST')
# with a test backup present: warns, does not touch it
$g = New-Game; Add-V021 $g
New-Item -ItemType Directory -Path (Join-Path $g $bk) | Out-Null; Put (Join-Path $g $bk) 'napoleon-fixes.version' 'v0.2.0'
$out = Run { Install-Nap $null $g }
Check 'normal: warns once about the test backup and names the TEST .bat option 2' (([regex]::Matches($out, 'test build backup')).Count -eq 1 -and $out -match 'Napoleon-Borderless-TEST.bat and choose 2')
Check 'normal: leaves the backup folder alone' ((Get-Text (Join-Path $g $bk) 'napoleon-fixes.version') -eq 'v0.2.0')
Check 'normal: still installs' ((Get-Text $g 'napoleon-fixes.version') -eq 'v0.2.1')
# the normal uninstall still deletes the log and ignores any backup folder
New-Item -ItemType Directory -Path (Join-Path $g 'napoleon-fixes-logs') | Out-Null
Put $g 'napoleon-fixes-logs\2026-12-22_16-30-00.log' 'OLD'
Run { Uninstall-Nap $null $g } | Out-Null
Check 'normal uninstall: earlier logs and their folder are gone' (-not (Has $g 'napoleon-fixes-logs'))
$g2 = New-Game; New-Item -ItemType Directory -Path (Join-Path $g2 'napoleon-fixes-logs') | Out-Null
Put $g2 'napoleon-fixes-logs\a.log' 'OLD'; Put $g2 'napoleon-fixes-logs\mine.txt' 'MINE'
Remove-NapOldLogs $g2
Check 'earlier logs: a file of yours in there stays' ((Has $g2 'napoleon-fixes-logs\mine.txt') -and -not (Has $g2 'napoleon-fixes-logs\a.log'))
Check 'normal uninstall: removes dll, ini, version and log; no -test log; leaves the backup folder' (-not (Has $g 'dinput8.dll') -and -not (Has $g 'napoleon-fixes.log') -and -not (Has $g 'napoleon-fixes-test.log') -and (Has $g $bk))

# ---- 9. Napoleon-Network-TEST.bat: the test install with the window fixes off ----
# The fake release carries the real shipped ini (with test-style network values) so the keys are there.
$realIni = [IO.File]::ReadAllText((Join-Path (Split-Path $PSScriptRoot) 'dll\napoleon-fixes.ini'))
Check 'shipped ini has every window key' (@($script:NapWindowKeys | Where-Object { $realIni -notmatch "(?m)^$_ = " }).Count -eq 0)
$testIni = $realIni -replace '(?m)^relay_join = false', 'relay_join = true'
$relNet = New-FakeRelease 'v0.3.4-test' $true $true '' $testIni
$script:releaseList = @($relNet, $relOld)
$script:NapTest = $true; $script:NapNoWindow = $true
$g = New-Game; Add-V021 $g
$out = Run { Install-NapTest $g }
$ini = Get-Text $g 'napoleon-fixes.ini'
Check 'network: every window key is false' ((Get-IniWindowKeysOn (Join-Path $g 'napoleon-fixes.ini')).Count -eq 0)
foreach ($k in $script:NapWindowKeys) { Check "network: $k = false" ($ini -match "(?m)^$k = false\r?$") }
Check 'network: test network values kept' ($ini -match '(?m)^relay_join = true' -and $ini -match '(?m)^net_log = true')
Check 'network: log still on' ($ini -match '(?m)^log = true')
Check 'network: comments untouched (same line count)' (($ini -split "`n").Count -eq ($testIni -split "`n").Count)
Check 'network: says the window fixes are off' ($out -match 'Switched the window fixes off')
Check 'network: backup made of the user ini' ((Get-Text (Join-Path $g $bk) 'napoleon-fixes.ini') -eq 'USER INI (edited)')
Check 'network: test dll installed' ((Get-Text $g 'dinput8.dll') -eq 'MZ napoleon-fixes test dll v0.3.4-test')
# going back works the same as the TEST .bat
Run { Uninstall-Nap $null $g } | Out-Null
Check 'network: option 2 puts the user ini back' ((Get-Text $g 'napoleon-fixes.ini') -eq 'USER INI (edited)' -and -not (Has $g $bk))
# an ini without the keys (cannot switch them off) stops instead of claiming success
$relNoKeys = New-FakeRelease 'v0.3.5-test' $true
$script:releaseList = @($relNoKeys)
$g = New-Game
$threw = $false; try { Run { Install-NapTest $g } | Out-Null } catch { $threw = $_.Exception.Message -match 'Could not switch off' }
Check 'network: an ini without the window keys stops with a message' $threw
# the plain TEST .bat does not touch the window keys
$script:NapNoWindow = $false; $script:releaseList = @($relNet)
$g = New-Game
Run { Install-NapTest $g } | Out-Null
Check 'TEST: window keys left as shipped' ((Get-Text $g 'napoleon-fixes.ini') -eq $testIni)

Remove-Item -LiteralPath $tmp -Recurse -Force
if ($fail) { Write-Host "$fail failed" -ForegroundColor Red; exit 1 } else { Write-Host 'all passed' -ForegroundColor Green }
