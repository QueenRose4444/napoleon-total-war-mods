# --- installer.ps1: the menu the .bat shows ----------------------------------------------------
# Installs napoleon-fixes (dinput8.dll + napoleon-fixes.ini) into the game folder from the latest
# GitHub release, checking its SHA-256. Also removes the old v0.1.x launch-option method.
#
# The same file is built into two .bat files. build.ps1 puts `$script:NapTest = $true` in front of it
# for Napoleon-Borderless-TEST.bat, which installs the newest pre-release instead of the latest
# release, backs up what was installed first, and can go back to it. Napoleon-Network-TEST.bat also
# sets `$script:NapNoWindow`: the same test install with the window fixes switched off in the ini,
# so only the network fixes and the log are on. Tests set `$script:NapNoMain` so that loading this
# file does not show the menu.

$ErrorActionPreference = 'Stop'
if ($null -eq $script:NapTest) { $script:NapTest = $false }
if ($null -eq $script:NapNoWindow) { $script:NapNoWindow = $false }
if ($script:NapNoWindow) { $script:NapTest = $true }
$script:NapRepo = 'QueenRose4444/napoleon-total-war-mods'
$script:NapDll = 'dinput8.dll'
$script:NapIni = 'napoleon-fixes.ini'
$script:NapLog = 'napoleon-fixes.log'
$script:NapVersionFile = 'napoleon-fixes.version'
$script:NapOtherDllBackup = 'dinput8.dll.other-mod-backup'
$script:NapBeforeTestDir = 'napoleon-fixes-before-test'
$script:NapTestLog = 'napoleon-fixes-test.log'
# Logs of the last game starts (0.4.0 and newer).
$script:NapOldLogs = 'napoleon-fixes-logs'

function Write-Step([string]$Text) { Write-Host "  $Text" }
function Write-Good([string]$Text) { Write-Host "  $Text" -ForegroundColor Green }
function Write-Warn([string]$Text) { Write-Host "  $Text" -ForegroundColor Yellow }
function Stop-Installer([string]$Text) { Write-Host "  $Text" -ForegroundColor Red; exit 1 }

function Wait-Until([scriptblock]$Condition, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Condition)) { if ((Get-Date) -gt $deadline) { return $false }; Start-Sleep -Milliseconds 500 }
    $true
}

function Confirm-GameClosed {
    if (-not (Get-Process -Name Napoleon -ErrorAction SilentlyContinue)) { return }
    Write-Warn 'Napoleon is running. Close the game first.'
    Write-Step 'Waiting for it to close...'
    while (Get-Process -Name Napoleon -ErrorAction SilentlyContinue) { Start-Sleep -Milliseconds 500 }
    Start-Sleep -Seconds 1
}

# True when the file is our DLL (it carries its own name), false for another mod's dinput8.dll.
function Test-OurDll([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return $false }
    [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($Path)).Contains('napoleon-fixes')
}

function Get-InstalledVersion([string]$GameDir) {
    $f = Join-Path $GameDir $script:NapVersionFile
    if (Test-Path -LiteralPath $f) { return ([IO.File]::ReadAllText($f)).Trim() }
    if (Test-OurDll (Join-Path $GameDir $script:NapDll)) { return 'installed (version unknown)' }
    $null
}

# ---- the old v0.1.x method: a Steam launch option running napoleon-borderless.ps1 ----------------

function Test-OldLaunchOption([string]$SteamPath) {
    foreach ($f in Get-SteamConfigFiles $SteamPath) {
        if ([IO.File]::ReadAllText($f).Contains($script:NapScriptName)) { return $true }
    }
    $false
}

# Steam rewrites its config when it exits, so it must be closed while we edit it.
function Invoke-WithSteamClosed([string]$SteamPath, [scriptblock]$Action) {
    if (-not (Get-Process -Name steam -ErrorAction SilentlyContinue)) { & $Action; return $true }
    Write-Warn 'Steam has to restart to remove the old launch option.'
    $a = Read-Host '  Restart Steam now? [Y/n]'
    if ($a -match '^[nN]') { return $false }
    $steamExe = Join-Path $SteamPath 'steam.exe'
    Start-Process -FilePath $steamExe -ArgumentList '-shutdown'
    Write-Step 'Waiting for Steam to close...'
    if (-not (Wait-Until { -not (Get-Process -Name steam -ErrorAction SilentlyContinue) } 90)) {
        Write-Warn 'Steam did not close within 90 seconds.'
        return $false
    }
    Start-Sleep -Seconds 2   # let it finish writing its files
    & $Action
    Write-Step 'Starting Steam...'
    Start-Process -FilePath $steamExe
    $true
}

