$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Runtime.WindowsRuntime
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
public static class LedgerWin {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc c, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, EnumProc c, IntPtr l);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f);
  [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
  [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUT i);
  [DllImport("kernel32.dll")] static extern uint GetTickCount();
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] struct LASTINPUT { public uint cb; public uint t; }
  static string Cls(IntPtr h) { var c = new StringBuilder(256); GetClassName(h, c, 256); return c.ToString(); }
  public static IntPtr Find(string title) {
    IntPtr found = IntPtr.Zero;
    EnumWindows(delegate (IntPtr h, IntPtr l) {
      if (!IsWindowVisible(h) || Cls(h) != "EVA_Window_Dblclk") return true;
      var t = new StringBuilder(256); GetWindowText(h, t, 256);
      if (t.ToString().Contains(title)) { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  /// 사용자가 키보드·마우스를 마지막으로 만진 뒤 지난 시간(ms).
  public static long IdleMs() {
    var i = new LASTINPUT(); i.cb = 8;
    if (!GetLastInputInfo(ref i)) return 0;
    return (long)(uint)(GetTickCount() - i.t);
  }
  public static bool Visible(IntPtr h) { return IsWindowVisible(h); }
  /// 카카오톡 메인 창(보이지 않거나 최소화돼 있어도 찾는다).
  public static IntPtr FindMain() {
    IntPtr found = IntPtr.Zero;
    EnumWindows(delegate (IntPtr h, IntPtr l) {
      if (Cls(h) != "EVA_Window_Dblclk") return true;
      var t = new StringBuilder(256); GetWindowText(h, t, 256);
      if (t.ToString() == "카카오톡") { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  public static IntPtr ChildByTitle(IntPtr top, string prefix) {
    IntPtr found = IntPtr.Zero;
    EnumChildWindows(top, delegate (IntPtr h, IntPtr l) {
      var t = new StringBuilder(256); GetWindowText(h, t, 256);
      if (t.ToString().StartsWith(prefix)) { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  /// 활성화하지 않고 창을 원래 크기로 보인다(최소화돼 있어도). 다른 창 위로 올라오지 않게 맨 뒤로 보낸다.
  public static void ShowQuiet(IntPtr h) {
    ShowWindow(h, 4);                                            // SW_SHOWNOACTIVATE
    SetWindowPos(h, (IntPtr)1, 0, 0, 0, 0, 0x0013);              // HWND_BOTTOM, NOSIZE|NOMOVE|NOACTIVATE
  }
  public static void MinimizeQuiet(IntPtr h) { ShowWindow(h, 7); }   // SW_SHOWMINNOACTIVE
  public static void HideQuiet(IntPtr h) { ShowWindow(h, 0); }       // SW_HIDE
  /// 목록 컨트롤에 마우스 메시지만 보내 (x,y)(컨트롤 안 좌표)를 더블클릭한다. 실제 커서는 움직이지 않는다.
  public static void DoubleClick(IntPtr list, int x, int y) {
    IntPtr lp = (IntPtr)(((y & 0xFFFF) << 16) | (x & 0xFFFF));
    PostMessage(list, 0x0200, IntPtr.Zero, lp);
    System.Threading.Thread.Sleep(60);
    PostMessage(list, 0x0201, (IntPtr)1, lp); PostMessage(list, 0x0202, IntPtr.Zero, lp);
    System.Threading.Thread.Sleep(40);
    PostMessage(list, 0x0203, (IntPtr)1, lp); PostMessage(list, 0x0202, IntPtr.Zero, lp);
  }
  /// 메시지 목록 컨트롤(스크롤하는 곳).
  public static IntPtr MessageList(IntPtr top) {
    IntPtr found = IntPtr.Zero;
    EnumChildWindows(top, delegate (IntPtr h, IntPtr l) {
      if (Cls(h) == "EVA_VH_ListControl_Dblclk") { found = h; return false; }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  /// 포커스·마우스 이동 없이 목록 컨트롤에 휠 메시지만 보낸다. 양수면 위로.
  public static void Wheel(IntPtr list, int notches) {
    RECT r; GetWindowRect(list, out r);
    int x = (r.L + r.R) / 2, y = (r.T + r.B) / 2;
    IntPtr wp = (IntPtr)((notches > 0 ? 120 : -120) << 16);
    IntPtr lp = (IntPtr)(((y & 0xFFFF) << 16) | (x & 0xFFFF));
    for (int i = 0; i < Math.Abs(notches); i++) { PostMessage(list, 0x020A, wp, lp); System.Threading.Thread.Sleep(40); }
  }
  /// 창을 PrintWindow로 찍어 `area`(없으면 전체)만 자르고 `scale`배로 키운다.
  public static Bitmap Shot(IntPtr top, IntPtr area, int scale) {
    RECT w; GetWindowRect(top, out w);
    int ww = w.R - w.L, wh = w.B - w.T;
    using (var full = new Bitmap(ww, wh)) {
      using (var g = Graphics.FromImage(full)) { IntPtr dc = g.GetHdc(); PrintWindow(top, dc, 2); g.ReleaseHdc(dc); }
      Rectangle crop = new Rectangle(0, 0, ww, wh);
      if (area != IntPtr.Zero) {
        RECT a; GetWindowRect(area, out a);
        crop = Rectangle.Intersect(crop, new Rectangle(a.L - w.L, a.T - w.T, a.R - a.L, a.B - a.T));
      }
      var big = new Bitmap(crop.Width * scale, crop.Height * scale);
      using (var g2 = Graphics.FromImage(big)) {
        g2.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.HighQualityBicubic;
        g2.DrawImage(full, new Rectangle(0, 0, big.Width, big.Height), crop, GraphicsUnit.Pixel);
      }
      return big;
    }
  }
  public static string Sig(Bitmap b) {
    using (var ms = new System.IO.MemoryStream()) {
      b.Save(ms, System.Drawing.Imaging.ImageFormat.Bmp);
      return BitConverter.ToString(MD5.Create().ComputeHash(ms.ToArray()));
    }
  }
}
"@
function Await($op, [Type]$type) {
  $m = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
  $t = $m.MakeGenericMethod($type).Invoke($null, @($op)); $t.Wait() | Out-Null; $t.Result
}
function Done($o) { $o | ConvertTo-Json -Compress -Depth 5; exit 0 }

[void][Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
[void][Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType = WindowsRuntime]
[void][Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
[void][Windows.Globalization.Language, Windows.Globalization, ContentType = WindowsRuntime]
$engine = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage([Windows.Globalization.Language]::new('ko'))
if ($null -eq $engine) { Done @{ status = 'error'; message = 'Korean OCR is not installed' } }

function Read-Bitmap($bitmap) {
  $path = Join-Path $env:TEMP ("ledger-" + [guid]::NewGuid().ToString('N') + ".png")
  try {
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($path)) ([Windows.Storage.StorageFile])
    $stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
    $dec = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
    $bmp = Await ($dec.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
    $res = Await ($engine.RecognizeAsync($bmp)) ([Windows.Media.Ocr.OcrResult])
    $stream.Dispose()
    return @($res.Lines | ForEach-Object { $_.Text })
  } finally {
    Remove-Item $path -ErrorAction SilentlyContinue
  }
}


# 화면을 OCR해 줄마다 글자와 위치(비트맵 픽셀)를 돌려준다.
function Read-Lines($bitmap) {
  $path = Join-Path $env:TEMP ("ledger-" + [guid]::NewGuid().ToString('N') + ".png")
  try {
    $bitmap.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($path)) ([Windows.Storage.StorageFile])
    $stream = Await ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
    $dec = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
    $bmp = Await ($dec.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
    $res = Await ($engine.RecognizeAsync($bmp)) ([Windows.Media.Ocr.OcrResult])
    $stream.Dispose()
    foreach ($l in $res.Lines) {
      $w = @($l.Words)
      if ($w.Count -eq 0) { continue }
      $r = $w[0].BoundingRect
      [pscustomobject]@{ Text = $l.Text; X = [double]$r.X; Y = [double]$r.Y; H = [double]$r.Height }
    }
  } finally {
    Remove-Item $path -ErrorAction SilentlyContinue
  }
}

# 카카오톡 메인 창의 채팅 목록에서 방을 찾아 더블클릭 메시지로 연다. 마우스·포커스는 건드리지 않는다.
# 열었으면 $true. 못 열면 사유를 $script:openNote에 남기고 $false.
$script:openNote = ''
function Open-Chat($title) {
  $main = [LedgerWin]::FindMain()
  if ($main -eq [IntPtr]::Zero) { $script:openNote = 'KakaoTalk main window not found'; return $false }
  $hidden = (-not [LedgerWin]::Visible($main))
  $mini = [LedgerWin]::IsIconic($main)
  if ($hidden -or $mini) { [LedgerWin]::ShowQuiet($main); Start-Sleep -Milliseconds 500 }
  $scale = 2
  try {
    $list = [LedgerWin]::ChildByTitle($main, 'ChatRoomListCtrl')
    if ($list -eq [IntPtr]::Zero -or -not [LedgerWin]::Visible($list)) { $script:openNote = 'chat list tab is not shown'; return $false }
    $needle = ($title -replace '\s', '')
    [LedgerWin]::Wheel($list, 60)                     # 맨 위로
    Start-Sleep -Milliseconds 500
    $clicked = $false
    for ($i = 0; $i -lt 25 -and -not $clicked; $i++) {
      if ($i -gt 0) { [LedgerWin]::Wheel($list, -3); Start-Sleep -Milliseconds 450 }
      $bitmap = [LedgerWin]::Shot($main, $list, $scale)
      try { $lines = @(Read-Lines $bitmap) } finally { $bitmap.Dispose() }
      # 방 이름은 목록 왼쪽 열(프로필 사진 오른쪽)에 있다. 미리보기 글이 아니라 이름 줄만 본다.
      $hit = $lines | Where-Object { $_.X -lt 240 -and (($_.Text -replace '\s', '') -eq $needle) } | Select-Object -First 1
      if ($hit) {
        $x = [int](($hit.X + 40) / $scale)
        $y = [int](($hit.Y + $hit.H / 2) / $scale)
        [LedgerWin]::DoubleClick($list, $x, $y)
        $clicked = $true
      }
    }
    if (-not $clicked) { $script:openNote = 'chat room is not in the list'; return $false }
    $opened = $false
    for ($k = 0; $k -lt 30; $k++) {
      Start-Sleep -Milliseconds 200
      if ([LedgerWin]::Find($title) -ne [IntPtr]::Zero) { $opened = $true; break }
    }
    if (-not $opened) { $script:openNote = 'the chat window did not open'; return $false }
    return $true
  } finally {
    if ($list -ne [IntPtr]::Zero) { [LedgerWin]::Wheel($list, 60) }   # 목록을 맨 위로 되돌려 놓는다
    if ($hidden) { [LedgerWin]::HideQuiet($main) } elseif ($mini) { [LedgerWin]::MinimizeQuiet($main) }
  }
}

$top = [LedgerWin]::Find($env:LEDGER_TITLE)
# 방 열기는 사용자가 가계부 화면의 "열기"를 눌렀을 때만(LEDGER_OPEN_NOW=1) 한다. 수집기·정산은 절대 열지 않는다.
# 카카오톡이 새 채팅창을 스스로 활성화하므로 포커스가 카카오톡으로 넘어간다.
if ($env:LEDGER_OPEN_NOW -eq '1') {
  if ($top -ne [IntPtr]::Zero) { if ([LedgerWin]::IsIconic($top)) { [LedgerWin]::ShowQuiet($top) }; Done @{ status = 'opened' } }
  if (Open-Chat $env:LEDGER_TITLE) { Done @{ status = 'opened' } }
  Done @{ status = 'not_found'; message = $script:openNote }
}
if ($top -eq [IntPtr]::Zero) { Done @{ status = 'not_found' } }
# 최소화돼 있으면 활성화 없이 되살려 맨 뒤에 둔다(PrintWindow는 가려져도 찍힌다).
if ([LedgerWin]::IsIconic($top)) {
  [LedgerWin]::ShowQuiet($top); Start-Sleep -Milliseconds 400
  if ([LedgerWin]::IsIconic($top)) { Done @{ status = 'minimized' } }
}
$r = New-Object LedgerWin+RECT
[void][LedgerWin]::GetWindowRect($top, [ref]$r)
if (($r.R - $r.L) -lt 50 -or ($r.B - $r.T) -lt 50) { Done @{ status = 'minimized' } }
$list = [LedgerWin]::MessageList($top)
$pages = 1
if ($env:LEDGER_PAGES) { $pages = [Math]::Max(1, [int]$env:LEDGER_PAGES) }
# 한 번에 올리는 칸 수. 화면이 겹치게 넉넉히 작게 잡는다(겹친 알림은 저장할 때 중복 제거).
$step = 3

$out = New-Object System.Collections.ArrayList
$scrolled = 0
try {
  $previous = ''
  for ($i = 0; $i -lt $pages; $i++) {
    if ($i -gt 0) {
      [LedgerWin]::Wheel($list, $step)
      Start-Sleep -Milliseconds 350
      $scrolled += $step
    }
    $bitmap = [LedgerWin]::Shot($top, $list, 3)
    $sig = [LedgerWin]::Sig($bitmap)
    # 화면이 안 바뀌면 맨 위이거나, 이전 대화를 불러오는 중이다. 몇 번 더 기다려 본다.
    $waits = 0
    while ($sig -eq $previous -and $waits -lt 3) {
      $bitmap.Dispose()
      Start-Sleep -Milliseconds 900
      [LedgerWin]::Wheel($list, $step)
      Start-Sleep -Milliseconds 500
      $bitmap = [LedgerWin]::Shot($top, $list, 3)
      $sig = [LedgerWin]::Sig($bitmap)
      $waits++
    }
    if ($sig -eq $previous) { $bitmap.Dispose(); break }   # 맨 위에 닿았다
    $previous = $sig
    [void]$out.Add(@(Read-Bitmap $bitmap))
    if ($env:LEDGER_SHOTS) { $bitmap.Save((Join-Path $env:LEDGER_SHOTS ('{0:d4}.png' -f ($out.Count - 1))), [System.Drawing.Imaging.ImageFormat]::Png) }
    $bitmap.Dispose()
  }
} finally {
  # 읽던 자리로 돌려 놓는다: 화면이 더 안 바뀔 때까지(맨 아래) 내린다. 위로 갈수록 이전 대화를 더 불러오므로 넉넉히 내린다.
  if ($scrolled -gt 0) {
    [LedgerWin]::Wheel($list, -($scrolled + 10))
    $last = ''
    for ($k = 0; $k -lt 60; $k++) {
      Start-Sleep -Milliseconds 300
      $b = [LedgerWin]::Shot($top, $list, 1); $s = [LedgerWin]::Sig($b); $b.Dispose()
      if ($s -eq $last) { break }
      $last = $s
      [LedgerWin]::Wheel($list, -20)
    }
  }
}
Done @{ status = 'ok'; pages = @($out | ForEach-Object { , @($_) }) }
