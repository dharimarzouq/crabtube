<#
.SYNOPSIS
    Installs CrabTube and the tools it uses on Windows.

.DESCRIPTION
    Paste this into PowerShell:

        irm https://raw.githubusercontent.com/dharimarzouq/crabtube/main/install.ps1 | iex

    It installs Scoop (https://scoop.sh) if you don't have it, uses it to
    install whichever of fzf, yt-dlp, deno, ffmpeg and mpv are missing, then
    puts the latest crabtube.exe in %LOCALAPPDATA%\Programs\crabtube and adds
    that folder to your user PATH, and CrabTube to the Start menu. Nothing
    needs administrator rights.

    Run it again at any time to update CrabTube, along with yt-dlp, deno and
    mpv if Scoop installed them. YouTube changes often, and old versions of
    those stop playing videos.

    For testing, set $env:CRABTUBE_ZIP to a local path or URL of a release
    zip to install that instead of the latest release.
#>

# Everything runs inside a script block so that, when piped into iex, none of
# these settings or variables leak into your PowerShell session.
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # downloads are much faster without the progress bar
    # Windows PowerShell 5.1 may default to TLS 1.0, which GitHub refuses.
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $Repo = 'dharimarzouq/crabtube'
    $Asset = 'crabtube-windows-x86_64.zip'
    $InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\crabtube'

    function Step([string]$Message) { Write-Host "==> $Message" -ForegroundColor Cyan }
    function Have([string]$Command) { [bool](Get-Command $Command -ErrorAction SilentlyContinue) }

    # Picks up PATH changes saved since this window opened (Scoop puts some
    # apps, mpv among them, straight on the user PATH rather than as shims).
    function Update-SessionPath {
        $saved = @([Environment]::GetEnvironmentVariable('Path', 'Machine'),
            [Environment]::GetEnvironmentVariable('Path', 'User')) -join ';'
        $seen = @{}
        $merged = foreach ($entry in (($env:PATH, $saved) -join ';') -split ';') {
            $key = $entry.TrimEnd('\').ToLowerInvariant()
            if ($entry -and -not $seen.ContainsKey($key)) { $seen[$key] = $true; $entry }
        }
        $env:PATH = $merged -join ';'
    }

    function Add-ToPath([string]$Dir) {
        # Edit the registry value directly: [Environment]::SetEnvironmentVariable
        # would turn an expandable Path (with entries like %USERPROFILE%\bin)
        # into a plain string and break those entries.
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        try {
            $current = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
            $entries = $current -split ';' | Where-Object { $_ } | ForEach-Object { $_.TrimEnd('\') }
            if ($entries -notcontains $Dir.TrimEnd('\')) {
                $key.SetValue('Path', (($current.TrimEnd(';'), $Dir) -join ';').TrimStart(';'), 'ExpandString')
                # Setting and clearing a variable through .NET tells Windows the
                # environment changed, so new terminals pick up the new Path.
                [Environment]::SetEnvironmentVariable('CRABTUBE_INSTALL', '1', 'User')
                [Environment]::SetEnvironmentVariable('CRABTUBE_INSTALL', $null, 'User')
            }
        } finally {
            $key.Close()
        }
        if (($env:PATH -split ';') -notcontains $Dir) { $env:PATH = "$Dir;$env:PATH" }
    }

    # 1. Scoop. It may be installed but missing from this window's PATH, if the
    # window was opened before Scoop was installed.
    Update-SessionPath
    $scoopRoot = if ($env:SCOOP) { $env:SCOOP } else { Join-Path $env:USERPROFILE 'scoop' }
    $shims = Join-Path $scoopRoot 'shims'
    if (-not (Have 'scoop') -and (Test-Path (Join-Path $shims 'scoop.ps1'))) {
        $env:PATH = "$shims;$env:PATH"
    }
    if (-not (Have 'scoop')) {
        Step 'Installing Scoop (https://scoop.sh)'
        if ((Get-ExecutionPolicy) -in @('Restricted', 'AllSigned', 'Undefined')) {
            # Scoop's commands are PowerShell scripts, which this policy blocks.
            try {
                Set-ExecutionPolicy -ExecutionPolicy RemoteSigned -Scope CurrentUser -Force
            } catch {
                Write-Warning "Could not change the execution policy: $($_.Exception.Message)"
            }
        }
        $scoopInstaller = [scriptblock]::Create((Invoke-RestMethod -Uri 'https://get.scoop.sh'))
        $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
        $isAdmin = ([Security.Principal.WindowsPrincipal]$identity).IsInRole(
            [Security.Principal.WindowsBuiltInRole]::Administrator)
        if ($isAdmin) { & $scoopInstaller -RunAsAdmin } else { & $scoopInstaller }

        if (($env:PATH -split ';') -notcontains $shims) { $env:PATH = "$shims;$env:PATH" }
        if (-not (Have 'scoop')) { throw 'Scoop did not install. See the messages above.' }
    }

    # 2. Tools: install the missing ones, update the ones YouTube breaks.
    # yt-dlp needs deno, a JavaScript runtime, to get working YouTube links.
    $toUpdate = @('yt-dlp', 'deno', 'mpv' | Where-Object { Test-Path (Join-Path $scoopRoot "apps\$_\current") })
    $tools = @()
    foreach ($tool in 'fzf', 'yt-dlp', 'deno', 'ffmpeg') {
        if (-not (Have $tool)) { $tools += $tool }
    }
    if (-not (Have 'mpv')) {
        # mpv lives in Scoop's "extras" bucket, and adding a bucket needs git.
        if (-not (Have 'git')) {
            Step 'Installing git (Scoop needs it to add the extras bucket)'
            scoop install git
        }
        if (-not (scoop bucket list | Where-Object { $_.Name -eq 'extras' })) {
            Step 'Adding the Scoop extras bucket'
            scoop bucket add extras
        }
        $tools += 'extras/mpv'
    }
    if ($tools) {
        Step "Installing $($tools -join ', ')"
        scoop install @tools
        Update-SessionPath
    } else {
        Step 'fzf, yt-dlp, deno, ffmpeg and mpv are already installed'
    }
    # Scoop needs git to fetch the list of new versions.
    if ($toUpdate -and (Have 'git')) {
        Step "Updating $($toUpdate -join ', ')"
        try {
            scoop update
            scoop update @toUpdate
        } catch {
            Write-Warning "Could not update them: $($_.Exception.Message)"
        }
    }
    $stillMissing = @('fzf', 'yt-dlp', 'deno', 'ffmpeg', 'mpv') | Where-Object { -not (Have $_) }
    if ($stillMissing) {
        Write-Warning "Still missing: $($stillMissing -join ', '). Try: scoop install $($stillMissing -join ' ')"
    }

    # 3. CrabTube itself
    Step 'Downloading CrabTube'
    $tmp = Join-Path ([IO.Path]::GetTempPath()) "crabtube-install-$([guid]::NewGuid())"
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        $zip = Join-Path $tmp $Asset
        if ($env:CRABTUBE_ZIP -and (Test-Path $env:CRABTUBE_ZIP)) {
            Copy-Item $env:CRABTUBE_ZIP $zip
        } else {
            $url = if ($env:CRABTUBE_ZIP) { $env:CRABTUBE_ZIP } else {
                "https://github.com/$Repo/releases/latest/download/$Asset"
            }
            Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
        }
        Expand-Archive -Path $zip -DestinationPath $tmp -Force
        New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
        try {
            Copy-Item (Join-Path $tmp 'crabtube.exe') $InstallDir -Force
        } catch {
            throw "Could not replace crabtube.exe. If CrabTube is running, close it and run this again. ($($_.Exception.Message))"
        }
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }

    Add-ToPath $InstallDir

    # 4. A Start menu entry that opens CrabTube in a window of its own, with
    # Windows Terminal's focus mode hiding the title bar and tabs.
    $shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'CrabTube.lnk'
    if (Have 'wt') {
        try {
            $exe = Join-Path $InstallDir 'crabtube.exe'
            $link = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut)
            $link.TargetPath = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\wt.exe'
            if (-not (Test-Path $link.TargetPath)) { $link.TargetPath = (Get-Command 'wt').Source }
            $link.Arguments = "--window new --focus new-tab --title CrabTube `"$exe`""
            $link.WorkingDirectory = '%USERPROFILE%'
            $link.Description = 'YouTube and Twitch in the terminal'
            $link.IconLocation = "$exe,0"
            $link.Save()
        } catch {
            Write-Warning "Could not add CrabTube to the Start menu: $($_.Exception.Message)"
        }
    }

    $version = & (Join-Path $InstallDir 'crabtube.exe') --version
    Write-Host ''
    Write-Host "$version is installed in $InstallDir" -ForegroundColor Green
    Write-Host 'Run it by typing:  crabtube' -ForegroundColor Green
    if (Test-Path $shortcut) {
        Write-Host 'Or open CrabTube from the Start menu, for a window without the top bar.' -ForegroundColor Green
    }
    Write-Host '(In terminals that were already open, use a new tab or window first.)'
}
