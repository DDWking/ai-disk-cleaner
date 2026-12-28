import { computeSplashFrame, paintLogoSplash } from './logoSplash.js';
import { ACCENT_THEMES, C_ARCS, OFFER_IDS, ADOBE_DRILLDOWN, AI_QA } from './data.js';
import { computeLivingState, easeOutCubic, lerp } from './timeline.js';
import { paintStudioBackdrop, paintLivingRing, paintForegroundFx } from './ringRenderer.js';
import { SCENE_CSS } from './styles.js';

const SVG_MINI_LOGO = `<svg width="20" height="20" viewBox="0 0 24 24" fill="none"><circle cx="12" cy="12" r="7.5" stroke="currentColor" stroke-width="3.6" stroke-dasharray="36 12" stroke-dashoffset="-4"/><path d="M12 12L17.4 4.2A9.5 9.5 0 0 1 20.6 7.8Z" fill="var(--accent)"/></svg>`;
const SVG_SHIELD = `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/><path d="m9 12 2 2 4-4"/></svg>`;
const SVG_SPARKLE = `<svg width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2l2.4 6.6L21 11l-6.6 2.4L12 20l-2.4-6.6L3 11l6.6-2.4L12 2z"/></svg>`;
const SVG_RESTORE = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/></svg>`;
const SVG_TRASH = `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/></svg>`;
const SVG_CURSOR = `<svg width="26" height="28" viewBox="0 0 26 28" fill="none"><path d="M3 2L22 14.5L13.4 16.2L9.2 24.5L3 2Z" fill="#181817" stroke="#ffffff" stroke-width="2" stroke-linejoin="round"/></svg>`;

function buildStageHtml() {
  return `
    <!-- Minimal Floating Ceramic Top Bar -->
    <div class="dsh-topbar" data-el="topbar">
      <div class="dsh-tb-brand">
        <span class="dsh-brand-mark">${SVG_MINI_LOGO}</span>
        <span class="dsh-brand-title">大扫货</span>
        <span class="dsh-ai-live">
          <span class="dsh-pulse-dot" data-el="aiDot"></span>
          <span data-el="aiStatusChip">空间大脑就绪 · MFT 42.8 万项</span>
        </span>
      </div>

      <div class="dsh-drive-switcher">
        <div class="dsh-drive-pill is-active" data-el="pillC">
          <span class="dsh-dot" style="background:#f25408" data-el="dotC"></span>
          <span data-el="labelC">C: 系统盘 · 86%</span>
        </div>
        <div class="dsh-drive-pill" data-el="pillD">
          <span class="dsh-dot" style="background:#0f9d76"></span>
          <span>D: 数据盘 · 53%</span>
        </div>
      </div>

      <div class="dsh-tb-right">
        <div class="dsh-safe-chip">${SVG_SHIELD}<span>0 预选 · 仅移入回收站 · 可唤回</span></div>
        <div class="dsh-win-btns">
          <svg width="11" height="11" viewBox="0 0 12 12"><line x1="1" y1="6" x2="11" y2="6" stroke="currentColor" stroke-width="1.3"/></svg>
          <svg width="11" height="11" viewBox="0 0 12 12"><rect x="1.5" y="1.5" width="9" height="9" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.3"/></svg>
          <svg width="11" height="11" viewBox="0 0 12 12"><line x1="2" y1="2" x2="10" y2="10" stroke="currentColor" stroke-width="1.4"/><line x1="10" y1="2" x2="2" y2="10" stroke="currentColor" stroke-width="1.4"/></svg>
        </div>
      </div>
    </div>

    <!-- Startup Telemetry -->
    <div class="dsh-splash-meta" data-el="splashMeta">
      <div class="dsh-splash-title">
        <span>大扫货</span>
        <span class="dsh-splash-tag">DASHAOHUO</span>
      </div>
      <div class="dsh-splash-sub" data-el="splashSub">正在唤醒空间感知 · C:\\$MFT 主文件表 0 项</div>
      <div class="dsh-splash-bar"><div class="dsh-splash-bar-fill" data-el="splashBarFill" style="width:0%"></div></div>
    </div>

    <!-- Living Ring Core Readout (Always glides organically inside the porcelain lens!) -->
    <div class="dsh-core-readout" data-el="coreReadout">
      <div class="dsh-core-eyebrow" data-el="coreEyebrow">C: 系统盘</div>
      <div class="dsh-core-big" data-el="coreBig">86%</div>
      <div class="dsh-core-sub" data-el="coreSub">仅余 70.8 / 512 GB</div>
      <div class="dsh-core-pill warn" data-el="corePill">空间偏紧</div>
    </div>

    <!-- Floating Adobe Radial Drilldown Card (Connected via Foreground FX Filament!) -->
    <div class="dsh-drill-float" data-el="drillFloat" style="display:none">
      <div style="display:flex;align-items:baseline;justify-content:space-between">
        <span style="font-size:16.5px;font-weight:800">${ADOBE_DRILLDOWN.title}</span>
        <span style="font-size:21px;font-weight:800;color:var(--accent);font-variant-numeric:tabular-nums">${ADOBE_DRILLDOWN.gb.toFixed(1)} GB</span>
      </div>
      <div style="font-size:11px;color:#78716c;margin-top:3px;font-family:Consolas,monospace">${ADOBE_DRILLDOWN.path}</div>
      <div style="margin-top:9px;display:flex;gap:6px">
        <span class="dsh-ev-chip">184 天未读取</span>
        <span class="dsh-ev-chip">可自动重建</span>
        <span class="dsh-ev-chip">3,412 碎片</span>
      </div>
      ${ADOBE_DRILLDOWN.children
        .map(
          (c, i) => `
        <div class="dsh-drill-row">
          <div class="dsh-drill-rhead"><span>${c.name}</span><span>${c.gb.toFixed(1)} GB</span></div>
          <div class="dsh-mini-track"><div class="dsh-mini-fill" data-el="drillBar${i}" style="width:0%"></div></div>
        </div>`,
        )
        .join('')}
    </div>

    <!-- Centered Ring Bottom AI Voice & Action Dock -->
    <div class="dsh-center-dock" data-el="centerDock">
      <div class="dsh-voice-bubble" data-el="voiceBubble">
        <span style="color:var(--accent);display:inline-flex">${SVG_SPARKLE}</span>
        <span data-el="voiceText">C 盘已经用了 86%，有点喘不过气了，需要我帮你看看哪里能轻松腾出空间吗？</span>
      </div>

      <!-- Explore CTA -->
      <div class="dsh-cta-row" data-el="dockExploreCta">
        <button class="dsh-btn-vermilion">${SVG_SPARKLE}<span>让 AI 帮我看看哪里能腾空间</span></button>
      </div>

      <!-- In-Ring Satellite Confirmation CTA (Act 5a) -->
      <div class="dsh-cta-row" data-el="dockConfirmCta" style="display:none">
        <button class="dsh-btn-outline">返回继续调整</button>
        <button class="dsh-btn-vermilion">${SVG_TRASH}<span>确认安全移入回收站 · 99.0 GB (3 项)</span></button>
      </div>

      <!-- Space Freed Restore CTA (Act 5b) -->
      <div class="dsh-cta-row" data-el="dockResultCta" style="display:none">
        <button class="dsh-btn-outline" style="border-color:currentColor">${SVG_RESTORE}<span>一键唤回刚清理的 3 项</span></button>
        <button class="dsh-btn-outline">打开系统回收站</button>
        <button class="dsh-btn-ink">继续探索其他盘</button>
      </div>
    </div>

    <!-- ACT 4: Left Living Ring Context Header & Upgraded Live Relief Meter -->
    <div class="dsh-left-context" data-el="leftContext" style="display:none">
      <div class="dsh-left-title">
        <span style="color:var(--accent);display:inline-flex">${SVG_SPARKLE}</span>
        <span>AI 正在为你逐项递出建议</span>
      </div>
      <div class="dsh-left-sub">
        <span>每亲手纳入一项，对应扇区即脱离圆环进入胶囊</span>
        <span class="dsh-shield-badge">${SVG_SHIELD} 微信 52.8 GB 已护住</span>
      </div>
    </div>

    <div class="dsh-left-footer" data-el="leftFooter" style="display:none">
      <div class="dsh-lf-top">
        <div>
          <span style="font-size:11px;font-weight:700;color:#78716c">实时圆环减负预览 · </span>
          <span style="font-size:13.5px;font-weight:800" data-el="projText">占用 86% → 选定释放后 86%</span>
        </div>
        <div style="font-size:16px;font-weight:800;color:#0f9d76" data-el="projFree">+0.0 GB</div>
      </div>
      <div class="dsh-lf-bar">
        <div class="dsh-lf-used" data-el="lfUsed" style="width:86.2%"></div>
        <div class="dsh-lf-reclaim" data-el="lfReclaim" style="width:0%"></div>
      </div>
      <div class="dsh-lf-scale">
        <span data-el="lfLeftNote">已用 441.2 GB / 512 GB</span>
        <span data-el="lfRightNote">预计可用 70.8 GB</span>
      </div>
    </div>

    <!-- ACT 4: Right Proactive Offer Stage -->
    <div class="dsh-offer-col" data-el="offerCol" style="display:none">
      <div class="dsh-queue-strip">
        <div class="dsh-q-head">
          <span>待商量对象总览（共 4 项 · 可随时切回任意项）</span>
          <span style="color:#0b6e52">● 默认 0 预选 · 绝不自动删除</span>
        </div>
        <div class="dsh-q-pills" data-el="queuePills"></div>
      </div>

      <div class="dsh-offer-card">
        <div class="dsh-offer-body" data-el="offerBody">
          <div class="dsh-offer-voice">
            <span style="color:var(--accent);display:inline-flex;flex-shrink:0">${SVG_SPARKLE}</span>
            <span data-el="offerVoice">先递给你最轻松的一块缓存...</span>
          </div>

          <div class="dsh-offer-main">
            <div>
              <div>
                <span class="dsh-offer-name" data-el="offerName">Adobe 媒体缓存</span>
                <span class="dsh-risk-chip clean" data-el="offerRisk">建议清理</span>
              </div>
              <div class="dsh-offer-path" data-el="offerPath">AppData\\Roaming\\Adobe\\Common</div>
            </div>
            <div class="dsh-offer-size" data-el="offerSize">41.2 GB</div>
          </div>

          <div class="dsh-offer-reason" data-el="offerReason"></div>
          <div class="dsh-ev-chips" data-el="offerEvChips"></div>

          <div class="dsh-inline-qa" data-el="inlineQa" style="display:none">
            <div class="dsh-inline-q">你追问：「${AI_QA.question}」</div>
            <div><span data-el="inlineQaAns"></span><span class="dsh-qa-caret" data-el="qaCaret"></span></div>
          </div>

          <div class="dsh-offer-actions">
            <button class="dsh-act-primary" data-el="btnOfferInclude">纳入清理</button>
            <button class="dsh-act-sec" data-el="btnOfferKeep">先保留</button>
            <button class="dsh-act-ai" data-el="btnOfferAsk">追问 AI</button>
            <span class="dsh-zero-note" data-el="offerDecisionNote">默认未勾选 · 由你拍板</span>
          </div>
        </div>
      </div>

      <div class="dsh-capsule" data-el="capsule">
        <div class="dsh-cap-head">
          <div>
            <div style="font-size:12.5px;font-weight:800">安全回收胶囊（仅移入 Windows 回收站）</div>
            <div style="font-size:11.5px;color:#78716c;margin-top:2px" data-el="capSub">默认 0 预选 · 点击上方「纳入清理」后对应扇区飞入此处</div>
          </div>
          <div class="dsh-cap-gb" data-el="capGb">0.0 GB</div>
        </div>

        <div class="dsh-cap-grid" data-el="capGrid"></div>

        <button class="dsh-cap-cta is-empty" data-el="capCta">
          ${SVG_TRASH}
          <span data-el="capCtaText">请先亲手选定要清理的项目</span>
        </button>
      </div>
    </div>

    <!-- Bottom Minimal Chapter Guide -->
    <div class="dsh-chapter-rail" data-el="chapterRail">
      <span class="dsh-ch-tag" data-el="chTag">01</span>
      <span class="dsh-ch-title" data-el="chTitle">唤醒扫盘</span>
      <span style="opacity:0.35">·</span>
      <span data-el="chDesc">橙叶扫圈同步读取 42.8 万项 MFT 索引</span>
    </div>

    <!-- Choreographed Pointer & Ripple -->
    <div class="dsh-ripple" data-el="ripple" style="display:none"></div>
    <div class="dsh-cursor" data-el="cursor">${SVG_CURSOR}</div>
  `;
}

export default function ({ root, width, height, pixelRatio = 1 }) {
  root.style.margin = '0';
  root.style.overflow = 'hidden';

  const styleEl = document.createElement('style');
  styleEl.textContent = SCENE_CSS;
  root.append(styleEl);

  const stage = document.createElement('div');
  stage.className = 'dsh-stage';

  // 1. Main Living Ring + Studio Backdrop Canvas (z-index: 10)
  const mainCanvas = document.createElement('canvas');
  mainCanvas.className = 'dsh-canvas dsh-canvas-main';
  mainCanvas.width = Math.round(width * pixelRatio);
  mainCanvas.height = Math.round(height * pixelRatio);
  const mainCtx = mainCanvas.getContext('2d');

  // 2. Foreground Neural Tether & Particle Stream FX Canvas (z-index: 32 — crisp & unclipped!)
  const fxCanvas = document.createElement('canvas');
  fxCanvas.className = 'dsh-canvas dsh-canvas-fx';
  fxCanvas.width = Math.round(width * pixelRatio);
  fxCanvas.height = Math.round(height * pixelRatio);
  const fxCtx = fxCanvas.getContext('2d');

  // 3. Top Startup Logo Canvas (exact unmodified src/logoSplash.js for 0%->100% sweep!)
  const splashCanvas = document.createElement('canvas');
  splashCanvas.className = 'dsh-canvas dsh-canvas-splash';
  splashCanvas.width = Math.round(width * pixelRatio);
  splashCanvas.height = Math.round(height * pixelRatio);
  const splashCtx = splashCanvas.getContext('2d');

  const uiMount = document.createElement('div');
  uiMount.innerHTML = buildStageHtml();

  stage.append(mainCanvas);
  while (uiMount.firstChild) {
    stage.append(uiMount.firstChild);
  }
  stage.append(fxCanvas);
  stage.append(splashCanvas);
  root.append(stage);

  const el = {};
  stage.querySelectorAll('[data-el]').forEach((node) => {
    el[node.getAttribute('data-el')] = node;
  });

  return {
    prepareFrame(time, values = {}) {
      const initialHold = values.initialHold ?? 0.16;
      const sweepDuration = values.sweepDuration ?? 2.0;
      const sweepGamma = values.sweepGamma ?? 0.74;
      const logoScale = values.logoScale ?? 1.25;
      const backdrop = values.backdrop ?? 'ceramic';
      const accentKey = values.accentStyle ?? 'vermilion';
      const showCursor = values.showCursor ?? true;
      const showChapterPill = values.showChapterPill ?? true;

      const theme = ACCENT_THEMES[accentKey] || ACCENT_THEMES.vermilion;
      stage.style.setProperty('--accent', theme.main);
      stage.style.setProperty('--accent-light', theme.light);
      stage.style.setProperty('--accent-soft', theme.soft);
      stage.style.setProperty('--accent-border', theme.border);
      stage.style.setProperty('--accent-glow', theme.glow);
      stage.classList.toggle('is-dark', backdrop === 'dark');

      const st = computeLivingState(time, values);

      // 1. Paint Studio Backdrop + Sculpted Living Ring on Main Canvas
      mainCtx.save();
      mainCtx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
      mainCtx.clearRect(0, 0, width, height);
      paintStudioBackdrop(mainCtx, width, height, backdrop, st, theme);
      paintLivingRing(mainCtx, st, theme, backdrop, logoScale);
      mainCtx.restore();

      // 2. Paint Unclipped Neural Tethers, Port Sockets & Particle Comets on Foreground FX Canvas
      fxCtx.save();
      fxCtx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
      fxCtx.clearRect(0, 0, width, height);
      paintForegroundFx(fxCtx, st, theme, backdrop);
      fxCtx.restore();

      // 3. Paint Unmodified src/logoSplash.js on Top Canvas during 0%->100% & Seamless Handoff!
      splashCtx.save();
      splashCtx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
      splashCtx.clearRect(0, 0, width, height);
      if (st.splashAlpha > 0.002) {
        const rawFrame = computeSplashFrame(time, { initialHold, sweepDuration, sweepGamma });
        const handoffFrame = {
          ...rawFrame,
          badgeAlpha: rawFrame.badgeAlpha * st.splashAlpha,
        };
        paintLogoSplash(splashCtx, 640, 368, handoffFrame, logoScale, st.splashAlpha);
      }
      splashCtx.restore();

      // 4. Startup Telemetry + Hairline Scan Progress Bar
      el.splashMeta.style.display = st.splashMetaAlpha > 0.005 ? 'block' : 'none';
      el.splashMeta.style.opacity = st.splashMetaAlpha.toFixed(4);
      el.splashSub.textContent =
        st.scanProg >= 0.999
          ? `空间感知已就绪 · MFT 428,910 项（0.68s）`
          : `正在唤醒空间感知 · 读取 C:\\$MFT 主文件表 ${st.mftCount.toLocaleString('en-US')} 项 · ${st.mftElapsedSec}s`;
      el.splashBarFill.style.width = `${(st.scanProg * 100).toFixed(1)}%`;

      // 5. Floating Top Chrome
      el.topbar.style.opacity = st.chromeRevealT.toFixed(4);
      el.topbar.style.transform = `translateY(${((1 - st.chromeRevealT) * -10).toFixed(1)}px)`;

      el.pillC.classList.toggle('is-active', st.activeDrive === 'C');
      el.pillD.classList.toggle('is-active', st.activeDrive === 'D');
      const liveCPct = Math.round(st.currentUsedPct);
      el.labelC.textContent = `C: 系统盘 · ${liveCPct}%`;
      el.dotC.style.background = st.exhaleT > 0.45 ? '#0f9d76' : theme.main;

      const aiDotScale = st.aiThinkingActive ? 1 + st.thinkPulse * 0.28 : 1 + st.breath * 0.12;
      el.aiDot.style.transform = `scale(${aiDotScale.toFixed(3)})`;
      el.aiDot.style.background = st.celebrationT > 0.2 ? '#0f9d76' : theme.main;

      if (st.aiThinkingActive) {
        el.aiStatusChip.textContent = 'AI 大脑正在深度感知扇区特征...';
      } else if (st.offerStageT > 0.1) {
        el.aiStatusChip.textContent = 'AI 主动递出模式 · 0 预选等待你确认';
      } else if (st.isReleasing) {
        el.aiStatusChip.textContent = '正在安全移入回收站...';
      } else if (st.celebrationT > 0.2) {
        el.aiStatusChip.textContent = '已腾出 99.0 GB · 随时可一键唤回';
      } else {
        el.aiStatusChip.textContent = '空间大脑在线 · 随时听候';
      }

      // 6. Living Ring Core Readout (Always glides & scales organically inside the porcelain lens!)
      const coreAlpha = easeOutCubic(Math.max(0, (st.bloomT - 0.35) / 0.65));
      const coreScale = Math.max(0.58, Math.min(1, st.coreDiscR / 106));
      el.coreReadout.style.display = coreAlpha > 0.01 ? 'block' : 'none';
      el.coreReadout.style.opacity = coreAlpha.toFixed(4);
      el.coreReadout.style.left = `${st.ringCx.toFixed(1)}px`;
      el.coreReadout.style.top = `${st.ringCy.toFixed(1)}px`;
      el.coreReadout.style.transform = `translate(-50%, -50%) scale(${coreScale.toFixed(3)})`;

      if (st.driveDT > 0.5) {
        el.coreEyebrow.textContent = 'D: 数据盘';
        el.coreBig.textContent = '53%';
        el.coreBig.style.color = '#0d9488';
        el.coreSub.textContent = '剩余 482 / 1024 GB';
        el.corePill.textContent = '空间宽裕';
        el.corePill.className = 'dsh-core-pill healthy';
      } else if (st.aiThinkingActive) {
        el.coreEyebrow.textContent = 'AI 正在感知';
        el.coreBig.textContent = `${Math.round(st.aiScanSweepT * 100)}%`;
        el.coreBig.style.color = theme.main;
        el.coreSub.textContent =
          st.aiScanSweepT < 0.45
            ? '核验访问时间与碎片'
            : st.aiScanSweepT < 0.85
              ? '识别可再生缓存特征'
              : '护住微信 52.8 GB 隐私';
        el.corePill.textContent = st.aiScanDoneT > 0.4 ? '找到 4 项建议' : '本地证据分析';
        el.corePill.className = 'dsh-core-pill ai';
      } else if (st.offerStageT > 0.15) {
        el.coreEyebrow.textContent = '已亲手纳入';
        el.coreBig.textContent = `${st.selectedGb.toFixed(1)}G`;
        el.coreBig.style.color = st.selectedGb > 0.1 ? theme.main : 'inherit';
        el.coreSub.textContent = `已选 ${st.selectedIds.length} 项 · 0 预选`;
        el.corePill.textContent = st.selectedIds.length === 0 ? '等你拍板' : '移入回收站';
        el.corePill.className = st.selectedIds.length === 0 ? 'dsh-core-pill ai' : 'dsh-core-pill warn';
      } else if (st.confirmBarT > 0.15) {
        el.coreEyebrow.textContent = '待移入回收站';
        el.coreBig.textContent = '99.0G';
        el.coreBig.style.color = theme.main;
        el.coreSub.textContent = '3 个扇区已脱离就绪';
        el.corePill.textContent = '等待你最终确认';
        el.corePill.className = 'dsh-core-pill warn';
      } else if (st.isReleasing) {
        el.coreEyebrow.textContent = '正在轻盈释放';
        el.coreBig.textContent = `${st.freedDisplayGb.toFixed(1)}G`;
        el.coreBig.style.color = theme.main;
        el.coreSub.textContent = '安全移入回收站中...';
        el.corePill.textContent = '保留原路径索引';
        el.corePill.className = 'dsh-core-pill ai';
      } else if (st.celebrationT > 0.05) {
        el.coreEyebrow.textContent = '已安全释放';
        el.coreBig.textContent = '99.0G';
        el.coreBig.style.color = '#0f9d76';
        el.coreSub.textContent = `C 盘剩余 ${st.currentFreeGb.toFixed(1)} GB (${Math.round(st.currentUsedPct)}%)`;
        el.corePill.textContent = '圆环已恢复舒展';
        el.corePill.className = 'dsh-core-pill healthy';
      } else {
        el.coreEyebrow.textContent = 'C: 系统盘';
        el.coreBig.textContent = '86%';
        el.coreBig.style.color = 'inherit';
        el.coreSub.textContent = '仅余 70.8 / 512 GB';
        el.corePill.textContent = '空间偏紧';
        el.corePill.className = 'dsh-core-pill warn';
      }

      // 7. Floating Adobe Drilldown Card + Live Bar Fill Animation
      if (st.drillT > 0.02) {
        el.drillFloat.style.display = 'block';
        el.drillFloat.style.opacity = st.drillT.toFixed(4);
        el.drillFloat.style.transform = `translateX(${((1 - st.drillT) * 22).toFixed(1)}px)`;
        ADOBE_DRILLDOWN.children.forEach((c, i) => {
          const bar = el[`drillBar${i}`];
          if (bar) bar.style.width = `${(c.pct * st.drillBarT).toFixed(1)}%`;
        });
      } else {
        el.drillFloat.style.display = 'none';
      }

      // 8. Bottom Centered AI Voice & CTA Dock (Shown whenever ring is centered after bloom)
      const centerDockAlpha =
        easeOutCubic(Math.max(0, (st.bloomT - 0.55) / 0.45)) * (1 - st.stageModeShift);
      if (centerDockAlpha > 0.01) {
        el.centerDock.style.display = 'flex';
        el.centerDock.style.opacity = centerDockAlpha.toFixed(4);
        el.centerDock.style.transform = `translate(-50%, ${((1 - centerDockAlpha) * 14).toFixed(1)}px)`;

        if (st.driveDT > 0.5) {
          el.voiceText.textContent = 'D 盘还有 482 GB 宽裕空间，主要存着你的剪辑工程和游戏库，目前很从容。';
        } else if (st.drillT > 0.2) {
          el.voiceText.textContent = '你看，Adobe 媒体缓存占了 41.2 GB 且半年未读——要让我顺手把整个 C 盘都诊断一遍吗？';
        } else if (st.aiThinkingActive) {
          el.voiceText.textContent =
            st.aiScanDoneT > 0.35
              ? '看明白了！找到 4 处值得商量的空间（至多 123.6 GB），微信 52.8 GB 我已主动为你护住。'
              : '我正在逐个扇区核对访问时间与文件结构，马上把最清晰、最放心的建议递给你...';
        } else if (st.confirmBarT > 0.1) {
          el.voiceText.textContent = '这 3 个扇区共 99.0 GB 已悬浮剥离就绪，只会移入 Windows 回收站，随时可一键唤回。';
        } else if (st.isReleasing) {
          el.voiceText.textContent = '正在将选定的 3 项轻盈移入回收站，同时完整保留原路径恢复索引...';
        } else if (st.celebrationT > 0.05) {
          el.voiceText.textContent = '轻松多了！已为你腾出 99.0 GB，微信 52.8 GB 零触碰，回收站里的 3 项随时可以一键唤回。';
        } else {
          el.voiceText.textContent = 'C 盘已经用了 86%，有点喘不过气了，需要我帮你看看哪里能轻松腾出空间吗？';
        }

        const showExploreBtn =
          !st.aiThinkingActive && st.confirmBarT <= 0.1 && !st.isReleasing && st.celebrationT <= 0.05;
        el.dockExploreCta.style.display = showExploreBtn ? 'flex' : 'none';
        el.dockConfirmCta.style.display = st.confirmBarT > 0.1 ? 'flex' : 'none';
        el.dockResultCta.style.display = st.celebrationT > 0.1 ? 'flex' : 'none';
      } else {
        el.centerDock.style.display = 'none';
      }

      // 9. ACT 4: Living Left Ring Context + Live Relief Gauge + Right Proactive Offer Stage
      if (st.offerStageT > 0.01) {
        el.leftContext.style.display = 'block';
        el.leftContext.style.opacity = st.offerStageT.toFixed(4);
        el.leftFooter.style.display = 'flex';
        el.leftFooter.style.opacity = st.offerStageT.toFixed(4);

        const remainingUsedGb = 441.2 - st.selectedGb;
        const projectedPct = Math.round((remainingUsedGb / 512) * 100);
        const projectedFreeGb = 70.8 + st.selectedGb;
        el.projText.textContent = `占用 86% → 选定释放后 ${projectedPct}%`;
        el.projFree.textContent = `+${st.selectedGb.toFixed(1)} GB`;
        el.lfUsed.style.width = `${((remainingUsedGb / 512) * 100).toFixed(2)}%`;
        el.lfReclaim.style.width = `${((st.selectedGb / 512) * 100).toFixed(2)}%`;
        el.lfLeftNote.textContent = `释放后已用 ${remainingUsedGb.toFixed(1)} GB / 512 GB`;
        el.lfRightNote.textContent = `预计剩余可用 ${projectedFreeGb.toFixed(1)} GB`;

        el.offerCol.style.display = 'flex';
        el.offerCol.style.opacity = st.offerStageT.toFixed(4);
        el.offerCol.style.transform = `translateX(${((1 - st.offerStageT) * 24).toFixed(1)}px)`;

        // Queue overview pills
        el.queuePills.innerHTML = OFFER_IDS.map((id) => {
          const arc = C_ARCS.find((a) => a.id === id);
          const s = st.itemStates[id];
          const isFocus = st.activeOfferId === id;
          const cls =
            s === 'included'
              ? 'is-included'
              : s === 'kept'
                ? 'is-kept'
                : isFocus
                  ? 'is-focus'
                  : '';
          const icon = s === 'included' ? '✓ ' : s === 'kept' ? '↺ 保留 ' : isFocus ? '● ' : '';
          return `<div class="dsh-q-pill ${cls}"><span>${icon}${arc.shortName}</span><span>${arc.gb.toFixed(1)}G</span></div>`;
        }).join('');

        // Hero Proactive Offer Card content + crisp entrance micro-settle on item switch
        el.offerBody.style.opacity = lerp(0.55, 1, st.offerCardEnterT).toFixed(3);
        el.offerBody.style.transform = `translateY(${((1 - st.offerCardEnterT) * 7).toFixed(1)}px)`;

        const curArc = C_ARCS.find((a) => a.id === st.activeOfferId);
        const curState = st.itemStates[curArc.id];
        el.offerVoice.textContent = curArc.aiVoice;
        el.offerName.textContent = curArc.name;
        el.offerRisk.textContent = curArc.riskLabel;
        el.offerRisk.className = `dsh-risk-chip ${curArc.risk}`;
        el.offerPath.textContent = curArc.path;
        el.offerSize.textContent = `${curArc.gb.toFixed(1)} GB`;
        el.offerReason.textContent = curArc.reason;
        el.offerEvChips.innerHTML = curArc.evidence.map((e) => `<span class="dsh-ev-chip">${e}</span>`).join('');

        // Inline Q&A inside Downloads Offer Card
        if (curArc.id === 'downloads' && st.qaOpenT > 0.02) {
          el.inlineQa.style.display = 'block';
          el.inlineQa.style.opacity = st.qaOpenT.toFixed(4);
          el.offerEvChips.style.display = 'none';
          const chars = Math.max(1, Math.round(st.qaStreamT * AI_QA.answer.length));
          el.inlineQaAns.textContent = AI_QA.answer.slice(0, chars);
          const isStreaming = st.qaStreamT < 0.99;
          el.qaCaret.style.display = isStreaming ? 'inline-block' : 'none';
          el.qaCaret.style.opacity = isStreaming ? (Math.sin(st.t * 16) > 0 ? '1' : '0.25') : '0';
        } else {
          el.inlineQa.style.display = 'none';
          el.offerEvChips.style.display = 'flex';
        }

        el.btnOfferInclude.classList.toggle('is-done', curState === 'included');
        el.btnOfferInclude.textContent = curState === 'included' ? '✓ 已纳入清理' : '纳入清理';
        el.offerDecisionNote.textContent =
          curState === 'included' ? '已脱离圆环放入下方胶囊' : '默认未勾选 · 由你拍板';

        // Recycle Staging Capsule — Stable 2×2 Spatial Grid (Zero layout jump on undo!)
        const selCount = st.selectedIds.length;
        el.capGb.textContent = `${st.selectedGb.toFixed(1)} GB`;
        el.capsule.style.borderColor =
          st.capsulePulseT > 0.05
            ? `rgba(${theme.rgb}, ${(0.12 + st.capsulePulseT * 0.42).toFixed(3)})`
            : st.undoToastT > 0.05
              ? `rgba(15, 157, 118, ${(0.14 + st.undoToastT * 0.36).toFixed(3)})`
              : '';

        if (st.devcacheUndone) {
          el.capSub.innerHTML = `<span style="color:#0b6e52;font-weight:700">↺ 已将「开发包缓存 24.6G」放回圆环保留 · 当前选定 ${selCount} 项</span>`;
        } else if (selCount === 0) {
          el.capSub.textContent = '默认 0 预选 · 点击上方「纳入清理」后对应扇区飞入此处';
        } else {
          el.capSub.textContent = `已亲手选定 ${selCount} 项 · 点任意一项「× 撤回」即可放回圆环`;
        }

        if (selCount === 0 && !st.devcacheUndone) {
          el.capGrid.innerHTML = `<div class="dsh-cap-empty">胶囊目前为空 · 默认 0 预选 · 所有空间决定权都在你手里</div>`;
          el.capCta.classList.add('is-empty');
          el.capCtaText.textContent = '请先亲手选定要清理的项目';
        } else {
          // Render in canonical OFFER_IDS order so Cell 3 (devcache) NEVER shifts under the cursor!
          const slotIds = OFFER_IDS.filter(
            (id) => st.itemStates[id] === 'included' || (id === 'devcache' && st.devcacheUndone),
          );
          el.capGrid.innerHTML = slotIds
            .map((id) => {
              const a = C_ARCS.find((x) => x.id === id);
              if (id === 'devcache' && st.devcacheUndone) {
                return `<div class="dsh-cap-chip is-undone">
                  <span class="dsh-cap-chip-l"><span>↺ ${a.shortName}</span></span>
                  <span class="dsh-cap-chip-r"><span>已放回圆环保留</span></span>
                </div>`;
              }
              return `<div class="dsh-cap-chip">
                <span class="dsh-cap-chip-l"><span class="dsh-cap-chip-dot" style="background:${a.aiColor}"></span><span>${a.shortName}</span></span>
                <span class="dsh-cap-chip-r"><span style="color:var(--accent)">${a.gb.toFixed(1)}G</span><span class="dsh-cap-undo">× 撤回</span></span>
              </div>`;
            })
            .join('');
          el.capCta.classList.remove('is-empty');
          el.capCtaText.textContent = `安全移入回收站 · ${st.selectedGb.toFixed(1)} GB (${selCount} 项)`;
        }
      } else {
        el.leftContext.style.display = 'none';
        el.leftFooter.style.display = 'none';
        el.offerCol.style.display = 'none';
      }

      // 10. Bottom Chapter Guide Pill
      if (showChapterPill) {
        el.chapterRail.style.display = 'inline-flex';
        el.chTag.textContent = st.chapter.tag;
        el.chTitle.textContent = st.chapter.title;
        el.chDesc.textContent = st.chapter.desc;
      } else {
        el.chapterRail.style.display = 'none';
      }

      // 11. Pointer & Ripple (Supports vermilion include + emerald undo click feedback!)
      if (showCursor && st.cursor.opacity > 0.01) {
        el.cursor.style.display = 'block';
        el.cursor.style.opacity = st.cursor.opacity.toFixed(4);
        const cs = 1 - st.cursor.press * 0.16;
        el.cursor.style.transform = `translate(${st.cursor.x.toFixed(1)}px, ${st.cursor.y.toFixed(1)}px) scale(${cs.toFixed(3)})`;
      } else {
        el.cursor.style.display = 'none';
      }

      if (showCursor && st.cursor.rippleT >= 0 && st.cursor.rippleT <= 1) {
        el.ripple.style.display = 'block';
        el.ripple.classList.toggle('is-emerald', st.cursor.rippleColor === 'emerald');
        const rs = lerp(0.35, 1.48, easeOutCubic(st.cursor.rippleT));
        const ra = (1 - st.cursor.rippleT) * 0.88;
        el.ripple.style.opacity = ra.toFixed(4);
        el.ripple.style.transform = `translate(${st.cursor.rippleX.toFixed(1)}px, ${st.cursor.rippleY.toFixed(1)}px) scale(${rs.toFixed(3)})`;
      } else {
        el.ripple.style.display = 'none';
      }
    },

    dispose() {
      stage.remove();
      styleEl.remove();
    },
  };
}
