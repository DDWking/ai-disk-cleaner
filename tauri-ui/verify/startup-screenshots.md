# Startup verification screenshots

All screenshots below were captured from the real `tauri-ui/dist` frontend in headless Chrome with **simulated Tauri IPC (`MOCK IPC`)**. They are mock-rendered state-machine and pixel-comparison evidence, not elevated real-disk scans. Gold frames come from read-only `D:\dashaohuo-motion-lab\minimax-astra-fusion` (`paintLogoSplash` / `computeSplashFrame` / `scene.js`).

Reproduce with:

```powershell
node tools/prepare-dist.mjs
node verify/verify-startup-demo-match.mjs
```

## Four sweep ticks vs original demo Logo (25 / 50 / 75 / 100%)

For each tick `u ∈ {0.25, 0.5, 0.75, 1.0}`, Tauri is driven by mock IPC to virtual time `vt = initialHold + u * sweepDuration` (`0.66, 1.16, 1.66, 2.16`), and compared against the original demo `paintLogoSplash(computeSplashFrame(vt), logoScale=1.25)`:

- `tick-25pct-gold.png`, `tick-25pct-tauri.png`, `tick-25pct-compare.png`
- `tick-50pct-gold.png`, `tick-50pct-tauri.png`, `tick-50pct-compare.png`
- `tick-75pct-gold.png`, `tick-75pct-tauri.png`, `tick-75pct-compare.png`
- `tick-100pct-gold.png`, `tick-100pct-tauri.png`, `tick-100pct-compare.png`

`-compare.png` panels are: left = original demo Logo, middle = Tauri mock IPC frame, right = per-pixel diff heatmap. Only the two lower caption lines (real scan text replacement area) differ; Logo region diff is 0 pixels.
- `morph-open0-compare.png`: Tauri handoff first frame (`open=0`) vs original demo `scene.js` at `t=t0=2.16`.
- `mft-65pct-demo-curve.png` / `mft-100pct-await-complete.png`: determinate MFT center % equals real record ratio.

## Virtual clock / timing / exit screenshots (marked `MOCK IPC`)

- `snapshot-catchup-mid-sweep.png`: snapshot complete at 50 ms, mid fast smooth-rate catch-up of the demo curve.
- `snapshot-catchup-last-sweep.png`: last sweep frame right at morph start (`open=0` next frame).
- `snapshot-morph-mid.png`: midway through the 1.10 s native `computeState` handoff.
- `snapshot-home.png`: fixture-exact completion home (`640,684,032 B`, visited `15`).
- `orbit-indeterminate-waiting.png`: indeterminate scan after first full sweep — Logo ring stays complete, blade orbits uniformly, no center fake % and lower caption only reports visited count.
- `startup-stopped-home.png`: cancelled during startup → home stopped state + `重新扫描` bubble.
- `startup-error-home.png`: startup error → home retryable error bubble.

Machine-readable results: `startup-demo-match-report.json` (and `sync-adapter-verify-report.json` for non-startup regressions).
