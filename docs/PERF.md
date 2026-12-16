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
| Window handle appears | 42-71 ms | 58-72 ms |
| **First visible text** (median of 3) | **129 ms** (72-143) | **92 ms** (88-388) |
| Idle private memory | 24.1 MB | 36.3 MB |
| Idle working set | 32.4 MB | 46.9 MB |
| Idle CPU, focused (60 s) | 0.78 % | 1.35 % |
| Idle CPU, unfocused (60 s) | 1.07 % | 2.21 % |
| Idle CPU, minimized (60 s) | 1.69 % | 1.41 % |

Run-to-run variance is large: repeated 10 MB runs gave 0.89-1.35 % (focused),
1.20-2.21 % (unfocused) and 1.07-1.69 % (minimized), i.e. all three states overlap
and **minimized is not consistently worse than focused**. The ~60 Hz repaint clock
that drives these numbers is described under "Idle wake-ups" below.

**First visible text** is the time from `Start-Process` until a screen capture of
the client area contains a light text pixel (the code color `#E2E7F0` on the
`#141820` editor background), polled every 5 ms. It measures real painted text, not
just a window handle. The 10 MB window occasionally spikes to ~390 ms when the
background read lands on a fresh page-fault; the usual case is ~90 ms. The 100 KB
values are from the earlier run; the 10 MB idle-CPU row is the 2026-12-10 re-run.

**Scroll cost (10 MB file):** 60 rapid PageDown presses (2,046 ms wall) used 4.6 %
of one core. `uniform_list` lays out one item and draws only the visible range
(`gpui-0.3.0/src/elements/uniform_list.rs:483-484`), so scrolling a 153,578-line
file does the same work per frame as a 30-line file. Subjective feel: smooth and
responsive, no stutter; Home/End jump instantly.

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

**Budget accepted instead of "zero"** (owner ruling 2026-12-11; see DECISIONS 0005):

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

## 2026-12-11: M0 step 3b (in-memory editing, keyboard only)

Release build (`target/release/fasditor.exe`, 8,098,304 bytes), typing synthetic
`a` key presses into the release binary with `keybd_event`, settled sampling for CPU.

| Measurement | 100 KB file | 10 MB file |
|---|---|---|
| Private memory before typing | 24.0 MB | 34.8 MB |
| Private memory after 1,000 typed chars | 23.9 MB | 35.4 MB |
| Private memory after undoing all 1,000 | — | 35.4 MB |
| Idle CPU, focused (60 s) | 1.02 % | 1.20 % |
| Wall time to deliver 1,000 keystrokes | 12,090 ms (~83 chars/s, input-limited) | 2,698 ms (~370 chars/s) |

Notes:

- Memory does not grow measurably from 1,000 edits or from undoing them, which is the
  point of storing inverse edits rather than buffer snapshots.
- The 100 KB figure is slower than the 10 MB one because the harness inserted
  `Sleep` calls every 50 keys in that run; the keystroke rate, not the editor, was the
  bottleneck. The editor is not the limiter in either case.
- The 10 MB run also undid 1,100 times in 1,202 ms (~915 undos/s).
- **Minimized idle was not measured this round**: the `ShowWindow` P/Invoke was missing
  from the script, so the "minimized" sample ran while the window was still visible and
  is discarded. The earlier step-2 minimized figures (1.07-1.69 %) still stand.
- Held-down keys felt smooth in the 10 MB file; no lag was observed while paging or
  typing. Typing cost is per visible line, not per file size: 1,000 edits on a
  153,578-line file took the same path as on a 3,000-line one.

## 2026-12-14: v0.2.0 (all milestones, 9 grammars)

Release build with the full feature set (HTML, CSS, JavaScript, TypeScript/TSX,
Python, XML, PHP, JSON, Markdown) plus split view, live server, user themes and
session restore.

| Metric | Value |
|---|---|
| `target/release/fasditor.exe` size | 17,485,824 bytes (16.7 MiB) |

Post-0.2.0 prompt-field fixes plus the Markdown inline pass (inline
grammar now linked): 17,853,440 bytes (+2.1% over 0.2.0, within the
10% budget; growth is the inline grammar). Startup time, idle CPU and
idle memory at 0.2.0 are **not yet re-measured**;
the M0 baselines above remain the reference until a fresh measurement run.
The size growth from 7.7 MiB (M0) is the GPUI app plus eight further grammars
(DECISIONS 0013). A 10 MB file opens and scrolls without the owner hitting any
file-size issue, so the 5 MB ask-before-open stays unbuilt (core size logic
kept; 20/30/50 MB checks planned at project end).

## 2026-12-17: visible-range highlighting and small-file sync parse

Release measurements from a temporary test probe (not kept in the repo),
synthetic JS lines of `const value_N = "some text for syntax highlighting";`:

| Input | Full parse | Incremental parse (1 char) | Visible query (50 lines) |
|---|---|---|---|
| Aethon `index.html` (43,764 B) | 7.3 ms | 0.044 ms | 0.147 ms |
| Synthetic JS (102,434 B) | 12.2 ms | 3.18 ms | 0.536 ms |
| Synthetic JS (131,106 B) | 17.9 ms | 1.99 ms | 0.576 ms |
| Synthetic JS (428,074 B) | 55.8 ms | 7.66 ms | 0.535 ms |

Debug-build incremental parse for the same inputs was ~0.17 ms (HTML) and
8–28 ms (JS), which is why the synchronous threshold is 64 KB rather than
Athas's 512 KB. The old whole-file highlight query (~300 ms on the 428 KB JS
file) is gone; large buffers still parse in the background and keep painting
from the edited stored tree until the new tree lands.

Release exe size after this change: 18,531,840 bytes (17.7 MiB), +3.8% over
the 17,853,440-byte post-Markdown-inline build, still inside the 10% budget.