function Remove-OldLaunchOptions([string]$SteamPath) {
    $n = 0
    foreach ($f in Get-SteamConfigFiles $SteamPath) {
        $text = [IO.File]::ReadAllText($f)
        $found = Find-VdfBlock $text $script:NapAppPath 'LaunchOptions'
        if (-not $found.Value) { continue }
        $old = ConvertFrom-VdfString $found.Value.Value
        $new = Remove-NapLaunchOption $old
        if ($new -eq $old) { continue }
        $backup = "$f.borderless-backup"
        if (-not (Test-Path -LiteralPath $backup)) { Copy-Item -LiteralPath $f -Destination $backup }
        $out = Set-VdfValue $text $script:NapAppPath 'LaunchOptions' $new $found
        [IO.File]::WriteAllText($f, $out, (New-Object Text.UTF8Encoding $false))
        $n++
    }
    $n
}

function Remove-OldMethod([string]$SteamPath, [string]$GameDir) {
    # Only the launch option needs Steam closed; a leftover script file is just deleted.
    if (Test-OldLaunchOption $SteamPath) {
        Write-Host ''
        Write-Warn 'The older version (a Steam launch option) is still set up. It is not needed any more.'
        $done = Invoke-WithSteamClosed $SteamPath {
            $n = Remove-OldLaunchOptions $SteamPath
            Write-Good "Old launch option removed ($n Steam account(s))."
        }
        if (-not $done) {
            Write-Warn 'Steam was left open, so remove it by hand:'
            Write-Step 'Steam > right-click Napoleon > Properties > General > Launch Options > delete the conhost/powershell text.'
        }
    }
    $oldScript = Join-Path $GameDir $script:NapScriptName
    if (Test-Path -LiteralPath $oldScript) { Remove-Item -LiteralPath $oldScript; Write-Good "Removed $($script:NapScriptName)." }
}

# ---- download ----------------------------------------------------------------------------------

function Invoke-GitHubApi([string]$Path, [string]$What) {
    # Windows PowerShell 5.1 may default to TLS 1.0, which GitHub refuses.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    $headers = @{ 'User-Agent' = 'napoleon-total-war-mods-installer'; 'Accept' = 'application/vnd.github+json' }
    try {
        Invoke-RestMethod -Uri "https://api.github.com/repos/$($script:NapRepo)/$Path" -Headers $headers
    } catch {
        Stop-Installer "Could not reach GitHub to download $What`: $($_.Exception.Message)"
    }
}

# The zip and checksum assets of one release, or $null when it lacks either.
function Get-ReleaseAssets($Rel) {
    $zip = $Rel.assets | Where-Object { $_.name -like 'napoleon-fixes-*.zip' } | Select-Object -First 1
    $sha = $Rel.assets | Where-Object { $_.name -eq "$($zip.name).sha256" } | Select-Object -First 1
    if (-not $zip -or -not $sha) { return $null }
    [pscustomobject]@{ Tag = $Rel.tag_name; Zip = $zip; Sha = $sha }
}

function Get-LatestRelease {
    $rel = Invoke-GitHubApi 'releases/latest' 'the latest version'
    $r = Get-ReleaseAssets $rel
    if (-not $r) { Stop-Installer "The latest release ($($rel.tag_name)) has no napoleon-fixes zip and checksum." }
    $r
}

# The newest pre-release that has the zip and checksum (the list is newest first). No tag is
# hard-coded, so later test builds work with the same .bat.
function Select-TestRelease($Releases) {
    foreach ($rel in @($Releases)) {
        if (-not $rel.prerelease -or $rel.draft) { continue }
        $r = Get-ReleaseAssets $rel
        if ($r) { return $r }
    }
    $null
}

function Get-TestRelease {
    $r = Select-TestRelease (Invoke-GitHubApi 'releases?per_page=30' 'the newest test build')
    if (-not $r) { Stop-Installer 'No test build is published right now (no pre-release with a napoleon-fixes zip and checksum).' }
    $r
}

