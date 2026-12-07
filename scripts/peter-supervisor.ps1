<#
.SYNOPSIS
    Peter(agent-server) Windows Blue-Green 안전 재시작 슈퍼바이저.
.DESCRIPTION
    Windows에서는 실행 중인 agent-server.exe를 덮어쓸 수 없으므로,
    ~/.agent/bin/agent-server-{a|b}.exe 두 슬롯을 교대로 기동한다.
    - 종료 코드 42 (upgrade): cargo build -> 비활성 슬롯 복사 -> 새 슬롯 기동 -> /api/health 확인 (실패 시 이전 슬롯 자동 복구)
    - 종료 코드 43 (rollback): 이전 슬롯으로 즉시 복구 기동
    - 종료 코드 44 (restart): 빌드 없이 현재 슬롯 재기동
    - 종료 코드 0: 정상 종료
#>
param(
    [string]$EnvFile = "C:\projects\agent\.env",
    [ValidateSet("debug", "release")]
    [string]$BuildProfile = "debug",
    [int]$Port = 7878,
    [switch]$NoInitialBuild,
    [int]$HealthTimeoutSec = 25,
    [int]$MaxCycles = 0
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ServerDir = Join-Path $RepoRoot "server"
$AgentHome = Join-Path $env:USERPROFILE ".agent"
$BinDir = Join-Path $AgentHome "bin"
$SlotStatePath = Join-Path $BinDir "active-slot.json"
$LogDir = Join-Path $AgentHome "self-heal"
$SupervisorLog = Join-Path $LogDir "supervisor.log"

New-Item -ItemType Directory -Force -Path $BinDir, $LogDir | Out-Null

function Write-SupLog([string]$Message) {
    $line = "[{0}] [supervisor] {1}" -f (Get-Date -Format "yyyy-MM-dd HH:mm:ss"), $Message
    Write-Host $line
    for ($attempt = 0; $attempt -lt 5; $attempt++) {
        try {
            $fs = New-Object System.IO.FileStream($SupervisorLog, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, [System.IO.FileShare]::ReadWrite)
            try {
                $sw = New-Object System.IO.StreamWriter($fs, [System.Text.UTF8Encoding]::new($false))
                try {
                    $sw.WriteLine($line)
                } finally {
                    $sw.Dispose()
                }
            } finally {
                $fs.Dispose()
            }
            break
        } catch {
            Start-Sleep -Milliseconds 80
        }
    }
}

function Get-SlotExe([string]$Slot) {
    return (Join-Path $BinDir "agent-server-$Slot.exe")
}

function Get-OtherSlot([string]$Slot) {
    if ($Slot -eq "a") { return "b" } else { return "a" }
}

function Read-SlotState {
    if (Test-Path $SlotStatePath) {
        try {
            $parsed = Get-Content -Path $SlotStatePath -Raw | ConvertFrom-Json
            if ($parsed.active -in @("a", "b")) {
                return @{
                    active    = [string]$parsed.active
                    previous  = if ($parsed.previous -in @("a", "b")) { [string]$parsed.previous } else { Get-OtherSlot ([string]$parsed.active) }
                    commit    = [string]$parsed.commit
                    updatedAt = [string]$parsed.updatedAt
                }
            }
        } catch {
            Write-SupLog "active-slot.json parse error; resetting to slot a"
        }
    }
    return @{ active = "a"; previous = "b"; commit = ""; updatedAt = "" }
}

function Save-SlotState($State) {
    $State.updatedAt = (Get-Date -Format "o")
    $State | ConvertTo-Json | Set-Content -Path $SlotStatePath -Encoding UTF8
}

function Get-GitHead {
    try {
        return (& git -C $RepoRoot rev-parse --short HEAD 2>$null).Trim()
    } catch {
        return ""
    }
}

function Build-And-Stage([string]$TargetSlot) {
    Write-SupLog "Building agent-server (profile=$BuildProfile) for slot '$TargetSlot'..."
    $cargoArgs = @("build", "-p", "app")
    if ($BuildProfile -eq "release") {
        $cargoArgs += "--release"
    }
    Push-Location $ServerDir
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & cargo @cargoArgs
        if ($LASTEXITCODE -ne 0) {
            Write-SupLog "ERROR: cargo build failed with exit code $LASTEXITCODE"
            return $false
        }
    } finally {
        $ErrorActionPreference = $prevEap
        Pop-Location
    }
    $builtExe = Join-Path $ServerDir "target\$BuildProfile\agent-server.exe"
    if (-not (Test-Path $builtExe)) {
        Write-SupLog "ERROR: built binary not found at $builtExe"
        return $false
    }
    $destExe = Get-SlotExe $TargetSlot
    $copied = $false
    for ($copyTry = 0; $copyTry -lt 5; $copyTry++) {
        try {
            Copy-Item -Path $builtExe -Destination $destExe -Force -ErrorAction Stop
            $copied = $true
            break
        } catch {
            Start-Sleep -Milliseconds 500
        }
    }
    if (-not $copied) {
        Write-SupLog "ERROR: failed to stage $builtExe -> $destExe (file locked)"
        return $false
    }
    Write-SupLog "Staged $builtExe -> $destExe"
    return $true
}

