# Performance baselines

All numbers are from **release** builds only (`cargo build --release`), as required
by AGENTS.md section 5. Machine: Windows, x86_64-pc-windows-msvc, 4 logical cores,
MSVC 14.52 toolset, Rust 1.100.1.

## 2026-12-10 — M0 step 1 (empty window)

Build: `cargo build --release` with the profile from AGENTS.md section 11
(`codegen-units = 1`, `lto = true`, `panic = "abort"`, `strip = true`).
Clean release compile of the full dependency tree: about 9 min 35 s (one-off).

| Metric | Value | How measured |
|---|---|---|
| `target/release/fasditor.exe` size | 7,754,752 bytes (7.40 MiB) | `(Get-Item target\release\fasditor.exe).Length` |
| Launch → window visible | 195 ms | Stopwatch started immediately before `Start-Process`; stopped at the first poll (10 ms interval) where `Process.MainWindowHandle` became non-zero |
| Idle CPU | 0.62 % of one core | `TotalProcessorTime` delta over a 10 s sleep, idle, window visible and focused |
| Idle private memory | 17.8 MB | `Process.PrivateMemorySize64` after ~3 s idle |
| Idle working set | 27.1 MB | `Process.WorkingSet64` after ~3 s idle |
| Threads while idle | 18 | `Process.Threads.Count` |

Notes:

- "Launch → window visible" measures handle appearance, not the first painted frame.
  It is an upper bound on first-frame time and is not yet a cold-start number
  (the OS file cache was warm from the build).
- Idle CPU is not exactly 0.62 % from processing: it is the residual event-loop
  wakeups GPUI performs (its default inactive frame interval is ~30 fps). It will
  be re-checked at M0 completion; the target is effectively 0 %.
- HiDPI scale factor was 100 % for this run.

### Reproducing the numbers

```powershell
cargo build --release

# Size
(Get-Item target\release\fasditor.exe).Length

# Launch → window visible, idle CPU, memory
$exe = (Resolve-Path "target\release\fasditor.exe").Path
$sw = [Diagnostics.Stopwatch]::StartNew()
$p = Start-Process -FilePath $exe -PassThru
while ($p.MainWindowHandle -eq 0) { Start-Sleep -Milliseconds 10; $p.Refresh() }
"Visible after {0} ms" -f $sw.Elapsed.TotalMilliseconds
Start-Sleep 3
$c0 = $p.TotalProcessorTime.TotalMilliseconds; $t0 = Get-Date
Start-Sleep 10
$p.Refresh()
"CPU {0:N2}%" -f (($p.TotalProcessorTime.TotalMilliseconds - $c0) / ((Get-Date) - $t0).TotalMilliseconds * 100)
"Private MB {0:N1}  WS MB {1:N1}" -f ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB)
$p.CloseMainWindow()   # or close the window normally
```

Close the window normally to exit; the process ends when its last window closes
(`QuitMode::Default` on Windows/Linux).