# Downloads, checks the SHA-256 and unpacks. Returns the folder with the files.
function Get-ReleaseFiles($Release) {
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('napoleon-borderless-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    $zipPath = Join-Path $tmp $Release.Zip.name
    $headers = @{ 'User-Agent' = 'napoleon-total-war-mods-installer' }
    Write-Step "Downloading $($Release.Zip.name)..."
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest -Uri $Release.Zip.browser_download_url -OutFile $zipPath -Headers $headers -UseBasicParsing
    # GitHub serves the .sha256 as application/octet-stream, so save it and read it as text.
    $shaPath = Join-Path $tmp $Release.Sha.name
    Invoke-WebRequest -Uri $Release.Sha.browser_download_url -OutFile $shaPath -Headers $headers -UseBasicParsing
    $want = ([IO.File]::ReadAllText($shaPath).Trim() -split '\s+')[0]
    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath $zipPath).Hash
    if ($got -ne $want.ToUpper()) { Stop-Installer "Download check failed (SHA-256 $got, expected $want). Nothing was changed." }
    Write-Good 'Download checked (SHA-256 matches).'
    $out = Join-Path $tmp 'files'
    Expand-Archive -LiteralPath $zipPath -DestinationPath $out
    if (-not (Test-Path -LiteralPath (Join-Path $out $script:NapDll))) { Stop-Installer 'The download has no dinput8.dll. Nothing was changed.' }
    $out
}

# ---- menu actions ------------------------------------------------------------------------------

# Asks before replacing another mod's dinput8.dll and keeps it as dinput8.dll.other-mod-backup.
# Returns $false when the user says no (nothing was changed).
function Resolve-OtherModDll([string]$GameDir) {
    $dll = Join-Path $GameDir $script:NapDll
    if ((Test-Path -LiteralPath $dll) -and -not (Test-OurDll $dll)) {
        Write-Warn 'Another mod already uses a dinput8.dll in the game folder. Only one can be there.'
        $a = Read-Host '  Replace it? It is kept as dinput8.dll.other-mod-backup [y/N]'
        if ($a -notmatch '^[yY]') { Write-Step 'Nothing changed.'; return $false }
        Copy-Item -LiteralPath $dll -Destination (Join-Path $GameDir $script:NapOtherDllBackup) -Force
    }
    $true
}

function Install-Nap([string]$SteamPath, [string]$GameDir) {
    Confirm-GameClosed
    if ($script:NapTest) { Install-NapTest $GameDir; return }
    if (Test-Path -LiteralPath (Join-Path $GameDir $script:NapBeforeTestDir)) {
        Write-Warn "A test build backup is in the game folder ($($script:NapBeforeTestDir)\). The settings file may still be the test one."
        Write-Step 'To go back to what you had before the test, run Napoleon-Borderless-TEST.bat and choose 2.'
    }
    $rel = Get-LatestRelease
    Write-Step "Latest version: $($rel.Tag)"
    $files = Get-ReleaseFiles $rel

    $dll = Join-Path $GameDir $script:NapDll
    if (-not (Resolve-OtherModDll $GameDir)) { return }
    Copy-Item -LiteralPath (Join-Path $files $script:NapDll) -Destination $dll -Force
    Write-Good "Installed $($script:NapDll)."

    $ini = Join-Path $GameDir $script:NapIni
    if (Test-Path -LiteralPath $ini) {
        Write-Good "Kept your settings ($($script:NapIni))."
    } else {
        Copy-Item -LiteralPath (Join-Path $files $script:NapIni) -Destination $ini
        Write-Good "Installed $($script:NapIni) (settings, open it in Notepad)."
    }
    [IO.File]::WriteAllText((Join-Path $GameDir $script:NapVersionFile), $rel.Tag)
    Remove-Item -LiteralPath (Split-Path $files) -Recurse -Force -ErrorAction SilentlyContinue

    Remove-OldMethod $SteamPath $GameDir
    Write-Host ''
    Write-Good 'Done. Start Napoleon as usual.'
    Write-Step 'In Options > Graphics use Fullscreen, or Windowed at your monitor''s resolution:'
    Write-Step 'both are now borderless, and alt-tab no longer pauses the game.'
}

# ---- test builds (Napoleon-Borderless-TEST.bat) -------------------------------------------------

