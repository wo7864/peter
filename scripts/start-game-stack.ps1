<#
.SYNOPSIS
    인플레이션 RPG 자동 플레이 스택(Android 에뮬레이터 + Peter Supervisor + 웹 UI 5173)을
    안전하게 점검하고 꺼져 있는 구성요소만 기동한다.

.DESCRIPTION
    PC 절전/재부팅 후 원클릭 복구용 스크립트.
    - 다른 워크트리의 agent-server.exe 프로세스는 건드리지 않는다.
    - 에뮬레이터는 반드시 -no-snapshot-load 옵션으로 부팅한다.
    - Windows PowerShell 5.1 호환.
#>
[CmdletBinding()]
param(
    [string]$AvdName = "PersonalAI_Android",
    [int]$ServerPort = 7878,
    [int]$WebPort = 5173,
    [switch]$Release,
    [switch]$NoInitialBuild,
    [switch]$SkipWeb
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$Adb = Join-Path $env:LOCALAPPDATA "Android\Sdk\platform-tools\adb.exe"
$Emulator = Join-Path $env:LOCALAPPDATA "Android\Sdk\emulator\emulator.exe"

function Test-HttpAlive {
    param([string]$Url)
    try {
        $resp = Invoke-WebRequest -Uri $Url -TimeoutSec 2 -UseBasicParsing -ErrorAction Stop
        return ($resp.StatusCode -ge 200 -and $resp.StatusCode -lt 500)
    } catch {
        $status = $null
        if ($_.Exception.Response) {
            $status = [int]$_.Exception.Response.StatusCode
        }
        return ($status -eq 401 -or $status -eq 200)
    }
}

function Get-OnlineAndroidDevice {
    if (-not (Test-Path $Adb)) { return $null }
    $lines = & $Adb devices 2>$null
    foreach ($line in $lines) {
        if ($line -match '^(\S+)\s+device\s*$') {
            return $matches[1]
        }
    }
    return $null
}

Write-Host "=== Peter Game Stack Check ($RepoRoot) ===" -ForegroundColor Cyan

# 1. Android Emulator
$device = Get-OnlineAndroidDevice
if ($device) {
    Write-Host "[OK] Android device already online: $device" -ForegroundColor Green
} else {
    if (-not (Test-Path $Emulator)) {
        Write-Warning "[WARN] emulator.exe not found at $Emulator"
    } else {
        Write-Host "[START] Launching emulator '$AvdName' (-no-snapshot-load)..." -ForegroundColor Yellow
        Start-Process -FilePath $Emulator -ArgumentList @("-avd", $AvdName, "-no-snapshot-load") -WindowStyle Normal
        $deadline = (Get-Date).AddSeconds(90)
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Seconds 3
            $device = Get-OnlineAndroidDevice
            if ($device) {
                $boot = (& $Adb -s $device shell getprop sys.boot_completed 2>$null).Trim()
                if ($boot -eq "1") {
                    Write-Host "[OK] Android emulator booted: $device" -ForegroundColor Green
                    break
                }
            }
        }
        if (-not $device) {
            Write-Warning "[WARN] Emulator did not finish booting within 90s; continuing."
        }
    }
}

# 2. Peter Supervisor (7878)
$healthUrl = "http://127.0.0.1:$ServerPort/api/health"
if (Test-HttpAlive $healthUrl) {
    Write-Host "[OK] Peter server already responding on :$ServerPort" -ForegroundColor Green
} else {
    $supScript = Join-Path $PSScriptRoot "peter-supervisor.ps1"
    $supArgs = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $supScript, "-Port", "$ServerPort")
    if ($Release) { $supArgs += @("-BuildProfile", "release") }
    if ($NoInitialBuild) { $supArgs += "-NoInitialBuild" }
    Write-Host "[START] Launching Peter Supervisor on :$ServerPort..." -ForegroundColor Yellow
    Start-Process -FilePath "powershell.exe" -ArgumentList $supArgs -WorkingDirectory $RepoRoot -WindowStyle Normal
    $deadline = (Get-Date).AddSeconds(120)
    $ready = $false
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Seconds 2
        if (Test-HttpAlive $healthUrl) {
            $ready = $true
            break
        }
    }
    if ($ready) {
        Write-Host "[OK] Peter server healthy on :$ServerPort" -ForegroundColor Green
    } else {
        Write-Warning "[WARN] Peter server not healthy yet on :$ServerPort (may still be building)."
    }
}

# 3. Web UI (5173)
if (-not $SkipWeb) {
    $webUrl = "http://127.0.0.1:$WebPort"
    if (Test-HttpAlive $webUrl) {
        Write-Host "[OK] Web UI already responding on :$WebPort" -ForegroundColor Green
    } else {
        $webDir = Join-Path $RepoRoot "web"
        Write-Host "[START] Launching Web UI (npm run dev) on :$WebPort..." -ForegroundColor Yellow
        Start-Process -FilePath "cmd.exe" -ArgumentList @("/c", "npm run dev -- --port $WebPort") -WorkingDirectory $webDir -WindowStyle Normal
        $deadline = (Get-Date).AddSeconds(30)
        $webReady = $false
        while ((Get-Date) -lt $deadline) {
            Start-Sleep -Seconds 2
            if (Test-HttpAlive $webUrl) {
                $webReady = $true
                break
            }
        }
        if ($webReady) {
            Write-Host "[OK] Web UI ready: http://localhost:$WebPort/#games" -ForegroundColor Green
        } else {
            Write-Warning "[WARN] Web UI did not respond within 30s."
        }
    }
}

Write-Host "=== Stack Check Complete ===" -ForegroundColor Cyan
