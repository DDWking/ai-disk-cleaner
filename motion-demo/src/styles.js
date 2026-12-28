// v2 XHigh Sculpted Ceramic Living Orbital Stage CSS
// Zero CSS transitions (100% deterministic frame seeking), museum-grade depth & Swiss alignment.

export const SCENE_CSS = `
.dsh-stage {
  position: relative;
  width: 1280px;
  height: 800px;
  overflow: hidden;
  user-select: none;
  font-family: "Segoe UI", "Microsoft YaHei UI", "PingFang SC", system-ui, -apple-system, sans-serif;
  color: #181817;
  -webkit-font-smoothing: antialiased;
  box-sizing: border-box;
}
.dsh-stage *, .dsh-stage *::before, .dsh-stage *::after {
  box-sizing: border-box;
}
.dsh-stage.is-dark {
  color: #f6f4ef;
}

.dsh-canvas {
  position: absolute;
  inset: 0;
  width: 1280px;
  height: 800px;
  display: block;
}
.dsh-canvas-main { z-index: 10; pointer-events: none; }
.dsh-canvas-fx { z-index: 32; pointer-events: none; }
.dsh-canvas-splash { z-index: 45; pointer-events: none; }

/* Minimal Floating Ceramic Top Chrome */
.dsh-topbar {
  position: absolute;
  left: 28px;
  right: 28px;
  top: 18px;
  height: 40px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  z-index: 30;
}
.dsh-tb-brand {
  display: flex;
  align-items: center;
  gap: 10px;
}
.dsh-brand-mark {
  width: 22px;
  height: 22px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
}
.dsh-brand-title {
  font-size: 16px;
  font-weight: 800;
  letter-spacing: 0.02em;
}
.dsh-ai-live {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  padding: 5px 12px;
  border-radius: 999px;
  background: rgba(255, 255, 255, 0.78);
  border: 1px solid rgba(24, 24, 23, 0.08);
  box-shadow: 0 2px 10px rgba(24, 24, 23, 0.04), inset 0 1px 0 rgba(255, 255, 255, 0.85);
  font-size: 11.5px;
  font-weight: 600;
  color: #57534e;
}
.dsh-stage.is-dark .dsh-ai-live {
  background: rgba(255, 255, 255, 0.08);
  border-color: rgba(255, 255, 255, 0.12);
  box-shadow: none;
  color: #d6d3d1;
}
.dsh-pulse-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--accent);
  box-shadow: 0 0 0 3px var(--accent-soft);
}

.dsh-drive-switcher {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 3px;
  border-radius: 999px;
  background: rgba(255, 255, 255, 0.82);
  border: 1px solid rgba(24, 24, 23, 0.09);
  box-shadow: 0 6px 20px rgba(24, 24, 23, 0.06), inset 0 1px 0 rgba(255, 255, 255, 0.9);
}
.dsh-stage.is-dark .dsh-drive-switcher {
  background: rgba(28, 31, 39, 0.90);
  border-color: rgba(255, 255, 255, 0.12);
  box-shadow: 0 6px 20px rgba(0, 0, 0, 0.35);
}
.dsh-drive-pill {
  height: 30px;
  padding: 0 15px;
  border-radius: 999px;
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 12.5px;
  font-weight: 700;
  color: #6b655e;
  font-variant-numeric: tabular-nums;
}
.dsh-drive-pill.is-active {
  background: #181817;
  color: #ffffff;
  box-shadow: 0 3px 10px rgba(24, 24, 23, 0.22);
}
.dsh-stage.is-dark .dsh-drive-pill.is-active {
  background: #ffffff;
  color: #181817;
}
.dsh-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
}

.dsh-tb-right {
  display: flex;
  align-items: center;
  gap: 12px;
}
.dsh-safe-chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 5px 12px;
  border-radius: 999px;
  background: rgba(15, 157, 118, 0.10);
  border: 1px solid rgba(15, 157, 118, 0.24);
  color: #0b6e52;
  font-size: 11.5px;
  font-weight: 700;
}
.dsh-stage.is-dark .dsh-safe-chip {
  color: #34d399;
  background: rgba(15, 157, 118, 0.18);
  border-color: rgba(52, 211, 153, 0.30);
}
.dsh-win-btns {
  display: flex;
  align-items: center;
  gap: 12px;
  color: #78716c;
}

/* Splash Telemetry below Logo */
.dsh-splash-meta {
  position: absolute;
  left: 50%;
  top: 518px;
  transform: translateX(-50%);
  width: 560px;
  text-align: center;
  z-index: 25;
  pointer-events: none;
}
.dsh-splash-title {
  font-size: 25px;
  font-weight: 800;
  letter-spacing: 0.05em;
  display: inline-flex;
  align-items: center;
  gap: 10px;
}
.dsh-splash-tag {
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.16em;
  padding: 3px 10px;
  border-radius: 999px;
  background: rgba(24, 24, 23, 0.07);
  color: #57534e;
}
.dsh-stage.is-dark .dsh-splash-tag {
  background: rgba(255, 255, 255, 0.10);
  color: #d6d3d1;
}
.dsh-splash-sub {
  margin-top: 10px;
  font-size: 13.5px;
  font-weight: 600;
  color: #57534e;
  font-variant-numeric: tabular-nums;
}
.dsh-stage.is-dark .dsh-splash-sub {
  color: #a8a29e;
}
.dsh-splash-bar {
  margin: 12px auto 0;
  width: 200px;
  height: 3px;
  border-radius: 999px;
  background: rgba(24, 24, 23, 0.08);
  overflow: hidden;
}
.dsh-stage.is-dark .dsh-splash-bar {
  background: rgba(255, 255, 255, 0.10);
}
.dsh-splash-bar-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent);
}

/* Living Ring Core Readout (Always perfectly centered inside the porcelain lens!) */
.dsh-core-readout {
  position: absolute;
  width: 204px;
  text-align: center;
  transform: translate(-50%, -50%);
  z-index: 25;
  pointer-events: none;
}
.dsh-core-eyebrow {
  font-size: 11.5px;
  font-weight: 700;
  letter-spacing: 0.05em;
  color: #78716c;
}
.dsh-core-big {
  margin-top: 2px;
  font-size: 38px;
  font-weight: 800;
  letter-spacing: -0.03em;
  line-height: 1.05;
  font-variant-numeric: tabular-nums;
}
.dsh-core-sub {
  margin-top: 4px;
  font-size: 11.8px;
  font-weight: 600;
  color: #57534e;
  font-variant-numeric: tabular-nums;
}
.dsh-stage.is-dark .dsh-core-sub {
  color: #a8a29e;
}
.dsh-core-pill {
  margin-top: 7px;
  display: inline-block;
  font-size: 11px;
  font-weight: 700;
  padding: 2.5px 10px;
  border-radius: 999px;
}
.dsh-core-pill.warn { background: rgba(242, 84, 8, 0.12); color: #d94804; }
.dsh-core-pill.healthy { background: rgba(15, 157, 118, 0.14); color: #0b6e52; }
.dsh-core-pill.ai { background: #181817; color: #ffffff; }
.dsh-stage.is-dark .dsh-core-pill.ai { background: #f5f4f0; color: #181817; }

/* Floating AI Voice & Action Dock below Centered Ring (y = 608..702) */
.dsh-center-dock {
  position: absolute;
  left: 50%;
  top: 608px;
  transform: translateX(-50%);
  width: 790px;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 12px;
  z-index: 28;
}
.dsh-voice-bubble {
  display: inline-flex;
  align-items: center;
  gap: 9px;
  height: 38px;
  padding: 0 18px;
  border-radius: 999px;
  background: rgba(255, 255, 255, 0.88);
  border: 1px solid rgba(24, 24, 23, 0.08);
  box-shadow: 0 8px 26px rgba(24, 24, 23, 0.065), inset 0 1px 0 rgba(255, 255, 255, 0.92);
  font-size: 13.5px;
  font-weight: 600;
  color: #292524;
  max-width: 780px;
}
.dsh-stage.is-dark .dsh-voice-bubble {
  background: rgba(30, 33, 42, 0.92);
  border-color: rgba(255, 255, 255, 0.12);
  box-shadow: 0 8px 26px rgba(0, 0, 0, 0.35);
  color: #f5f5f4;
}
.dsh-cta-row {
  display: flex;
  align-items: center;
  gap: 12px;
}
.dsh-btn-vermilion {
  height: 44px;
  padding: 0 24px;
  border-radius: 999px;
  border: none;
  background: linear-gradient(180deg, var(--accent-light, #f86722) 0%, var(--accent) 100%);
  color: #ffffff;
  font-size: 14px;
  font-weight: 700;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  box-shadow: 0 10px 26px var(--accent-glow), inset 0 1px 0 rgba(255, 255, 255, 0.28);
}
.dsh-btn-outline {
  height: 44px;
  padding: 0 20px;
  border-radius: 999px;
  border: 1.5px solid rgba(24, 24, 23, 0.17);
  background: rgba(255, 255, 255, 0.90);
  color: #181817;
  font-size: 13.5px;
  font-weight: 700;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  box-shadow: 0 4px 14px rgba(24, 24, 23, 0.05);
}
.dsh-stage.is-dark .dsh-btn-outline {
  background: rgba(30, 33, 42, 0.90);
  border-color: rgba(255, 255, 255, 0.18);
  color: #f5f5f4;
}
.dsh-btn-ink {
  height: 44px;
  padding: 0 22px;
  border-radius: 999px;
  border: none;
  background: #181817;
  color: #ffffff;
  font-size: 13.5px;
  font-weight: 700;
  box-shadow: 0 8px 20px rgba(24, 24, 23, 0.18);
}
.dsh-stage.is-dark .dsh-btn-ink {
  background: #f5f4f0;
  color: #181817;
}

/* Floating Radial Drilldown Card beside Adobe Arc (x: 884..1234, y: 242..472, center y = 356!) */
.dsh-drill-float {
  position: absolute;
  left: 884px;
  top: 242px;
  width: 350px;
  background: rgba(255, 255, 255, 0.95);
  border: 1.5px solid var(--accent-border);
  border-radius: 20px;
  padding: 18px 20px 18px 22px;
  box-shadow: 0 20px 48px rgba(24, 24, 23, 0.11), inset 0 1px 0 rgba(255, 255, 255, 0.95);
  z-index: 28;
}
.dsh-stage.is-dark .dsh-drill-float {
  background: rgba(28, 31, 39, 0.95);
  box-shadow: 0 20px 48px rgba(0, 0, 0, 0.42);
  color: #f5f5f4;
}
.dsh-drill-row {
  margin-top: 11px;
}
.dsh-drill-rhead {
  display: flex;
  justify-content: space-between;
  font-size: 12.5px;
  font-weight: 700;
  font-variant-numeric: tabular-nums;
}
.dsh-mini-track {
  margin-top: 5px;
  height: 6.5px;
  border-radius: 999px;
  background: rgba(24, 24, 23, 0.08);
  overflow: hidden;
}
.dsh-stage.is-dark .dsh-mini-track {
  background: rgba(255, 255, 255, 0.10);
}
.dsh-mini-fill {
  height: 100%;
  border-radius: 999px;
  background: linear-gradient(90deg, var(--accent) 0%, var(--accent-light, #ff8a4c) 100%);
}

/* ==================== ACT 4: LIVING LEFT RING CONTEXT + RIGHT OFFER STAGE ==================== */
/* Aligned cleanly on top baseline y = 74 and bottom baseline y = 710! */
.dsh-left-context {
  position: absolute;
  left: 36px;
  top: 74px;
  width: 500px;
  z-index: 26;
}
.dsh-left-title {
  font-size: 17.5px;
  font-weight: 800;
  display: flex;
  align-items: center;
  gap: 8px;
  letter-spacing: -0.01em;
}
.dsh-left-sub {
  margin-top: 6px;
  font-size: 12.5px;
  color: #57534e;
  display: flex;
  align-items: center;
  gap: 10px;
}
.dsh-stage.is-dark .dsh-left-sub {
  color: #a8a29e;
}
.dsh-shield-badge {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 3px 10px;
  border-radius: 999px;
  background: rgba(59, 82, 132, 0.12);
  border: 1px solid rgba(59, 82, 132, 0.24);
  color: #2c4170;
  font-size: 11.5px;
  font-weight: 700;
}
.dsh-stage.is-dark .dsh-shield-badge {
  background: rgba(59, 82, 132, 0.28);
  color: #dbeafe;
}

/* Upgraded Left Relief Meter with Live Dual-State Capacity Bar (y = 612..710, bottom matches Capsule!) */
.dsh-left-footer {
  position: absolute;
  left: 38px;
  top: 616px;
  width: 496px;
  height: 94px;
  padding: 13px 18px;
  border-radius: 18px;
  background: rgba(255, 255, 255, 0.84);
  border: 1px solid rgba(24, 24, 23, 0.08);
  box-shadow: 0 10px 28px rgba(24, 24, 23, 0.055), inset 0 1px 0 rgba(255, 255, 255, 0.9);
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  z-index: 26;
  font-variant-numeric: tabular-nums;
}
.dsh-stage.is-dark .dsh-left-footer {
  background: rgba(30, 33, 42, 0.88);
  border-color: rgba(255, 255, 255, 0.11);
  box-shadow: 0 10px 28px rgba(0, 0, 0, 0.32);
}
.dsh-lf-top {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
}
.dsh-lf-bar {
  position: relative;
  width: 100%;
  height: 9px;
  border-radius: 999px;
  background: rgba(24, 24, 23, 0.08);
  overflow: hidden;
  display: flex;
}
.dsh-stage.is-dark .dsh-lf-bar {
  background: rgba(255, 255, 255, 0.10);
}
.dsh-lf-used {
  height: 100%;
  background: #2b2926;
  border-radius: 999px 0 0 999px;
}
.dsh-stage.is-dark .dsh-lf-used {
  background: #94a3b8;
}
.dsh-lf-reclaim {
  height: 100%;
  background: linear-gradient(90deg, #0f9d76 0%, #34d399 100%);
}
.dsh-lf-scale {
  display: flex;
  justify-content: space-between;
  font-size: 10.5px;
  font-weight: 600;
  color: #78716c;
}

/* Right Proactive Offer Column (x: 564..1240, y: 74..710, total height = 636px) */
.dsh-offer-col {
  position: absolute;
  left: 564px;
  top: 74px;
  width: 676px;
  height: 636px;
  display: flex;
  flex-direction: column;
  gap: 12px;
  z-index: 28;
}

/* Queue Overview Strip (height: 72px) */
.dsh-queue-strip {
  height: 72px;
  background: rgba(255, 255, 255, 0.88);
  border: 1px solid rgba(24, 24, 23, 0.08);
  box-shadow: 0 6px 22px rgba(24, 24, 23, 0.045), inset 0 1px 0 rgba(255, 255, 255, 0.92);
  border-radius: 16px;
  padding: 10px 14px;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
}
.dsh-stage.is-dark .dsh-queue-strip {
  background: rgba(30, 33, 42, 0.90);
  border-color: rgba(255, 255, 255, 0.11);
  box-shadow: none;
}
.dsh-q-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11.5px;
  font-weight: 700;
  color: #57534e;
}
.dsh-stage.is-dark .dsh-q-head { color: #a8a29e; }
.dsh-q-pills {
  display: flex;
  gap: 7px;
}
.dsh-q-pill {
  flex: 1;
  height: 28px;
  padding: 0 9px;
  border-radius: 9px;
  background: #f3efe7;
  color: #57534e;
  font-size: 11.5px;
  font-weight: 700;
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-variant-numeric: tabular-nums;
}
.dsh-stage.is-dark .dsh-q-pill {
  background: rgba(255, 255, 255, 0.06);
  color: #a8a29e;
}
.dsh-q-pill.is-focus {
  background: #181817;
  color: #ffffff;
  box-shadow: 0 3px 10px rgba(24, 24, 23, 0.18);
}
.dsh-stage.is-dark .dsh-q-pill.is-focus {
  background: #f5f4f0;
  color: #181817;
}
.dsh-q-pill.is-included {
  background: var(--accent-soft);
  color: var(--accent);
  border: 1px solid var(--accent-border);
}
.dsh-q-pill.is-kept {
  background: rgba(15, 157, 118, 0.11);
  color: #0b6e52;
  border: 1px solid rgba(15, 157, 118, 0.25);
}
.dsh-stage.is-dark .dsh-q-pill.is-kept {
  color: #34d399;
}

/* Hero Proactive Offer Card (height: 320px, y: 158..478) */
.dsh-offer-card {
  position: relative;
  height: 320px;
  background: rgba(255, 255, 255, 0.96);
  border: 1.5px solid var(--accent-border);
  border-radius: 20px;
  padding: 18px 22px 18px 24px;
  box-shadow: 0 20px 48px rgba(24, 24, 23, 0.085), inset 0 1px 0 rgba(255, 255, 255, 1);
  display: flex;
  flex-direction: column;
}
.dsh-stage.is-dark .dsh-offer-card {
  background: #1d2028;
  box-shadow: 0 20px 48px rgba(0, 0, 0, 0.40);
  color: #f5f5f4;
}
.dsh-offer-body {
  display: flex;
  flex-direction: column;
  flex: 1;
}
.dsh-offer-voice {
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 8px 13px;
  border-radius: 12px;
  background: linear-gradient(90deg, #faf4eb 0%, #faf7f2 100%);
  border: 1px solid rgba(24, 24, 23, 0.05);
  font-size: 12.5px;
  font-weight: 600;
  color: #292524;
}
.dsh-stage.is-dark .dsh-offer-voice {
  background: rgba(255, 255, 255, 0.06);
  border-color: rgba(255, 255, 255, 0.08);
  color: #e7e5e4;
}
.dsh-offer-main {
  margin-top: 14px;
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 14px;
}
.dsh-offer-name {
  font-size: 21px;
  font-weight: 800;
  letter-spacing: -0.015em;
}
.dsh-offer-path {
  margin-top: 3px;
  font-size: 11.5px;
  color: #78716c;
  font-family: "Consolas", "Cascadia Mono", monospace;
}
.dsh-offer-size {
  font-size: 31px;
  font-weight: 800;
  color: var(--accent);
  letter-spacing: -0.03em;
  font-variant-numeric: tabular-nums;
  line-height: 1;
}
.dsh-risk-chip {
  display: inline-flex;
  align-items: center;
  font-size: 11px;
  font-weight: 700;
  padding: 2.5px 9px;
  border-radius: 999px;
  margin-left: 8px;
  vertical-align: middle;
}
.dsh-risk-chip.clean { background: #0f9d76; color: #ffffff; }
.dsh-risk-chip.check { background: #d97706; color: #ffffff; }

.dsh-offer-reason {
  margin-top: 10px;
  font-size: 13px;
  line-height: 1.52;
  color: #44403c;
}
.dsh-stage.is-dark .dsh-offer-reason { color: #d6d3d1; }

.dsh-ev-chips {
  margin-top: 11px;
  display: flex;
  gap: 7px;
}
.dsh-ev-chip {
  font-size: 11px;
  font-weight: 600;
  padding: 3.5px 10px;
  border-radius: 8px;
  background: #f4f0e8;
  border: 1px solid rgba(24, 24, 23, 0.05);
  color: #57534e;
}
.dsh-stage.is-dark .dsh-ev-chip {
  background: rgba(255, 255, 255, 0.08);
  border-color: rgba(255, 255, 255, 0.08);
  color: #d6d3d1;
}

/* Inline Editorial AI Q&A inside Downloads Offer Card */
.dsh-inline-qa {
  margin-top: 10px;
  padding: 10px 13px;
  border-radius: 13px;
  background: linear-gradient(135deg, #1b1a18 0%, #262420 100%);
  border: 1px solid rgba(255, 255, 255, 0.08);
  color: #faf8f4;
  font-size: 12px;
  line-height: 1.48;
  box-shadow: 0 8px 20px rgba(24, 24, 23, 0.14);
}
.dsh-inline-q {
  color: #fb923c;
  font-weight: 700;
  margin-bottom: 4px;
}
.dsh-qa-caret {
  display: inline-block;
  width: 6px;
  height: 12px;
  margin-left: 3px;
  vertical-align: -1px;
  border-radius: 1.5px;
  background: var(--accent);
}

.dsh-offer-actions {
  margin-top: auto;
  display: flex;
  align-items: center;
  gap: 10px;
}
.dsh-act-primary {
  height: 38px;
  padding: 0 22px;
  border-radius: 999px;
  border: none;
  background: linear-gradient(180deg, var(--accent-light, #f86722) 0%, var(--accent) 100%);
  color: #ffffff;
  font-size: 13.5px;
  font-weight: 700;
  box-shadow: 0 6px 18px var(--accent-glow), inset 0 1px 0 rgba(255, 255, 255, 0.25);
}
.dsh-act-primary.is-done {
  background: linear-gradient(180deg, #16b589 0%, #0f9d76 100%);
  box-shadow: 0 6px 16px rgba(15, 157, 118, 0.26);
}
.dsh-act-sec {
  height: 38px;
  padding: 0 17px;
  border-radius: 999px;
  border: 1.5px solid rgba(24, 24, 23, 0.14);
  background: #ffffff;
  color: #292524;
  font-size: 13px;
  font-weight: 700;
}
.dsh-stage.is-dark .dsh-act-sec {
  background: rgba(255, 255, 255, 0.06);
  border-color: rgba(255, 255, 255, 0.16);
  color: #e7e5e4;
}
.dsh-act-ai {
  height: 38px;
  padding: 0 17px;
  border-radius: 999px;
  border: none;
  background: #181817;
  color: #ffffff;
  font-size: 13px;
  font-weight: 700;
}
.dsh-stage.is-dark .dsh-act-ai {
  background: #f5f4f0;
  color: #181817;
}
.dsh-zero-note {
  margin-left: auto;
  font-size: 11.5px;
  font-weight: 600;
  color: #78716c;
}

/* Bottom Recycle Staging Capsule (height: 220px, y: 490..710) */
.dsh-capsule {
  height: 220px;
  background: rgba(255, 255, 255, 0.90);
  border: 1.5px solid rgba(24, 24, 23, 0.09);
  border-radius: 20px;
  padding: 14px 20px;
  box-shadow: 0 14px 36px rgba(24, 24, 23, 0.06), inset 0 1px 0 rgba(255, 255, 255, 0.95);
  display: flex;
  flex-direction: column;
}
.dsh-stage.is-dark .dsh-capsule {
  background: rgba(30, 33, 42, 0.92);
  border-color: rgba(255, 255, 255, 0.11);
  box-shadow: 0 14px 36px rgba(0, 0, 0, 0.34);
}
.dsh-cap-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  height: 38px;
}
.dsh-cap-gb {
  font-size: 27px;
  font-weight: 800;
  color: var(--accent);
  letter-spacing: -0.025em;
  font-variant-numeric: tabular-nums;
}

/* Stable 2×2 Spatial Grid — ZERO layout jump when undoing any item! */
.dsh-cap-grid {
  margin-top: 10px;
  height: 76px;
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  column-gap: 10px;
  row-gap: 8px;
  align-content: start;
}
.dsh-cap-empty {
  grid-column: 1 / -1;
  height: 72px;
  border-radius: 13px;
  border: 1.5px dashed rgba(24, 24, 23, 0.13);
  background: rgba(24, 24, 23, 0.018);
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 12.5px;
  font-weight: 600;
  color: #8c867e;
}
.dsh-stage.is-dark .dsh-cap-empty {
  border-color: rgba(255, 255, 255, 0.14);
  background: rgba(255, 255, 255, 0.02);
}
.dsh-cap-chip {
  height: 34px;
  padding: 0 8px 0 12px;
  border-radius: 10px;
  background: #faf6ef;
  border: 1px solid rgba(24, 24, 23, 0.10);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
  font-weight: 700;
  color: #181817;
  font-variant-numeric: tabular-nums;
}
.dsh-stage.is-dark .dsh-cap-chip {
  background: rgba(255, 255, 255, 0.07);
  border-color: rgba(255, 255, 255, 0.11);
  color: #f5f5f4;
}
.dsh-cap-chip-l {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}
.dsh-cap-chip-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  flex-shrink: 0;
}
.dsh-cap-chip-r {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  flex-shrink: 0;
}
.dsh-cap-undo {
  font-size: 11px;
  font-weight: 700;
  padding: 2.5px 8px;
  border-radius: 999px;
  background: rgba(24, 24, 23, 0.075);
  color: #57534e;
}
.dsh-stage.is-dark .dsh-cap-undo {
  background: rgba(255, 255, 255, 0.12);
  color: #d6d3d1;
}

/* In-Place Emerald Undo Slot: stays anchored right where the user clicked! */
.dsh-cap-chip.is-undone {
  background: rgba(15, 157, 118, 0.09);
  border: 1.5px dashed rgba(15, 157, 118, 0.45);
  color: #0b6e52;
}
.dsh-stage.is-dark .dsh-cap-chip.is-undone {
  background: rgba(15, 157, 118, 0.16);
  color: #34d399;
}

.dsh-cap-cta {
  margin-top: auto;
  height: 44px;
  width: 100%;
  border-radius: 999px;
  border: none;
  background: linear-gradient(180deg, var(--accent-light, #f86722) 0%, var(--accent) 100%);
  color: #ffffff;
  font-size: 14px;
  font-weight: 700;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  box-shadow: 0 8px 24px var(--accent-glow), inset 0 1px 0 rgba(255, 255, 255, 0.25);
  font-variant-numeric: tabular-nums;
}
.dsh-cap-cta.is-empty {
  background: #e7e3da;
  color: #8c867e;
  box-shadow: none;
}
.dsh-stage.is-dark .dsh-cap-cta.is-empty {
  background: rgba(255, 255, 255, 0.09);
  color: #78716c;
}

/* Bottom Minimal Chapter Rail */
.dsh-chapter-rail {
  position: absolute;
  left: 50%;
  bottom: 16px;
  transform: translateX(-50%);
  height: 34px;
  padding: 0 16px 0 7px;
  border-radius: 999px;
  background: rgba(255, 255, 255, 0.86);
  border: 1px solid rgba(24, 24, 23, 0.08);
  box-shadow: 0 5px 18px rgba(24, 24, 23, 0.065), inset 0 1px 0 rgba(255, 255, 255, 0.92);
  display: inline-flex;
  align-items: center;
  gap: 9px;
  z-index: 35;
  font-size: 12px;
  color: #57534e;
}
.dsh-stage.is-dark .dsh-chapter-rail {
  background: rgba(28, 31, 39, 0.90);
  border-color: rgba(255, 255, 255, 0.12);
  box-shadow: 0 5px 18px rgba(0, 0, 0, 0.35);
  color: #d6d3d1;
}
.dsh-ch-tag {
  font-size: 10.5px;
  font-weight: 800;
  padding: 2.5px 8.5px;
  border-radius: 999px;
  background: var(--accent);
  color: #ffffff;
}
.dsh-ch-title {
  font-weight: 800;
  color: #181817;
}
.dsh-stage.is-dark .dsh-ch-title { color: #ffffff; }

/* Pointer & Click Ripple */
.dsh-cursor {
  position: absolute;
  left: 0;
  top: 0;
  z-index: 70;
  pointer-events: none;
  transform-origin: 3px 2px;
  filter: drop-shadow(0 5px 10px rgba(0, 0, 0, 0.28));
}
.dsh-ripple {
  position: absolute;
  left: 0;
  top: 0;
  width: 44px;
  height: 44px;
  margin-left: -22px;
  margin-top: -22px;
  border-radius: 50%;
  border: 2.5px solid var(--accent);
  background: var(--accent-soft);
  z-index: 65;
  pointer-events: none;
}
.dsh-ripple.is-emerald {
  border-color: #0f9d76;
  background: rgba(15, 157, 118, 0.14);
}
`;