# One line saying what is in the game folder, for the before / now lines.
function Get-NapSummary([string]$GameDir) {
    $dll = Join-Path $GameDir $script:NapDll
    $d = if (-not (Test-Path -LiteralPath $dll)) { 'no dinput8.dll' }
         elseif (Test-OurDll $dll) { 'napoleon-fixes dinput8.dll' }
         else { 'another mod''s dinput8.dll' }
    $v = Join-Path $GameDir $script:NapVersionFile
    $vt = if (Test-Path -LiteralPath $v) { ', version ' + ([IO.File]::ReadAllText($v)).Trim() } else { '' }
    $i = if (Test-Path -LiteralPath (Join-Path $GameDir $script:NapIni)) { ', settings file' } else { ', no settings file' }
    $d + $vt + $i
}

# Keeps napoleon-fixes.log as napoleon-fixes-test.log (-2, -3... if that name is taken).
function Save-NapTestLog([string]$GameDir) {
    $log = Join-Path $GameDir $script:NapLog
    if (-not (Test-Path -LiteralPath $log)) { return }
    $name = $script:NapTestLog; $n = 2
    while (Test-Path -LiteralPath (Join-Path $GameDir $name)) {
        $name = [IO.Path]::GetFileNameWithoutExtension($script:NapTestLog) + "-$n" + [IO.Path]::GetExtension($script:NapTestLog); $n++
    }
    Move-Item -LiteralPath $log -Destination (Join-Path $GameDir $name)
    Write-Good "Kept the log as $name (send it if asked)."
}

# Removes the logs of earlier game starts: only our .log files, and the folder when nothing is left in it.
function Remove-NapOldLogs([string]$GameDir) {
    $d = Join-Path $GameDir $script:NapOldLogs
    if (-not (Test-Path -LiteralPath $d)) { return }
    Get-ChildItem -LiteralPath $d -File | Where-Object { $_.Extension -eq '.log' } | Remove-Item
    if (-not (Get-ChildItem -LiteralPath $d -Force)) { Remove-Item -LiteralPath $d }
}

# The [fixes] settings that change the game's window. Napoleon-Network-TEST.bat switches them off.
$script:NapWindowKeys = @('fullscreen_as_borderless', 'keep_running_minimised', 'borderless_windowed', 'stretch_to_monitor', 'confine_cursor')

# Sets `key = value` lines in an ini file. A key that is not there is left out (the DLL then uses
# its default, which is why every window key must be in the shipped ini: checked by the tests).
function Set-IniValues([string]$Path, [hashtable]$Values) {
    $text = [IO.File]::ReadAllText($Path)
    foreach ($k in $Values.Keys) {
        $text = [regex]::Replace($text, "(?m)^(\s*$([regex]::Escape($k))\s*=)[^\r\n]*", "`${1} $($Values[$k])")
    }
    [IO.File]::WriteAllText($Path, $text)
}

# Lists the window keys that are not false in an ini (empty when they are all off).
function Get-IniWindowKeysOn([string]$Path) {
    $text = [IO.File]::ReadAllText($Path)
    @($script:NapWindowKeys | Where-Object { $text -notmatch "(?m)^\s*$([regex]::Escape($_))\s*=\s*false\s*$" })
}

