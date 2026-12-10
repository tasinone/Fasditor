# Performance baselines

All numbers are from **release** builds only (`cargo build --release`), as required
by AGENTS.md section 5. Machine: Windows, x86_64-pc-windows-msvc, 4 logical cores,
MSVC 14.52 toolset, Rust 1.100.1. GPUI pinned at `=0.3.0`.

## 2026-12-10: M0 step 1 (empty window)

| Metric | Value |
|---|---|
| `target/release/fasditor.exe` size | 7,754,752 bytes (7.40 MiB) |
| Launch to window visible | 195 ms (handle appeared; not first painted frame) |
| Idle CPU | 0.62 % of one core (10 s sample) |
| Idle private memory | 17.8 MB |

## 2026-12-10: M0 step 2 (read-only file viewer)

Release build, `fasditor <file>`, scrolled to the top, no input.

| Metric | 100 KB file | 10 MB file |
|---|---|---|
| `fasditor.exe` size | 8,059,392 bytes (7.69 MiB) | same binary |
| Window handle appears after launch | ~56 ms | ~94 ms |
| Idle private memory | 24.1 MB | 36.0 MB |
| Idle working set | 32.4 MB | 45.5 MB |
| Threads while idle | 18 | 18 |
| Idle CPU, focused (60 s) | 0.78 % | - |
| Idle CPU, unfocused (60 s) | 1.07 % | - |
| Idle CPU, minimized (60 s) | 1.69 % | 1.15 % (30 s) |

"Window handle appears" is when `MainWindowHandle` becomes non-zero, measured with a
10 ms poll loop. It is an upper bound on the first frame, not the first visible
text; the file is read on a background thread, so text appears one frame later.
Scrolling the 10 MB file (153,578 lines) is smooth: the list renders only the ~30
visible rows, and PageUp/PageDown/Home/End jump instantly.

### Idle wake-ups: source and measured budget

AGENTS.md says idle must mean zero work. On this pinned GPUI that is **not
achievable without modifying GPUI**, which the owner has ruled out. The wake-ups
come from the Windows platform layer, not from our code:

- `gpui_platform_windows-0.3.0/src/platform.rs:466` spawns a `VSyncProvider` thread.
- Its loop calls `wait_for_vsync()` (`:477`) -> `DwmFlush()`, then, for every open
  window, calls `RedrawWindow(hwnd, .., RDW_INVALIDATE)` (`:511`) on **every vblank**.
- That invalidates the window ~60 times per second, so WM_PAINT fires, GPUI checks
  the indoor state and either draws or throttles. The default
  `inactive_frame_interval` of 30 fps (`gpui-0.3.0/src/platform.rs:3034`) caps
  *demand* redraws but does not stop this repaint clock, and it is clamped the same
  way whether the window is focused or not, so minimizing barely helps.

We did not (and must not) patch GPUI. Our own code adds no timers, polling or
animation, and calls `cx.notify()` only on load and on key scrolls.

**Proposed budget to accept instead of "zero"** (to be confirmed in AGENTS.md):

- Idle **CPU under 2 % of one core** in any window state (focused, unfocused,
  minimized). Current worst case is 1.69 % (minimized).
- Idle **private memory under 40 MB with a 10 MB file open** (current 36 MB).

If the owner wants true zero, the only path is a GPUI patch or a different
platform backend, both of which need explicit approval.

### Reproducing the numbers

Generate test files (kept out of the repo):

```powershell
$dir = "$env:TEMP\fasditor-perf"; New-Item -ItemType Directory -Force $dir | Out-Null
$utf8 = New-Object System.Text.UTF8Encoding($false)
function New-TextFile($path, $bytes) {
  $sb = New-Object System.Text.StringBuilder; $i = 0
  while ($sb.Length -lt $bytes) { [void]$sb.AppendLine("line $i  The quick brown fox jumps over the lazy dog 0123456789"); $i++ }
  [System.IO.File]::WriteAllText($path, $sb.ToString(), $utf8)
}
New-TextFile "$dir\file_100kb.txt" 100KB
New-TextFile "$dir\file_10mb.txt" 10MB
```

Measure size, launch, idle CPU and memory:

```powershell
cargo build --release
(Get-Item target\release\fasditor.exe).Length
$exe = "target\release\fasditor.exe"; $p = Start-Process $exe -ArgumentList "$dir\file_10mb.txt" -PassThru
$sw=[Diagnostics.Stopwatch]::StartNew()
while ($p.MainWindowHandle -eq 0) { Start-Sleep -Milliseconds 10; $p.Refresh() }
"visible after {0:N0} ms" -f $sw.Elapsed.TotalMilliseconds
Start-Sleep 2
$c0=$p.TotalProcessorTime.TotalMilliseconds; $t=[Diagnostics.Stopwatch]::StartNew()
Start-Sleep 60; $t.Stop(); $p.Refresh()
"idle CPU {0:N2}%  private {1:N1} MB" -f (($p.TotalProcessorTime.TotalMilliseconds-$c0)/$t.Elapsed.TotalMilliseconds*100), ($p.PrivateMemorySize64/1MB)
$p.CloseMainWindow()
```
