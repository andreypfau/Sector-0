[CmdletBinding()]
param(
    [string]$Username = 'Player',
    [ValidateRange(1, 65535)]
    [int]$Port = 25565,
    [string]$World = '',
    [string]$Connect = '',
    [switch]$Lan,
    [switch]$ServerOnly,
    [switch]$ClientOnly,
    [switch]$Rebuild
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot

if ($ServerOnly -and $ClientOnly) {
    throw 'Cannot combine -ServerOnly and -ClientOnly.'
}
if ($ServerOnly -and -not [string]::IsNullOrWhiteSpace($Connect)) {
    throw 'Cannot combine -ServerOnly and -Connect.'
}
if (-not (Test-Path -LiteralPath (Join-Path $root 'assets\vehicles') -PathType Container)) {
    throw "Missing Sector-0 assets directory under '$root'."
}

$needServer = (-not $ClientOnly) -and [string]::IsNullOrWhiteSpace($Connect)
$needClient = -not $ServerOnly

$portableServer = Join-Path $root 'sector0_server.exe'
$portableClient = Join-Path $root 'sector0_client.exe'
$usePortable = (-not $Rebuild) -and (Test-Path -LiteralPath $portableServer -PathType Leaf) -and (Test-Path -LiteralPath $portableClient -PathType Leaf)

if ($usePortable) {
    $serverExe = $portableServer
    $clientExe = $portableClient
} else {
    $serverExe = Join-Path $root 'target\release\sector0_server.exe'
    $clientExe = Join-Path $root 'target\release\sector0_client.exe'
}

$buildBins = @()
if ($needServer -and ($Rebuild -or -not (Test-Path -LiteralPath $serverExe -PathType Leaf))) {
    $buildBins += @('--bin', 'sector0_server')
}
if ($needClient -and ($Rebuild -or -not (Test-Path -LiteralPath $clientExe -PathType Leaf))) {
    $buildBins += @('--bin', 'sector0_client')
}

if ($buildBins.Count -gt 0) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw 'Rust (cargo) is not installed. Install it from https://rustup.rs and re-run Play.cmd.'
    }
    Write-Host "Building Sector-0 (release): $($buildBins -join ' ') ..."
    Push-Location -LiteralPath $root
    try {
        & cargo build --release @buildBins
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE."
        }
    } finally {
        Pop-Location
    }
    $serverExe = Join-Path $root 'target\release\sector0_server.exe'
    $clientExe = Join-Path $root 'target\release\sector0_client.exe'
}

function Resolve-McrsAssets {
    param([string]$RootDir)
    if ($env:MCRS_ASSETS -and (Test-Path -LiteralPath (Join-Path $env:MCRS_ASSETS 'mcrs') -PathType Container)) {
        return $env:MCRS_ASSETS
    }
    if (Test-Path -LiteralPath (Join-Path $RootDir 'assets\mcrs') -PathType Container) {
        return $null
    }
    $cargoHome = if ($env:CARGO_HOME) {
        $env:CARGO_HOME
    } elseif ($env:USERPROFILE) {
        Join-Path $env:USERPROFILE '.cargo'
    } else {
        $null
    }
    if (-not $cargoHome) {
        return $null
    }
    $checkouts = Join-Path $cargoHome 'git\checkouts'
    if (-not (Test-Path -LiteralPath $checkouts -PathType Container)) {
        return $null
    }
    $mcrsRepos = Get-ChildItem -LiteralPath $checkouts -Directory -Filter 'mcrs-*' -ErrorAction SilentlyContinue
    foreach ($repo in $mcrsRepos) {
        $pinned = Get-ChildItem -LiteralPath $repo.FullName -Directory -Filter '0a84dab*' -ErrorAction SilentlyContinue
        foreach ($rev in $pinned) {
            $candidate = Join-Path $rev.FullName 'assets'
            if (Test-Path -LiteralPath (Join-Path $candidate 'mcrs') -PathType Container) {
                return $candidate
            }
        }
    }
    foreach ($repo in $mcrsRepos) {
        $revs = Get-ChildItem -LiteralPath $repo.FullName -Directory -ErrorAction SilentlyContinue
        foreach ($rev in $revs) {
            $candidate = Join-Path $rev.FullName 'assets'
            if (Test-Path -LiteralPath (Join-Path $candidate 'mcrs') -PathType Container) {
                return $candidate
            }
        }
    }
    return $null
}

$logs = Join-Path $root 'logs'
New-Item -ItemType Directory -Path $logs -Force | Out-Null
$run = Get-Date -Format 'yyyyMMdd-HHmmss'

$mutex = [System.Threading.Mutex]::new($false, 'Local\Sector0PlayLauncher')
$acquired = $false
$serverProc = $null

$savedEnv = @{
    MCRS_ASSETS = $env:MCRS_ASSETS
    MCRS_PORT = $env:MCRS_PORT
    MCRS_DEFAULT_GAMEMODE = $env:MCRS_DEFAULT_GAMEMODE
    MCRS_WORLD = $env:MCRS_WORLD
    MCRS_LAN_ANNOUNCE = $env:MCRS_LAN_ANNOUNCE
    SECTOR0_QA_LOCAL = $env:SECTOR0_QA_LOCAL
    MCRS_SCREENSHOT_DIR = $env:MCRS_SCREENSHOT_DIR
}