function Install-NapTest([string]$GameDir) {
    $rel = Get-TestRelease
    Write-Step "Newest test build: $($rel.Tag)"
    $files = Get-ReleaseFiles $rel
    foreach ($f in @($script:NapDll, $script:NapIni)) {
        if (-not (Test-Path -LiteralPath (Join-Path $files $f))) { Stop-Installer "The test download has no $f. Nothing was changed." }
    }
    if (-not (Resolve-OtherModDll $GameDir)) { return }

    $before = Get-NapSummary $GameDir
    $backup = Join-Path $GameDir $script:NapBeforeTestDir
    if (Test-Path -LiteralPath $backup) {
        Write-Step "Your backup from before the first test build is already in $($script:NapBeforeTestDir)\ (kept as it is)."
    } else {
        New-Item -ItemType Directory -Path $backup | Out-Null
        $kept = @()
        foreach ($f in @($script:NapDll, $script:NapIni, $script:NapVersionFile)) {
            $p = Join-Path $GameDir $f
            if (Test-Path -LiteralPath $p) { Copy-Item -LiteralPath $p -Destination (Join-Path $backup $f); $kept += $f }
        }
        $what = if ($kept) { $kept -join ', ' } else { 'nothing was installed' }
        Write-Good "Backed up what you have now into $($script:NapBeforeTestDir)\ ($what)."
    }

    Copy-Item -LiteralPath (Join-Path $files $script:NapDll) -Destination (Join-Path $GameDir $script:NapDll) -Force
    Write-Good "Installed the test $($script:NapDll)."
    Copy-Item -LiteralPath (Join-Path $files $script:NapIni) -Destination (Join-Path $GameDir $script:NapIni) -Force
    Write-Good "Installed the test $($script:NapIni) (its test settings are switched on)."
    if ($script:NapNoWindow) {
        $ini = Join-Path $GameDir $script:NapIni
        $off = @{}; foreach ($k in $script:NapWindowKeys) { $off[$k] = 'false' }
        Set-IniValues $ini $off
        $left = Get-IniWindowKeysOn $ini
        if ($left) { Stop-Installer "Could not switch off $($left -join ', ') in $($script:NapIni). Choose 2 to go back." }
        Write-Good 'Switched the window fixes off: the game''s window works as normal, only the network fixes are on.'
    }
    [IO.File]::WriteAllText((Join-Path $GameDir $script:NapVersionFile), $rel.Tag)
    Remove-Item -LiteralPath (Split-Path $files) -Recurse -Force -ErrorAction SilentlyContinue

    Write-Host ''
    Write-Step "Before: $before"
    Write-Step "Now:    $(Get-NapSummary $GameDir)"
    Write-Host ''
    Write-Good 'Done. Start Napoleon as usual and play the test.'
    Write-Step 'To go back to what you had: run this .bat again and choose 2.'
}

# Puts back what the test install replaced and removes what it added.
function Restore-NapBeforeTest([string]$GameDir) {
    $backup = Join-Path $GameDir $script:NapBeforeTestDir
    Write-Step "Before: $(Get-NapSummary $GameDir)"
    foreach ($f in @($script:NapDll, $script:NapIni, $script:NapVersionFile)) {
        $b = Join-Path $backup $f; $p = Join-Path $GameDir $f
        if (Test-Path -LiteralPath $b) {
            Copy-Item -LiteralPath $b -Destination $p -Force
            Write-Good "Put back your $f."
        } elseif (Test-Path -LiteralPath $p) {
            Remove-Item -LiteralPath $p
            Write-Good "Removed $f (you did not have one before the test)."
        }
    }
    # The other mod's dll is back as dinput8.dll, so the copy made at test install is not needed.
    $dll = Join-Path $GameDir $script:NapDll; $other = Join-Path $GameDir $script:NapOtherDllBackup
    if ((Test-Path -LiteralPath $dll) -and (Test-Path -LiteralPath $other) -and -not (Test-OurDll $dll) -and
        ((Get-FileHash -Algorithm SHA256 -LiteralPath $dll).Hash -eq (Get-FileHash -Algorithm SHA256 -LiteralPath $other).Hash)) {
        Remove-Item -LiteralPath $other
    }
    Save-NapTestLog $GameDir
    Remove-Item -LiteralPath $backup -Recurse -Force
    Write-Good "Removed the backup folder ($($script:NapBeforeTestDir)\)."
}

# Says plainly which state the game folder is in.
function Write-NapStateNow([string]$GameDir) {
    $dll = Join-Path $GameDir $script:NapDll
    $ver = Get-InstalledVersion $GameDir
    Write-Host ''
    if (-not (Test-Path -LiteralPath $dll)) { Write-Good 'You are now back to having no dinput8.dll (nothing installed).' }
    elseif (-not (Test-OurDll $dll)) { Write-Good 'You are now back to your other mod''s dinput8.dll.' }
    elseif ($ver -and $ver -notlike 'installed*') { Write-Good "You are now back to $ver." }
    else { Write-Good 'You are now back to the napoleon-fixes you had before (version unknown).' }
}

