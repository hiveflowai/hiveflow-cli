# ── Hiveflow CLI — one-line installer (Windows) ───────────────
#   irm https://hiveflow.ai/install.ps1 | iex
#
# Installs the native hiveflow.exe from the GitHub releases:
#   1. detects the architecture (x64 / ARM64)
#   2. downloads hiveflow-<target>.zip + SHA256SUMS and verifies the sha256
#   3. extracts hiveflow.exe to %LOCALAPPDATA%\hiveflow\bin, creates hive.exe,
#      hf.exe and flow.exe next to it and adds that folder to the user PATH
# A checksum mismatch stops without touching anything.
#
# Overrides (environment variables):
#   HIVEFLOW_VERSION=x.y.z       a specific release instead of the latest
#   HIVEFLOW_INSTALL_DIR=<dir>   where the binary goes (default %LOCALAPPDATA%\hiveflow\bin)
#   HIVEFLOW_RELEASES_BASE=<url> releases base (default https://github.com/hiveflowai/hiveflow-cli/releases)
#
# Compatible with Windows PowerShell 5.1 and PowerShell 7+.

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest is very slow with the progress bar on 5.1

function Write-Step([string]$msg) { Write-Host "  $msg" }
function Write-Warn([string]$msg) { Write-Host "  ! $msg" -ForegroundColor Yellow }
function Stop-Install([string]$msg) {
    Write-Host "  x $msg" -ForegroundColor Red
    # `irm | iex` runs in the caller's session: throw instead of exit so the window stays open.
    throw "hiveflow install failed: $msg"
}

function Get-HiveflowTarget {
    # PROCESSOR_ARCHITEW6432 is set when a 32-bit PowerShell runs on a 64-bit OS.
    $arch = $env:PROCESSOR_ARCHITEW6432
    if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
    try {
        # .NET 4.7.1+ / PowerShell 7: the real OS architecture (x64 PowerShell under ARM64 emulation reports Arm64 here)
        $os = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        if ($os) { $arch = $os }
    } catch { }
    switch -Regex ($arch) {
        '^(ARM64|Arm64)$' { return 'aarch64-pc-windows-msvc' }
        '^(AMD64|X64|x64)$' { return 'x86_64-pc-windows-msvc' }
        default { return $null }
    }
}

function Install-Hiveflow {
    # TLS 1.2 for github.com on older Windows PowerShell 5.1 setups
    try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }

    $base = $env:HIVEFLOW_RELEASES_BASE
    if (-not $base) { $base = 'https://github.com/hiveflowai/hiveflow-cli/releases' }
    $base = $base.TrimEnd('/')
    $version = $env:HIVEFLOW_VERSION
    if ($version) { $version = $version.TrimStart('v') }
    $binDir = $env:HIVEFLOW_INSTALL_DIR
    if (-not $binDir) { $binDir = Join-Path $env:LOCALAPPDATA 'hiveflow\bin' }

    Write-Host ''
    Write-Step 'Installing Hiveflow CLI...'
    Write-Host ''

    $target = Get-HiveflowTarget
    if (-not $target) {
        Stop-Install "There is no Windows binary for this architecture ($env:PROCESSOR_ARCHITECTURE). Use WSL and run: curl -fsSL https://hiveflow.ai/install.sh | sh"
    }
    $asset = "hiveflow-$target.zip"
    if ($version) { $url = "$base/download/v$version" } else { $url = "$base/latest/download" }

    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("hiveflow-install-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp -Force | Out-Null
    try {
        $label = $asset
        if ($version) { $label = "$asset (v$version)" }
        Write-Step "Downloading $label..."
        $zip = Join-Path $tmp $asset
        $sums = Join-Path $tmp 'SHA256SUMS'
        try {
            Invoke-WebRequest -UseBasicParsing -Uri "$url/$asset" -OutFile $zip
            Invoke-WebRequest -UseBasicParsing -Uri "$url/SHA256SUMS" -OutFile $sums
        } catch {
            Stop-Install "Download failed from $url ($($_.Exception.Message))"
        }

        $expected = $null
        foreach ($line in Get-Content -LiteralPath $sums) {
            $parts = $line.Trim() -split '\s+'
            if ($parts.Count -ge 2 -and $parts[1].TrimStart('*') -eq $asset) { $expected = $parts[0].ToLowerInvariant(); break }
        }
        if (-not $expected) { Stop-Install "SHA256SUMS has no entry for $asset" }
        $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
        if ($actual -ne $expected) {
            Stop-Install "Checksum mismatch for $asset (expected $expected, got $actual). Nothing was installed."
        }
        Write-Step 'Checksum OK'

        $x = Join-Path $tmp 'x'
        Expand-Archive -LiteralPath $zip -DestinationPath $x -Force
        $exe = Get-ChildItem -LiteralPath $x -Recurse -Filter 'hiveflow.exe' | Select-Object -First 1
        if (-not $exe) { Stop-Install "$asset does not contain hiveflow.exe" }
        $got = (& $exe.FullName --version 2>$null | Out-String).Trim()
        if ($got -notmatch '^hiveflow ') { Stop-Install "The downloaded hiveflow.exe does not run on this machine ($got)" }

        New-Item -ItemType Directory -Path $binDir -Force | Out-Null
        $dest = Join-Path $binDir 'hiveflow.exe'
        # A running hiveflow.exe cannot be overwritten but can be renamed (the CLI deletes *.old on its next start).
        $names = @('hiveflow', 'hive', 'hf', 'flow')
        foreach ($n in $names) {
            $p = Join-Path $binDir "$n.exe"
            if (Test-Path -LiteralPath $p) {
                $old = "$p.old"
                Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
                try { Remove-Item -LiteralPath $p -Force } catch { Move-Item -LiteralPath $p -Destination $old -Force }
            }
        }
        Copy-Item -LiteralPath $exe.FullName -Destination $dest -Force
        foreach ($n in @('hive', 'hf', 'flow')) {
            Copy-Item -LiteralPath $dest -Destination (Join-Path $binDir "$n.exe") -Force
        }

        # User PATH (registry value, not the expanded process PATH)
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $entries = @()
        if ($userPath) { $entries = $userPath -split ';' | Where-Object { $_ } }
        $already = $entries | Where-Object { $_.TrimEnd('\') -ieq $binDir.TrimEnd('\') }
        if (-not $already) {
            $newPath = (@($entries) + $binDir) -join ';'
            [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
            Write-Step "Added $binDir to your user PATH (open a new terminal to use it)."
        }
        if (-not (($env:Path -split ';') | Where-Object { $_.TrimEnd('\') -ieq $binDir.TrimEnd('\') })) {
            $env:Path = "$env:Path;$binDir"
        }

        $installed = (& $dest --version 2>$null | Out-String).Trim()
        Write-Host ''
        Write-Step "OK  $installed installed in $dest"
        Write-Step '    shortcuts: hive, hf, flow'
        Write-Host ''
        Write-Step 'Run:  hiveflow'
        Write-Host ''
    } finally {
        Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Install-Hiveflow
