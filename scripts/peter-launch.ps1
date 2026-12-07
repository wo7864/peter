<#
.SYNOPSIS
    시작 메뉴 "Peter" 바로가기가 부르는 실행기.
.DESCRIPTION
    서버가 꺼져 있으면 슈퍼바이저를 숨김 창으로 띄우고, 데스크톱 앱을 연다.
    앱이 이미 켜져 있으면 single-instance 플러그인이 기존 창을 앞으로 가져온다.
    -Install: 데스크톱 앱 위치를 확인하고 시작 메뉴 바로가기를 만든다.
#>
param(
    [int]$Port = 7878,
    [switch]$Install
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$AppExe = Join-Path $RepoRoot "tauri\target\release\peter-desktop.exe"

function Show-Error([string]$Message) {
    Add-Type -AssemblyName System.Windows.Forms
    [void][System.Windows.Forms.MessageBox]::Show($Message, "Peter")
}

function Test-Server {
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        $client.Connect("127.0.0.1", $Port)
        return $true
    } catch {
        return $false
    } finally {
        $client.Dispose()
    }
}

if (-not (Test-Path $AppExe)) {
    Show-Error "데스크톱 앱이 없습니다. 저장소에서 먼저 빌드하세요:`nweb\node_modules\.bin\tauri.cmd build --no-bundle"
    exit 1
}

if ($Install) {
    $lnk = Join-Path ([Environment]::GetFolderPath("Programs")) "Peter.lnk"
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
    $shortcut.TargetPath = Join-Path $env:SystemRoot "System32\conhost.exe"
    $shortcut.Arguments = "--headless powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    $shortcut.WorkingDirectory = $RepoRoot
    $shortcut.IconLocation = (Join-Path $RepoRoot "tauri\icons\icon.ico") + ",0"
    $shortcut.Description = "Peter"
    $shortcut.Save()
    Write-Host "Created $lnk"
    exit 0
}

if (-not (Test-Server)) {
    $running = Get-CimInstance Win32_Process -Filter "Name='powershell.exe' OR Name='pwsh.exe'" |
        Where-Object { $_.CommandLine -match "peter-supervisor\.ps1" }
    if (-not $running) {
        $supervisor = Join-Path $PSScriptRoot "peter-supervisor.ps1"
        Start-Process -FilePath "conhost.exe" -WorkingDirectory $RepoRoot -ArgumentList `
            "--headless powershell.exe -NoProfile -ExecutionPolicy Bypass -File `"$supervisor`" -Port $Port -NoInitialBuild"
    }
    # 앱이 서버보다 먼저 뜨면 자체 내장 서버를 띄워 포트가 겹치므로 기다린다.
    $deadline = (Get-Date).AddSeconds(90)
    while (-not (Test-Server)) {
        if ((Get-Date) -gt $deadline) {
            Show-Error "Peter 서버가 켜지지 않았습니다. 로그: $env:USERPROFILE\.agent\self-heal\supervisor.log"
            exit 1
        }
        Start-Sleep -Milliseconds 500
    }
}

Start-Process -FilePath $AppExe -WorkingDirectory $RepoRoot