function Wait-Health([System.Diagnostics.Process]$Proc, [int]$TimeoutSec) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    $uri = "http://127.0.0.1:$Port/api/health"
    while ((Get-Date) -lt $deadline) {
        if ($Proc.HasExited) {
            Write-SupLog "ERROR: agent-server exited early during startup (code=$($Proc.ExitCode))"
            return $false
        }
        try {
            $resp = Invoke-WebRequest -Uri $uri -UseBasicParsing -TimeoutSec 2 -ErrorAction Stop
            if ($resp.StatusCode -eq 200) {
                Start-Sleep -Milliseconds 300
                if (-not $Proc.HasExited) {
                    return $true
                }
            }
        } catch {
            # Not ready yet or auth-protected 401 still means listener is alive!
            $statusCode = $null
            if ($_.Exception.Response -and $_.Exception.Response.StatusCode) {
                $statusCode = [int]$_.Exception.Response.StatusCode
            }
            if ($statusCode -eq 200 -or $statusCode -eq 401) {
                Start-Sleep -Milliseconds 300
                if (-not $Proc.HasExited) {
                    return $true
                }
            }
        }
        Start-Sleep -Milliseconds 500
    }
    Write-SupLog "ERROR: health check timed out after ${TimeoutSec}s"
    return $false
}

$slotState = Read-SlotState
$activeExe = Get-SlotExe $slotState.active

if ((-not $NoInitialBuild) -or (-not (Test-Path $activeExe))) {
    $ok = Build-And-Stage $slotState.active
    if (-not $ok) {
        exit 1
    }
    $slotState.commit = Get-GitHead
    Save-SlotState $slotState
}

$justUpgraded = $false
$crashBackoffSec = 3
$cycles = 0

