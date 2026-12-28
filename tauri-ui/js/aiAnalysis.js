import { analysisApi as api } from './bridge.js';
import {
  DESKTOP_CY,
  evidenceFailedShortMessage,
  formatScanTotal,
  isEvidenceFailedForScan,
  isEvidenceReadyForScan,
  rootDisplayLabel,
  tailAttach,
  tailBasePts,
} from './flow.js';
import { CX, SEAM } from './demo/layout.js';
import { D2R, clamp01, lerp } from './demo/kit.js';
import { renderAnalysis, sortCards, questions, emptyPlan } from './aiPanel.js';
import { createReviewOrb } from './aiOrb.js';

const pausable = ['preparing', 'running', 'refining', 'saving'];
const paused = phase => phase === 'pausing' || phase === 'paused';
const terminal = phase => ['published', 'cancelled', 'invalidated'].includes(phase);
const message = err => typeof err === 'string' ? err : '无法完成操作，请重新核对扫描和配置';

const MAX_AUTO_RETRY_ROUNDS = 2;
const TICKET_TTL_SEC = 300;
const CONFIRM_GROW_DUR = 0.24;
const STALE_DRIVE_NOTICE = '这个盘变过了，重新扫描一下';

function emptyAutoRetry() {
  return {
    roundsUsed: 0,
    maxRounds: MAX_AUTO_RETRY_ROUNDS,
    state: 'idle', // 'idle' | 'scheduled' | 'retrying' | 'abandoning' | 'paused' | 'stopped'
    timer: null,
    abandoned: false,
  };
}

function isScanInvalidatedError(err) {
  const text = typeof err === 'string' ? err : String(err?.message || '');
  return text.includes('本次扫描已失效')
    || text.includes('扫描已失效')
    || text.includes('扫描快照已失效')
    || text.includes('扫描根或保护范围已变化');
}

function outCubic(u) {
  const c = clamp01(u);
  return 1 - Math.pow(1 - c, 3);
}

function springPop(age) {
  if (age <= 0) return 0.88;
  const s = 1 - Math.exp(-7.5 * age) * Math.cos(2 * Math.PI * 2.6 * age);
  return 0.88 + 0.12 * s;
}

function truncateToFit(text, maxW, measure, size, weight) {
  if (!text || measure(text, size, weight) <= maxW) return text;
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (measure(`${text.slice(0, mid)}…`, size, weight) <= maxW) lo = mid;
    else hi = mid - 1;
  }
  return lo > 0 ? `${text.slice(0, lo)}…` : '…';
}