function Uninstall-Nap([string]$SteamPath, [string]$GameDir) {
    Confirm-GameClosed
    if ($script:NapTest -and (Test-Path -LiteralPath (Join-Path $GameDir $script:NapBeforeTestDir))) {
        Restore-NapBeforeTest $GameDir
        Write-NapStateNow $GameDir
        return
    }
    $dll = Join-Path $GameDir $script:NapDll
    if (Test-OurDll $dll) {
        Remove-Item -LiteralPath $dll
        Write-Good "Removed $($script:NapDll)."
        $other = Join-Path $GameDir $script:NapOtherDllBackup
        if (Test-Path -LiteralPath $other) { Move-Item -LiteralPath $other -Destination $dll; Write-Good 'Put the other mod''s dinput8.dll back.' }
    } elseif (Test-Path -LiteralPath $dll) {
        Write-Warn 'The dinput8.dll in the game folder belongs to another mod: left alone.'
    }
    # The test .bat keeps the log (as napoleon-fixes-test.log) so it can still be sent.
    $remove = @($script:NapIni, $script:NapVersionFile)
    if (-not $script:NapTest) { $remove += $script:NapLog }
    foreach ($f in $remove) {
        $p = Join-Path $GameDir $f
        if (Test-Path -LiteralPath $p) { Remove-Item -LiteralPath $p }
    }
    if ($script:NapTest) { Save-NapTestLog $GameDir }
    else { Remove-NapOldLogs $GameDir }
    Remove-OldMethod $SteamPath $GameDir
    Write-Host ''
    Write-Good $(if ($script:NapTest) { 'Test build removed. (There was no backup, so this is a normal uninstall.)' } else { 'Uninstalled.' })
}

function Open-NapLog([string]$GameDir) {
    $log = @($script:NapLog, $script:NapTestLog) | ForEach-Object { Join-Path $GameDir $_ } | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $log) { Write-Step 'There is no log yet. It is written when the game starts.'; return }
    Start-Process notepad.exe -ArgumentList "`"$log`""
    # The game was often started again since the join that failed: show the earlier logs too.
    $old = Join-Path $GameDir $script:NapOldLogs
    if (Test-Path -LiteralPath $old) {
        Write-Step "Logs of earlier game starts are in $($script:NapOldLogs)\ (opened too)."
        Start-Process explorer.exe -ArgumentList "`"$old`""
    }
}

function Invoke-NapMenu {
    $title = 'Napoleon: Total War - Borderless Fullscreen'
    if ($script:NapNoWindow) { $title = 'Napoleon: Total War - network fixes TEST BUILD (no window changes)' }
    elseif ($script:NapTest) { $title += ' - TEST BUILD' }
    $Host.UI.RawUI.WindowTitle = $title
    Write-Host ''
    Write-Host "  $title" -ForegroundColor Cyan
    Write-Host ('  ' + ('-' * $title.Length))
    if ($script:NapTest) {
        Write-Warn 'This installs the newest pre-release, for testing multiplayer connection fixes.'
        if ($script:NapNoWindow) { Write-Step 'Window fixes stay off (no borderless, no change to alt-tab): only the network fixes.' }
        Write-Step 'It backs up what you have first; choose 2 to go back to it.'
    }
    $steam = Get-SteamPath
    if (-not $steam) { Stop-Installer 'Steam was not found.' }
    $game = Find-NapGameDir $steam
    if (-not $game) { Stop-Installer 'Napoleon: Total War (Steam app 34030) was not found in any Steam library.' }
    Write-Step "Game: $game"
    $installed = Get-InstalledVersion $game
    Write-Step ('Installed: ' + $(if ($installed) { $installed } else { 'no' }))
    Write-Host ''
    if ($script:NapTest) {
        Write-Step '[1] Install test build (backs up what you have first)'
        Write-Step '[2] Remove test build (go back to what you had)'
        Write-Step '[3] Open the game folder'
        Write-Step '[4] Open the log'
    } else {
        Write-Step '[1] Install or update (downloads the latest version)'
        Write-Step '[2] Uninstall'
        Write-Step '[3] Open the game folder'
    }
    Write-Step '[Q] Quit'
    $choice = Read-Host '  Choose'
    switch -Regex ($choice) {
        '^1' { Install-Nap $steam $game }
        '^2' { Uninstall-Nap $steam $game }
        '^3' { Start-Process explorer.exe -ArgumentList "`"$game`"" }
        '^4' { if ($script:NapTest) { Open-NapLog $game } else { Write-Step 'Nothing changed.' } }
        default { Write-Step 'Nothing changed.' }
    }
    exit 0
}

if (-not $script:NapNoMain) { Invoke-NapMenu }
