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
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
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
  /// 활성화하지 않고 최소화를 풀어 원래 크기로 보인 뒤 다른 창 뒤로 보낸다(PrintWindow는 가려져도 찍힌다).
  public static void RestoreQuiet(IntPtr h) {
    ShowWindow(h, 4);                                            // SW_SHOWNOACTIVATE
    SetWindowPos(h, (IntPtr)1, 0, 0, 0, 0, 0x0013);              // HWND_BOTTOM, NOSIZE|NOMOVE|NOACTIVATE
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

$top = [LedgerWin]::Find($env:LEDGER_TITLE)
if ($top -eq [IntPtr]::Zero) { Done @{ status = 'not_found' } }
if ([LedgerWin]::IsIconic($top)) {
  # 포커스·마우스를 건드리지 않고 되살린다. 그래도 최소화 상태면 포기한다.
  [LedgerWin]::RestoreQuiet($top)
  Start-Sleep -Milliseconds 400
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