export function createAiAnalysis({
  configStore,
  scan,
  flow,
  bridgeState = null,
  renderNow,
  isSwitching,
  openSettings,
  onScanInvalidated = null,
}) {
  const panel = document.getElementById('ai-result');
  const bar = document.getElementById('ai-control');
  const notice = document.getElementById('ai-notice');
  let session, noticeTimer, layoutKey;
  let lastReadyBubbleRect = null;
  const orb = createReviewOrb(panel, togglePlan);
  let generation = 0;

  function notify(text) {
    clearTimeout(noticeTimer);
    notice.hidden = !text;
    notice.textContent = text;
    if (text) noticeTimer = setTimeout(() => { notice.hidden = true; }, 3800);
  }
  function guide() { notify('请先填写 API 密钥和模型，保存后再开始分析'); }

  function cancelAutoRetryTimer(s) {
    if (!s?.autoRetry) return;
    if (s.autoRetry.timer != null) {
      clearTimeout(s.autoRetry.timer);
      s.autoRetry.timer = null;
    }
  }
  function stopAutoRetry(s) {
    if (!s?.autoRetry) return;
    cancelAutoRetryTimer(s);
    s.autoRetry.state = 'stopped';
  }
  function resetAutoRetry(s) {
    if (!s) return;
    cancelAutoRetryTimer(s);
    s.autoRetry = emptyAutoRetry();
  }

  function invalidate(reason, keepScan = false) {
    void keepScan;
    if (session) stopAutoRetry(session);
    if (reason && session?.view) notify(`已${reason}，上次 AI 分析已失效`);
    session = null;
    orb.hide();
    panel.hidden = bar.hidden = true;
    panel.replaceChildren();
    bar.replaceChildren();
  }
  function configChanged() {
    invalidate('更新配置', true);
  }
  // 证据状态统一由 realScan.state.evidence 单一数据源维护，此处保留空钩子兼容既有调用方。
  function enhanced() {}

  function expireConfirm(reasonText = '确认票据已过期，请重新点击开始分析') {
    const s = session;
    if (!s || s.view !== 'confirming' || s.launching) return false;
    s.request = null;
    s.view = null;
    s.confirmFocusKey = null;
    s.confirmFromRect = null;
    if (s.preview) s.preview.ticket = null;
    if (reasonText) notify(reasonText);
    renderNow();
    return true;
  }

  function cancelConfirm() {
    const s = session;
    if (!s || s.view !== 'confirming' || s.launching) return false;
    s.request = null;
    s.view = null;
    s.confirmFocusKey = null;
    s.confirmFromRect = null;
    if (s.preview) s.preview.ticket = null;
    renderNow();
    return true;
  }

  function confirmLaunch() {
    const s = session;
    if (!s || s.view !== 'confirming' || s.mode !== 'new' || !s.preview?.ticket || s.launching) return false;
    launch(s);
    return true;
  }

  function isDomPanelView(s) {
    if (!s?.view) return false;
    if (s.view === 'confirming') return false;
    if (s.view === 'loading' && s.mode === 'new') return false;
    return true;
  }

  function sync(settingsVisible) {
    if (session && (scan.scanId !== session.scanId || scan.status !== 'complete')) invalidate('更新扫描');
    if (
      session &&
      session.view === 'confirming' &&
      !session.launching &&
      (settingsVisible || isSwitching() || flow.state.stage === 'config' || !configStore.getModelBadge())
    ) {
      session.request = null;
      session.view = null;
      session.confirmFocusKey = null;
      session.confirmFromRect = null;
      if (session.preview) session.preview.ticket = null;
    }
    // A single local history read once enhanced data and configuration have both arrived.
    // Drive switches may hold scan-complete until the transition finishes.
    if (!session && isEvidenceReadyForScan(scan) && scan.status === 'complete'
      && !isSwitching() && configStore.getModelBadge()) prepare('history');
    const hide = !isDomPanelView(session) || settingsVisible || !!flow.state.startup || flow.state.stage === 'config' || isSwitching();
    if (panel.hidden !== hide) panel.hidden = hide;
    if (hide) orb.hide();
    const hideBar = hide || !bar.childElementCount;
    if (bar.hidden !== hideBar) bar.hidden = hideBar;
  }
  function update(s, view = s.view) {
    if (s !== session) return;
    s.view = view;
    if (isDomPanelView(s)) {
      renderAnalysis(panel, bar, s, pausable.includes(s.job?.phase));
    } else {
      panel.hidden = bar.hidden = true;
      panel.replaceChildren();
      bar.replaceChildren();
    }
    renderNow();
  }
  function overview(s) {
    s.drill = null;
    s.question = null;
    update(s, s.job ? 'progress' : s.receipt ? 'summary' : s.preview?.recovery ? 'recovery' : null);
  }
  function close() {
    const s = session;
    if (!s?.view || s.launching) return false;
    if (s.view === 'confirming') return cancelConfirm();
    if (s.view === 'progress' && !s.question) return false;
    s.request = null;
    if (s.question) {
      s.question = null;
      update(s);
      if (s.job?.phase === 'incomplete') maybeScheduleAutoRetry(s, s.job);
    }
    else if (s.view === 'plan') update(s, s.drill ? 'cards' : 'summary');
    else if (s.view === 'summary' || s.view === 'recovery') update(s, null);
    else overview(s);
    return true;
  }
  function start() {
    if (isSwitching() || flow.state.startup || session?.launching || session?.view) return;
    if (isEvidenceFailedForScan(scan)) {
      notify(evidenceFailedShortMessage(scan.evidence?.reason));
      return;
    }
    if (!configStore.getModelBadge()) { guide(); openSettings(); return; }
    if (scan.status !== 'complete' || !scan.scanId) return notify('请先完成磁盘扫描，再开始分析');
    flow.closeWarnDetail();
    flow.enterHomeInteractive();
    notify('');
    if (session?.receipt || session?.preview?.recovery) return overview(session);
    prepare('new');
  }

  function notifyEvidenceLocked(reason = scan.evidence?.reason) {
    notify(evidenceFailedShortMessage(reason));
  }

  function handleScanInvalidated(s, err) {
    const failedScanId = s?.scanId || scan.scanId;
    const failedRoot = scan.root;
    if (session) stopAutoRetry(session);
    session = null;
    orb.hide();
    panel.hidden = bar.hidden = true;
    panel.replaceChildren();
    bar.replaceChildren();
    onScanInvalidated?.(failedScanId, failedRoot, err);
    notify(STALE_DRIVE_NOTICE);
    renderNow();
  }

  async function prepare(mode) {
    // 前端不提供全量 refresh 重跑入口
    if (mode === 'refresh') return;
    const s = session ??= { scanId: scan.scanId, view: null, versions: [], plan: emptyPlan(), autoRetry: emptyAutoRetry() };
    const request = s.request = {};
    s.mode = mode;
    resetAutoRetry(s);
    if (mode !== 'history') {
      if (isEvidenceFailedForScan(scan)) {
        notify(evidenceFailedShortMessage(scan.evidence?.reason));
        session = null;
        return;
      }
      if (!isEvidenceReadyForScan(scan)) {
        notify('目录还在整理中，请稍等一下再试');
        session = null;
        return;
      }
      if (mode === 'new') {
        s.view = 'loading';
        renderNow();
      } else {
        update(s, 'loading');
      }
    } else if (isEvidenceFailedForScan(scan)) {
      session = null;
      return;
    }
    try {
      const p = await api.prepare(s.scanId);
      if (s !== session || request !== s.request) return;
      if (p.scope.scanId !== s.scanId) throw '扫描已变化，请重新确认';
      if (!p.configured || !p.model) {
        configChanged();
        session = { scanId: scan.scanId, view: null, versions: [], plan: emptyPlan(), autoRetry: emptyAutoRetry() };
        if (mode !== 'history') { guide(); openSettings(); }
        return;
      }
      s.preview = p;
      s.versions = p.publications || [];
      if (mode === 'history') {
        s.receipt = s.versions[0];
        return overview(s);
      }
      if (p.recovery && mode === 'new') return update(s, 'recovery');
      if (['resume', 'retryFailed'].includes(mode)) {
        if (!p.recovery) throw '断点已失效，请重新核对范围';
        return update(s, 'confirm');
      }
      // 首次分析：同一张 prepare 票据直接驱动画布冒泡 confirming 气泡，不弹 DOM 确认面板
      const g = p.scanGaps || {};
      const empty = !p.scope?.total;
      const blocked = Boolean(g.needsIndex || g.truncated || !p.evidenceReady);
      if (blocked || empty || !p.ticket) {
        s.view = null;
        notify(
          blocked
            ? '扫描索引不完整，请重新扫描后再试。'
            : empty
              ? '没有符合条件的目录，无需发送请求。'
              : '当前范围无法核对，请重新扫描。',
        );
        renderNow();
        return;
      }
      s.view = 'confirming';
      s.confirmAge = 0;
      s.confirmIssuedAt = performance.now();
      s.confirmFocusKey = null;
      s.confirmFromRect = lastReadyBubbleRect ? { ...lastReadyBubbleRect } : null;
      panel.hidden = bar.hidden = true;
      panel.replaceChildren();
      bar.replaceChildren();
      renderNow();
    } catch (err) {
      if (s !== session || request !== s.request) return;
      if (isScanInvalidatedError(err)) {
        handleScanInvalidated(s, err);
        return;
      }
      if (mode !== 'history') { notify(message(err)); overview(s); }
    }
  }

  async function launch(s) {
    if (!['confirm', 'confirming'].includes(s.view) || !s.preview?.ticket || s.launching) return;
    if (s.mode === 'refresh') return;
    const fromConfirming = s.view === 'confirming';
    // No item payload or credentials cross this boundary. Authority belongs to the ticket.
    const ticket = s.preview.ticket;
    s.preview.ticket = null;
    s.launching = true;
    resetAutoRetry(s);
    if (fromConfirming) renderNow();
    else update(s);
    try {
      const id = await api.start(ticket, s.mode);
      if (s !== session) return;
      s.launching = false;
      s.confirmFocusKey = null;
      s.confirmFromRect = null;
      s.receipt = s.drill = null;
      s.plan = emptyPlan();
      s.preview.recovery = null;
      const job = s.job = { id, seq: 0, phase: 'preparing', percent: 0, pending: new Map() };
      update(s, 'progress');
      // The backend can emit even the terminal event before the IPC response.
      // A single authoritative read also pins generation before admitting buffered events.
      resync(s, job);
    } catch (err) {
      if (s !== session) return;
      s.launching = false;
      if (isScanInvalidatedError(err)) {
        handleScanInvalidated(s, err);
        return;
      }
      notify(message(err));
      if (fromConfirming) {
        s.view = null;
        s.confirmFocusKey = null;
        s.confirmFromRect = null;
        renderNow();
      } else {
        overview(s);
      }
    }
  }

  function maybeScheduleAutoRetry(s, j) {
    if (!s || s !== session || !j || j !== s.job || j.phase !== 'incomplete') return;
    if (s.question) return;
    const ar = s.autoRetry ??= emptyAutoRetry();
    if (ar.state === 'paused' || ar.state === 'stopped' || ar.abandoned) return;
    if (ar.timer != null) return;
    const p = j.progress || {};
    const failed = Number(p.failed) || 0;
    const unresolved = failed + (Number(p.notStarted) || 0) + (Number(p.checking) || 0);
    if (unresolved <= 0) return;

    let nextAction = null;
    if (failed > 0 && ar.roundsUsed < ar.maxRounds) {
      nextAction = 'retry';
    } else if (ar.roundsUsed >= ar.maxRounds && unresolved > 0) {
      nextAction = 'abandonFailed';
    }
    if (!nextAction) {
      if (ar.state === 'retrying') {
        ar.state = 'idle';
        update(s);
      }
      return;
    }

    ar.state = 'scheduled';
    update(s);
    ar.timer = setTimeout(() => {
      ar.timer = null;
      if (s !== session || s.job !== j || j.phase !== 'incomplete') return;
      if (ar.state !== 'scheduled' || s.question || j.command) return;
      if (nextAction === 'retry') {
        if (ar.roundsUsed >= ar.maxRounds) return;
        ar.roundsUsed += 1;
        ar.state = 'retrying';
        control(s, 'retry');
      } else if (nextAction === 'abandonFailed') {
        if (ar.abandoned) return;
        ar.abandoned = true;
        ar.state = 'abandoning';
        control(s, 'abandonFailed');
      }
    }, 0);
  }

  function matches(j, e) {
    return e && e.scanId === session?.scanId && e.jobId === j.id && (!j.generation || e.generation === j.generation)
      && e.seq > j.seq && !terminal(j.phase);
  }
  function accept(s, j, e) {
    if (!matches(j, e)) return;
    const p = e.payload;
    if (e.type === 'published' && (!p.publicationId || !p.summary || !p.publishedAt || !p.scopeTotal)) return;
    j.generation = e.generation;
    j.seq = e.seq;
    j.phase = e.type;
    j.progress = p;
    if (j.phase === 'published') {
      stopAutoRetry(s);
      j.percent = 100;
      s.receipt = p;
      s.plan = emptyPlan();
      s.question = null;
      s.preview.recovery = null;
      s.versions = [p, ...s.versions.filter(v => v.publicationId !== p.publicationId)].slice(0, 5);
      s.job = null;
      s.flashUntil = performance.now() + 1500;
      update(s, 'summary');
    } else if (terminal(j.phase)) {
      stopAutoRetry(s);
      // A cancelled job drops its draft, not the current scan or its published history.
      invalidate(null, j.phase === 'cancelled');
      notify(p.error || '本轮已取消，草稿已丢弃');
      renderNow();
    } else {
      if (paused(j.phase)) {
        cancelAutoRetryTimer(s);
        if (s.autoRetry && s.autoRetry.state !== 'stopped') s.autoRetry.state = 'paused';
      }
      if (j.command !== 'pause' && (!paused(j.phase) || j.frozen == null)) j.percent = Math.max(j.percent, Math.min(95, p.percent || 0));
      j.frozen = paused(j.phase) || j.command === 'pause' ? j.percent : null;
      update(s);
      if (j.phase === 'incomplete') {
        maybeScheduleAutoRetry(s, j);
      }
    }
  }
  async function resync(s, j) {
    if (j.syncing) return;
    j.syncing = true;
    try {
      const e = await api.snapshot(j.id);
      if (s !== session || j !== s.job) return;
      j.syncError = null;
      accept(s, j, e);
      for (const [seq, next] of j.pending) {
        if (seq <= j.seq || next.generation !== j.generation) j.pending.delete(seq);
      }
      while (j.pending.has(j.seq + 1) && !terminal(j.phase)) {
        const next = j.pending.get(j.seq + 1);
        j.pending.delete(j.seq + 1);
        accept(s, j, next);
      }
      if (j.pending.size && !terminal(j.phase)) throw '进度事件不连续，请同步进度';
    } catch (err) {
      if (s !== session || j !== s.job) return;
      j.syncError = message(err);
      update(s);
    } finally { j.syncing = false; }
  }
  function onProgress(e) {
    const j = session?.job;
    if (!j || !matches(j, e)) return;
    if (j.syncing || !j.generation || e.seq !== j.seq + 1 || j.pending.size) {
      j.pending.set(e.seq, e);
      return resync(session, j);
    }
    accept(session, j, e);
  }
  async function control(s, action) {
    const j = s.job;
    if (!j || j.command || s.view !== 'progress') return;
    if (action === 'pause') {
      cancelAutoRetryTimer(s);
      if (s.autoRetry && s.autoRetry.state !== 'stopped') s.autoRetry.state = 'paused';
    } else if (action === 'resume') {
      if (s.autoRetry?.state === 'paused') s.autoRetry.state = 'idle';
    } else if (action === 'cancel') {
      stopAutoRetry(s);
    }
    j.command = action;
    s.question = null;
    if (action === 'pause') j.frozen = j.percent;
    update(s);
    try { await api[action](j.id); }
    catch (err) {
      if (s !== session || s.job !== j) return;
      if (action === 'abandonFailed' && s.autoRetry) s.autoRetry.state = 'stopped';
      notify(message(err));
      resync(s, j);
    } finally {
      j.command = null;
      if (s === session && s.job === j) {
        update(s);
        if (j.phase === 'incomplete' && action !== 'cancel' && action !== 'pause' && action !== 'abandonFailed') {
          maybeScheduleAutoRetry(s, j);
        }
      }
    }
  }

  async function openBucket(bucket) {
    const s = session;
    if (s?.job || !s?.receipt || !['summary', 'cards'].includes(s.view)) return false;
    const d = s.drill = { bucket, index: 0, cards: [], sort: 'risk', loading: true };
    update(s, 'cards');
    try {
      // P2 cursors use scan order. Collect the requested bucket, then sort globally and
      // page the small list locally. Only one cursor request is in flight at a time.
      let cursor = null;
      do {
        const page = await api.items(s.receipt.publicationId, bucket, cursor);
        if (s !== session || s.drill !== d) return;
        d.cards.push(...page.items);
        cursor = page.nextCursor;
      } while (cursor);
      d.loading = false;
      sortCards(d);
      update(s);
    } catch (err) {
      if (s !== session || s.drill !== d) return;
      d.cards = [];
      d.loading = false;
      d.error = message(err);
      s.plan = emptyPlan();
      update(s);
    }
    return true;
  }
  function select(s, index) {
    const d = s.drill;
    if (!d || !d.cards[index] || d.loading) return;
    d.followUp = null;
    d.index = index;
    d.expanded = false;
    update(s);
  }
  function togglePlan() {
    const s = session;
    if (s?.view === 'plan') return close();
    if (s?.receipt && ['cards', 'summary'].includes(s.view)) update(s, 'plan');
  }
  async function follow(s) {
    const d = s.drill, q = d?.followUp;
    if (!q || q.pending || q.answer || s.view !== 'cards') return;
    const { publicationId } = s.receipt;
    const { objectId } = d.cards[d.index];
    const request = ++generation;
    const current = () => session === s && s.receipt?.publicationId === publicationId && s.drill === d
      && d.cards[d.index]?.objectId === objectId && d.followUp === q && request === generation;
    q.pending = true;
    q.error = null;
    update(s);
    try {
      const answer = await api.ask(publicationId, objectId, q.id);
      if (current()) q.answer = answer;
    } catch (err) {
      if (current()) q.error = message(err);
    } finally {
      if (current()) { q.pending = false; update(s); }
    }
  }
  async function edit(s, action, id, target) {
    if (!s.receipt || s.editing) return;
    const receipt = s.receipt, previous = s.plan;
    const point = target.getBoundingClientRect();
    s.editing = true;
    update(s);
    try {
      const plan = await api.plan(receipt.publicationId, id, action);
      if (s !== session || s.receipt !== receipt) return;
      s.plan = plan;
      if (plan.notice) notify(plan.notice);
      const added = plan.items.find(item => item.objectId === id);
      const ids = new Set(plan.items.map(item => item.objectId));
      const removed = previous.items.find(item => !ids.has(item.objectId));
      if (action === 'add' && added && !previous.items.some(item => item.objectId === id)) orb.fly(added, true, point);
      else if (removed) orb.fly(removed, false, point);
    } catch (err) {
      if (s !== session || s.receipt !== receipt) return;
      s.plan = emptyPlan();
      if (s.drill) { s.drill.cards = []; s.drill.error = message(err); s.drill.followUp = null; }
      notify(message(err));
    } finally {
      if (s === session) { s.editing = false; update(s); }
    }
  }
  async function switchVersion(s, next) {
    if (s.editing || !next) return;
    s.editing = true;
    try {
      await api.plan(s.receipt.publicationId, '', 'reset');
      if (s !== session) return;
      s.plan = emptyPlan();
      s.receipt = next;
      overview(s);
    } catch (err) { if (s === session) notify(message(err)); }
    finally { s.editing = false; }
  }
  async function click(ev) {
    const b = ev.target.closest('button[data-action]');
    const s = session;
    if (!b || !s || s.launching || b.disabled) return;
    const { action, value } = b.dataset;
    switch (action) {
      case 'close': close(); break;
      case 'prepare': prepare(value); break;
      case 'launch': launch(s); break;
      case 'pause': case 'resume': case 'retry': case 'cancel': control(s, action); break;
      case 'sync': resync(s, s.job); break;
      case 'ask':
        if (s.autoRetry?.state === 'scheduled') {
          cancelAutoRetryTimer(s);
          s.autoRetry.state = 'idle';
        }
        s.question = value;
        update(s);
        break;
      case 'clear':
        try {
          await api.clear();
          if (s === session) { s.preview.recovery = null; overview(s); notify('已清除本机全部续跑断点'); }
        } catch (err) { if (s === session) notify(message(err)); }
        break;
      case 'version': switchVersion(s, s.versions[Number(value)]); break;
      case 'plan': togglePlan(); break;
      case 'explain':
        if (Object.hasOwn(questions, value)) {
          s.drill.followUp = s.drill.followUp?.id === value ? null : { id: value };
          update(s);
          panel.querySelector('.ai-qa')?.scrollIntoView({ block: 'nearest' });
        }
        break;
      case 'follow': follow(s); break;
      case 'add': case 'remove': case 'keep': case 'unkeep': edit(s, action, value, b); break;
      case 'all': openBucket('all'); break;
      case 'select': select(s, Number(value)); break;
      case 'sort': s.drill.sort = value; sortCards(s.drill); select(s, 0); break;
      case 'path': s.drill.expanded = !s.drill.expanded; update(s); break;
    }
  }
  panel.addEventListener('click', click);
  bar.addEventListener('click', click);
  function keydown(ev) {
    const s = session;
    if (s?.view === 'confirming') {
      if (ev.key === 'Escape') {
        ev.preventDefault();
        return cancelConfirm();
      }
      if (ev.key === 'Tab' || ev.key === 'ArrowLeft' || ev.key === 'ArrowRight') {
        ev.preventDefault();
        if (s.launching) return true;
        if (!s.confirmFocusKey) {
          s.confirmFocusKey = ev.key === 'ArrowRight' ? 'confirmOk' : 'cancelConfirm';
        } else {
          s.confirmFocusKey = s.confirmFocusKey === 'cancelConfirm' ? 'confirmOk' : 'cancelConfirm';
        }
        renderNow();
        return true;
      }
      if ((ev.key === 'Enter' || ev.key === ' ') && s.confirmFocusKey) {
        ev.preventDefault();
        if (s.launching) return true;
        if (s.confirmFocusKey === 'confirmOk') return confirmLaunch();
        if (s.confirmFocusKey === 'cancelConfirm') return cancelConfirm();
      }
      return false;
    }
    if (panel.hidden) return false;
    if (ev.key === 'Escape') return close();
    if (session.view !== 'cards' || !session.drill || !['ArrowLeft','ArrowRight','ArrowUp','ArrowDown'].includes(ev.key)) return false;
    ev.preventDefault();
    select(session, session.drill.index + (['ArrowLeft','ArrowUp'].includes(ev.key) ? -1 : 1));
    return true;
  }

  function buildConfirmingBubble(s, S, L) {
    const p = s.preview;
    const rec = scan.complete;
    const mText = (L && L.measureText) || ((str, sz) => String(str || '').length * sz * 0.72);
    const fmt = formatScanTotal(rec?.totalBytes || 0);
    const rootTitle = rootDisplayLabel(rec?.root || scan.root, bridgeState);
    const nonZeroCats = Array.isArray(rec?.categories) ? rec.categories.filter(c => Number(c?.bytes) > 0).length : 0;
    const catCount = nonZeroCats || 5;
    const dirTotal = Number(p?.scope?.total) || 0;

    const line1 = '我想分析整个磁盘，可以吗？';
    const line2 = `范围锁定：${rootTitle} ${fmt.num} ${fmt.unit} · ${catCount} 类 · ${dirTotal} 个目录`;
    const providerLabel = String(p?.provider || '').trim() || 'AI 服务';
    const modelLabel = String(p?.model || '').trim() || '默认模型';
    const billingSuffix = ' · 可能分多次请求计费';
    const rawLine3 = `${providerLabel} · ${modelLabel}${billingSuffix}`;
    const line4 = '只发脱敏线索 · 默认 0 勾选 · 仅给建议';
    const line5 = '确认前不发送任何请求，取消零计费';

    const okLabel = s.launching ? '启动中…' : '确认分析整个磁盘';
    const okW = Math.max(132, Math.ceil(mText(okLabel, 13, 600) + 30));
    const canW = 76;
    const gap = 10;
    const padR = 18;
    const btnRowW = canW + gap + okW + 36;

    const maxBubbleW = 396;
    const contentW = Math.max(
      Math.ceil(48 + mText(line1, 14.5, 700) + 18),
      Math.ceil(18 + mText(line2, 12, 600) + 18),
      Math.ceil(18 + mText(rawLine3, 12, 500) + 18),
      Math.ceil(18 + mText(line4, 12, 400) + 18),
      Math.ceil(38 + mText(line5, 11.5, 600) + 18),
      btnRowW,
    );
    const targetW = Math.min(maxBubbleW, Math.max(336, contentW));
    const targetH = 182;
    const targetX = Math.min(860, 1246 - targetW);
    const targetY = 108;

    const line2Fit = truncateToFit(line2, targetW - 36, mText, 12, 600);
    const line3Fit = mText(rawLine3, 12, 500) <= targetW - 36
      ? rawLine3
      : `${truncateToFit(`${providerLabel} · ${modelLabel}`, Math.max(60, targetW - 36 - mText(billingSuffix, 12, 500)), mText, 12, 500)}${billingSuffix}`;

    // 同一个气泡原地变高（对齐 Demo aiBubble.js：保持内部固定行距，位置底部锚定上浮 + 弹簧缩放，绝不压字）
    const age = Math.max(0, Number(s.confirmAge) || 0);
    const w = targetW;
    const h = targetH;
    let x = targetX;
    let y = targetY;
    if (s.confirmFromRect && age < CONFIRM_GROW_DUR) {
      const u = outCubic(age / CONFIRM_GROW_DUR);
      const fr = s.confirmFromRect;
      x = lerp(fr.x, targetX, u);
      const prevBottom = fr.y + fr.h;
      const curBottom = targetY + targetH;
      y = lerp(prevBottom, curBottom, u) - targetH;
    }

    const canX = x + w - padR - canW - gap - okW;
    const btnY = y + 134;
    const canR = { x: canX, y: btnY, w: canW, h: 32 };
    const okR = { x: canX + canW + gap, y: btnY, w: okW, h: 32 };

    const pose = S.poseC || { cx: CX, cy: DESKTOP_CY, s: 1 };
    const tipR = ((S.bladeROut ?? (S.specC?.blade?.rOut || 252)) - 3) * (S.breath || 1) * (pose.s || 1);
    const ang = (S.bladeAng ?? S.specC?.blade?.ang ?? 319) * D2R;
    const tipx = pose.cx + tipR * Math.cos(ang);
    const tipy = pose.cy + tipR * Math.sin(ang);
    const [ax, ay] = tailAttach(x, y, w, h, tipx, tipy);
    const tailBase = tailBasePts(x, y, w, h, ax, ay);

    return {
      kind: 'confirming',
      x,
      y,
      w,
      h,
      r: 20,
      alpha: 1,
      pop: springPop(age),
      tone: 'accentSoft',
      pulse: 0,
      icon: { type: 'sparkle', x: x + 28, y: y + 24, s: 14, colorRole: 'accent', circle: true },
      lockIcon: { x: x + 24, y: y + 117, s: 13, colorRole: 'ok' },
      lines: [
        { s: line1, x: x + 48, y: y + 24, size: 14.5, weight: 700, colorRole: 'ink' },
        { s: line2Fit, x: x + 18, y: y + 50, size: 12, weight: 600, colorRole: 'ink2' },
        { s: line3Fit, x: x + 18, y: y + 72, size: 12, weight: 500, colorRole: 'ink2' },
        { s: line4, x: x + 18, y: y + 94, size: 12, weight: 400, colorRole: 'ink2' },
        { s: line5, x: x + 38, y: y + 117, size: 11.5, weight: 600, colorRole: 'ok' },
      ],
      buttons: [
        {
          key: 'cancelConfirm',
          label: '取消',
          style: 'outlineBtn',
          icon: null,
          disabled: Boolean(s.launching),
          size: 13,
          radius: 10,
          r: canR,
          hov: s.confirmFocusKey === 'cancelConfirm',
          keyboardFocus: s.confirmFocusKey === 'cancelConfirm',
          press: 0,
        },
        {
          key: 'confirmOk',
          label: okLabel,
          style: 'primaryBtn',
          icon: null,
          disabled: Boolean(s.launching),
          size: 13,
          radius: 10,
          r: okR,
          hov: s.confirmFocusKey === 'confirmOk',
          keyboardFocus: s.confirmFocusKey === 'confirmOk',
          press: 0,
        },
      ],
      tip: [tipx, tipy],
      tailBase,
      hoverKey: s.confirmFocusKey || null,
    };
  }

  function advance(dt) {
    orb.advance(dt);
    const s = session;
    if (s && s.view === 'confirming' && !s.launching) {
      s.confirmAge = (s.confirmAge || 0) + Math.max(0, Number(dt) || 0);
      if (
        s.confirmAge >= TICKET_TTL_SEC ||
        (s.confirmIssuedAt && performance.now() - s.confirmIssuedAt >= TICKET_TTL_SEC * 1000)
      ) {
        expireConfirm('确认票据已过期，请重新点击开始分析');
      }
    }
  }

  function decorate(S, m, offset, L = null) {
    const s = session;
    if (S?.aiBubble && (S.aiBubble.kind === 'scanComplete' || S.aiBubble.kind === 'ready')) {
      lastReadyBubbleRect = { x: S.aiBubble.x, y: S.aiBubble.y, w: S.aiBubble.w, h: S.aiBubble.h };
    }
    if (!s || !S.specC?.blade) return;
    if (s.view === 'confirming' && s.preview && !isSwitching() && !flow.state.startup && flow.state.stage !== 'config') {
      S.aiBubble = buildConfirmingBubble(s, S, L);
      return;
    }
    if (panel.hidden) {
      const button = S.aiBubble?.buttons?.find(b => b.key === 'start');
      if (button) {
        if (s.view === 'loading' && s.mode === 'new') {
          button.label = '准备中…';
          button.disabled = true;
        } else if (s.receipt || s.preview?.recovery) {
          button.label = s.preview.recovery ? '查看断点' : '查看分析';
        }
      }
      return;
    }
    S.analysisPanel = true;
    S.analysisDrill = s.view === 'summary' || s.view === 'cards';
    S.aiBubble = S.fixedAction = null;
    // Stage-box is stage-relative; chrome deltas turn its top/right into viewport edges.
    const scale = m.viewScale;
    const width = Math.min(382, Math.max(268, Math.round(m.vpW * .35)));
    const inset = Math.round(24 * scale);
    const top = Math.max(60, Math.round(124 * scale));
    const key = `${m.vpW}/${m.vpH}/${scale}/${top}`;
    if (key !== layoutKey) {
      layoutKey = key;
      bar.style.top = `${m.vpH - m.stageY - Math.max(48, 86 * scale)}px`;
      Object.assign(panel.style, {
        top: `${top + (offset?.topDy || 0) * scale}px`, right: `${inset - (offset?.rightDx || 0) * scale}px`,
        width: `${width}px`, maxHeight: `${m.vpH - m.headerTopY - top - inset}px`,
      });
    }
    const lane = (m.vpW - inset - width) / scale;
    S.poseC.cx = Math.min(S.poseC.cx, (lane / 2 - m.stageX / scale));
    const j = s.job;
    const flash = s.view === 'summary' && performance.now() < s.flashUntil;
    if (j?.progress?.total || flash) {
      const percent = flash ? 100 : j.percent;
      S.bladeAng = S.specC.blade.ang = SEAM + 360 * percent / 100;
      S.center = [{ A: flash ? '已发布' : 'AI 分析', B: String(percent), U: '%',
        C: flash ? '建议已保存' : `已核对 ${j.progress.checked} / ${j.progress.total} 项`, D: '', alpha: 1, dy: 0 }];
    } else if (s.drill) {
      const id = s.drill.cards[s.drill.index]?.bucket || s.drill.bucket;
      const arc = S.specC.arcs.find(a => a.bucketId === id);
      if (arc) S.bladeAng = S.specC.blade.ang = (arc.a0 + arc.a1) / 2;
    }
    orb.draw(s, S, m, width);
  }
  function isSessionActive() {
    return Boolean(session && (session.launching || (session.job && !terminal(session.job.phase))));
  }
  return {
    advance,
    start,
    confirmLaunch,
    cancelConfirm,
    guide,
    notifyEvidenceLocked,
    invalidate,
    enhanced,
    configChanged,
    sync,
    onProgress,
    decorate,
    openBucket,
    keydown,
    isSessionActive,
    snapshot: () => ({
      phase: session?.job?.phase || session?.view || 'idle',
      busy: !!session?.job,
      active: isSessionActive(),
      confirmBubble: session?.view === 'confirming',
      confirmFocusKey: session?.confirmFocusKey || null,
      autoRetry: session?.autoRetry
        ? {
            roundsUsed: session.autoRetry.roundsUsed,
            maxRounds: session.autoRetry.maxRounds,
            state: session.autoRetry.state,
            abandoned: session.autoRetry.abandoned,
          }
        : null,
      scanId: session?.scanId ?? null,
      visible: !panel.hidden,
      percent: session?.job?.percent,
      evidenceStatus: scan.evidence?.status || 'idle',
      selected: session?.plan.items.length || 0,
      bytes: session?.plan.bytes || 0,
      orb: orb.snapshot(),
      seq: session?.job?.seq,
      publicationId: session?.receipt?.publicationId,
      bucket: session?.drill?.bucket,
    }),
  };
}