while ($true) {
    $cycles++
    if ($MaxCycles -gt 0 -and $cycles -gt $MaxCycles) {
        Write-SupLog "Reached MaxCycles=$MaxCycles; exiting supervisor cleanly."
        exit 0
    }

    $activeSlot = $slotState.active
    $activeExe = Get-SlotExe $activeSlot
    if (-not (Test-Path $activeExe)) {
        Write-SupLog "Active slot '$activeSlot' binary missing; attempting build..."
        if (-not (Build-And-Stage $activeSlot)) { exit 1 }
    }

    Write-SupLog "Starting agent-server slot='$activeSlot' exe='$activeExe' port=$Port"
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $activeExe
    $psi.WorkingDirectory = $RepoRoot
    $psi.UseShellExecute = $false
    $psi.EnvironmentVariables["AGENT_ENV_FILE"] = $EnvFile
    $psi.EnvironmentVariables["AGENT_PORT"] = [string]$Port
    $psi.EnvironmentVariables["AGENT_REPO_ROOT"] = $RepoRoot
    $psi.EnvironmentVariables["AGENT_SUPERVISED"] = "1"
    $psi.EnvironmentVariables["AGENT_ACTIVE_SLOT"] = $activeSlot

    $startedAt = Get-Date
    $proc = [System.Diagnostics.Process]::Start($psi)

    if (-not (Wait-Health $proc $HealthTimeoutSec)) {
        if (-not $proc.HasExited) {
            try { $proc.Kill() } catch {}
        }
        if ($justUpgraded) {
            $prevSlot = $slotState.previous
            $prevExe = Get-SlotExe $prevSlot
            if (Test-Path $prevExe) {
                Write-SupLog "AUTO-ROLLBACK: new slot '$activeSlot' failed health check; reverting to slot '$prevSlot'"
                $slotState.previous = $activeSlot
                $slotState.active = $prevSlot
                Save-SlotState $slotState
                $justUpgraded = $false
                continue
            }
        }
        Write-SupLog "Server failed health check; retrying in ${crashBackoffSec}s..."
        Start-Sleep -Seconds $crashBackoffSec
        $crashBackoffSec = [Math]::Min($crashBackoffSec * 2, 30)
        continue
    }

    Write-SupLog "Slot '$activeSlot' (PID $($proc.Id)) is healthy."
    $crashBackoffSec = 3
    $proc.WaitForExit()
    $code = $proc.ExitCode
    $uptimeSec = [int]((Get-Date) - $startedAt).TotalSeconds
    Write-SupLog "Slot '$activeSlot' exited with code=$code after ${uptimeSec}s."

    if ($code -eq 0) {
        Write-SupLog "Clean shutdown (code 0); supervisor exiting."
        exit 0
    } elseif ($code -eq 42) {
        # Blue-Green Upgrade: build into inactive slot and swap!
        $nextSlot = Get-OtherSlot $activeSlot
        if (Build-And-Stage $nextSlot) {
            $slotState.previous = $activeSlot
            $slotState.active = $nextSlot
            $slotState.commit = Get-GitHead
            Save-SlotState $slotState
            $justUpgraded = $true
            Write-SupLog "Switched active slot: '$activeSlot' -> '$nextSlot' (commit=$($slotState.commit))"
        } else {
            Write-SupLog "Upgrade build failed; keeping current slot '$activeSlot'"
            $justUpgraded = $false
        }
    } elseif ($code -eq 43) {
        # Blue-Green Rollback: switch back to previous slot!
        $prevSlot = $slotState.previous
        $prevExe = Get-SlotExe $prevSlot
        if (Test-Path $prevExe) {
            $slotState.previous = $activeSlot
            $slotState.active = $prevSlot
            Save-SlotState $slotState
            $justUpgraded = $false
            Write-SupLog "Rolled back active slot: '$activeSlot' -> '$prevSlot'"
        } else {
            Write-SupLog "Previous slot '$prevSlot' binary missing; rebuilding current code into '$activeSlot'"
            $null = Build-And-Stage $activeSlot
        }
    } elseif ($code -eq 44) {
        Write-SupLog "Simple restart requested (code 44); relaunching slot '$activeSlot'"
        $justUpgraded = $false
    } else {
        if ($justUpgraded -and $uptimeSec -lt 15) {
            $prevSlot = $slotState.previous
            if (Test-Path (Get-SlotExe $prevSlot)) {
                Write-SupLog "AUTO-ROLLBACK: slot '$activeSlot' crashed within ${uptimeSec}s after upgrade; reverting to '$prevSlot'"
                $slotState.previous = $activeSlot
                $slotState.active = $prevSlot
                Save-SlotState $slotState
                $justUpgraded = $false
                continue
            }
        }
        $justUpgraded = $false
        Write-SupLog "Unexpected exit (code=$code); restarting in ${crashBackoffSec}s..."
        Start-Sleep -Seconds $crashBackoffSec
        $crashBackoffSec = [Math]::Min($crashBackoffSec * 2, 30)
    }
}