try {
    try {
        $acquired = $mutex.WaitOne(0)
    } catch [System.Threading.AbandonedMutexException] {
        $acquired = $true
    }
    if (-not $acquired) {
        throw 'Another Sector-0 launcher instance is already starting.'
    }

    $mcrsAssets = Resolve-McrsAssets -RootDir $root
    if ($mcrsAssets) {
        $env:MCRS_ASSETS = $mcrsAssets
    }

    if ($needServer) {
        $existingListener = Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue
        if ($existingListener) {
            throw "Port $Port is already in use."
        }

        $env:MCRS_PORT = "$Port"
        if (-not $env:MCRS_DEFAULT_GAMEMODE) {
            $env:MCRS_DEFAULT_GAMEMODE = 'creative'
        }
        if (-not [string]::IsNullOrWhiteSpace($World)) {
            $env:MCRS_WORLD = $World
        } elseif (-not $env:MCRS_WORLD -and -not (Test-Path -LiteralPath (Join-Path $root 'worlds\novodonbass') -PathType Container) -and (Test-Path -LiteralPath (Join-Path $root 'worlds\upex_rp2\level.dat') -PathType Leaf)) {
            $env:MCRS_WORLD = 'worlds/upex_rp2'
        }

        if ($Lan) {
            $env:MCRS_LAN_ANNOUNCE = 'true'
            $env:SECTOR0_QA_LOCAL = $null
        } else {
            $env:SECTOR0_QA_LOCAL = 'climate'
            $env:MCRS_LAN_ANNOUNCE = 'false'
        }

        $serverOut = Join-Path $logs "server-$run.out"
        $serverErr = Join-Path $logs "server-$run.log"
        Write-Host "Starting Sector-0 server on port $Port ..."
        $serverProc = Start-Process -FilePath $serverExe -WorkingDirectory $root -WindowStyle Hidden -PassThru -RedirectStandardOutput $serverOut -RedirectStandardError $serverErr
        $serverProc.Id | Set-Content -LiteralPath (Join-Path $logs 'server.pid')

        $deadline = (Get-Date).AddSeconds(45)
        $listen = $null
        do {
            if ($serverProc.HasExited) {
                if (Test-Path -LiteralPath $serverErr) {
                    Write-Host '--- Last server log lines ---'
                    Get-Content -LiteralPath $serverErr -Tail 30
                }
                throw "Server exited unexpectedly (code $($serverProc.ExitCode)). See $serverErr"
            }
            $listen = Get-NetTCPConnection -OwningProcess $serverProc.Id -LocalPort $Port -State Listen -ErrorAction SilentlyContinue
            if ($listen) {
                break
            }
            Start-Sleep -Milliseconds 500
        } while ((Get-Date) -lt $deadline)

        if (-not $listen) {
            throw "Timed out waiting for server to listen on port $Port. See $serverErr"
        }

        $bindAddr = ($listen | Select-Object -First 1).LocalAddress
        Write-Host "Server ready: PID $($serverProc.Id) on ${bindAddr}:$Port (logs: $serverErr)"

        if ($ServerOnly) {
            $serverProc = $null
            return
        }
    }

    if ($needClient) {
        $env:MCRS_SCREENSHOT_DIR = Join-Path $root 'screenshots'
        $optionsFile = Join-Path $root 'options.json'
        $clientArgs = @('--username', ('"' + $Username + '"'), '--options-file', ('"' + $optionsFile + '"'))
        if (-not [string]::IsNullOrWhiteSpace($Connect)) {
            $clientArgs += @('--server', $Connect)
        } elseif ($needServer) {
            $clientArgs += @('--server', "127.0.0.1:$Port")
        }

        $clientOut = Join-Path $logs "client-$run.out"
        $clientErr = Join-Path $logs "client-$run.log"
        Write-Host "Launching Sector-0 client ($Username) ..."
        $clientProc = Start-Process -FilePath $clientExe -WorkingDirectory $root -WindowStyle Normal -PassThru -ArgumentList $clientArgs -RedirectStandardOutput $clientOut -RedirectStandardError $clientErr
        $clientProc.Id | Set-Content -LiteralPath (Join-Path $logs 'client.pid')

        Wait-Process -Id $clientProc.Id
    }
} finally {
    if ($serverProc -and -not $serverProc.HasExited) {
        Write-Host "Stopping local server (PID $($serverProc.Id)) ..."
        Stop-Process -Id $serverProc.Id -ErrorAction SilentlyContinue
    }
    foreach ($key in $savedEnv.Keys) {
        [Environment]::SetEnvironmentVariable($key, $savedEnv[$key], 'Process')
    }
    if ($acquired) {
        $mutex.ReleaseMutex()
    }
    $mutex.Dispose()
}
