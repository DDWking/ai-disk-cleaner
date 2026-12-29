import { makeSpring, stepSpring, getDockedBladeGeometry } from './hover.js';
import { capacity } from './aiPanel.js';

// DOM and the ring share the stage coordinate system, including letterboxing.
// No second rAF clock and no layout reads in the frame loop.
export function createReviewOrb(panel, togglePlan) {
  function element(tag, cls) {
    const el = document.createElement(tag);
    el.className = cls;
    el.hidden = true;
    panel.parentNode.append(el);
    return el;
  }
  const ball = element('button', 'ai-orb');
  ball.type = 'button';
  const number = document.createElement('strong'), size = document.createElement('span');
  ball.append(number, size);
  const token = element('span', 'ai-flight');
  const marks = [], bucketCounts = new Map(), selectedIds = new Set();
  const hover = makeSpring(), lift = makeSpring();
  let inside = false, pending = false, flight, clock = 0, lastPlan, anchor;
  ball.addEventListener('click', togglePlan);
  ball.addEventListener('pointerenter', () => { inside = true; });
  const leave = () => { inside = false; };
  ball.addEventListener('pointerleave', leave);
  ball.addEventListener('pointercancel', leave);
  window.addEventListener('blur', leave);

  function advance(dt) {
    if (ball.hidden) return;
    clock += dt;
    stepSpring(lift, 1, dt, 180, 23);
    stepSpring(hover, inside ? 1 : 0, dt, 290, 19, .88);
    if (flight && (flight.t += dt / .68) >= 1) {
      flight = null;
      token.hidden = true;
    }
  }
  function detach() {
    if (ball.hidden) return;
    inside = pending = false;
    ball.hidden = token.hidden = true;
    hover.x = hover.v = lift.x = lift.v = 0;
    flight = anchor = null;
  }
  function hide() {
    detach();
    for (const mark of marks) if (!mark.hidden) mark.hidden = true;
  }
  function fly(item, inward, point) {
    if (ball.hidden) return;
    flight = { inward, t: 0, x: point.x + point.width / 2, y: point.y + point.height / 2 };
    token.hidden = false;
    token.textContent = `${inward ? '纳入' : '移出'} · ${item.displayName}`;
    token.classList.toggle('out', !inward);
  }
  function draw(s, S, m, layout) {
    const expanded = s.view === 'drill' && s.drill?.phase === 'active';
    if (!expanded && !['summary', 'cards', 'plan'].includes(s.view)) return hide();
    const { plan, drill } = s;
    const scale = m.viewScale;
    if (plan !== lastPlan) {
      lastPlan = plan;
      number.textContent = plan.items.length;
      size.textContent = capacity(plan.bytes);
      ball.setAttribute('aria-label', `核对清单，${number.textContent} 项，${plan.bytes} 字节`);
      bucketCounts.clear();
      selectedIds.clear();
      for (const { bucket, objectId } of plan.items) {
        bucketCounts.set(bucket, (bucketCounts.get(bucket) || 0) + 1);
        selectedIds.add(objectId);
      }
    }
    // Bind counts to visible IDs (including grouped arcs), never to a bucket's first child.
    // Off-page and zero-share objects still count in the publication-wide orb.
    let used = 0;
    for (const a of S.specC.arcs) {
      if (!plan.items.length || a.ghost) continue;
      const count = a.drillSegment
        ? a.interactive && a.memberIds.reduce((n, id) => n + Number(selectedIds.has(id)), 0)
        : bucketCounts.get(a.bucketId);
      if (!count) continue;
      const mark = marks[used++] ??= element('span', 'ai-sector-count');
      if (mark.hidden) mark.hidden = false;
      if (mark.dataset.bucket !== a.bucketId) mark.dataset.bucket = a.bucketId;
      if (mark.dataset.segment !== (a.drillKey || '')) mark.dataset.segment = a.drillKey || '';
      if (mark.textContent !== String(count)) {
        mark.dataset.role = 'selected-plan-count';
        mark.textContent = count;
        mark.setAttribute('aria-label', `已选 ${count} 项`);
      }
      const mid = (a.a0 + a.a1) * Math.PI / 360;
      // Visually partitioned into the outer radial band (r≈193) away from inner publish verdict dots (r=142) and mid-band capacity numbers (r=167).
      const r = (a.r0 + .82 * (a.r1 - a.r0)) * S.poseC.s;
      mark.style.transform = `translate(${(S.poseC.cx + r * Math.cos(mid)) * scale}px, ${(S.poseC.cy + r * Math.sin(mid)) * scale}px) translate(-50%,-50%)`;
    }
    for (; used < marks.length; ++used) if (!marks[used].hidden) marks[used].hidden = true;
    if (!expanded && s.view !== 'plan' && (!drill?.cards[drill.index] || drill.loading)) return detach();
    if (ball.hidden) {
      anchor = getDockedBladeGeometry(S).centerLogical;
      ball.hidden = false;
    }
    // In drill the orb has its own slot in the control bar; the blade stays on tour.
    ball.classList.toggle('ai-orb-drill', expanded);
    const item = expanded && !!drill.tour?.currentObjectId;
    const x = expanded ? m.stageW / 2 - (item ? 239 : 155) * layout.barScale
      : m.vpW - m.stageX - Math.round(24 * scale) - layout.width + 42;
    const y = expanded ? layout.barTop + (item ? 33 : 23) * layout.barScale : parseFloat(panel.style.top) + 38;
    if (expanded) { lift.x = 1; lift.v = 0; }
    const f = lift.x;
    const arc = Math.sin(Math.PI * f);
    const dx = (anchor.x * scale - x) * (1 - f);
    const dy = (anchor.y * scale - y) * (1 - f) - 40 * arc;
    if (!expanded) {
      S.specC.blade.alpha = Math.max(0, 1 - f * 2);
      S.spiritDocked = false;
    }
    pending = s.view === 'cards' && !!drill?.followUp?.pending;
    ball.classList.toggle('waiting', pending);
    const pulse = pending ? .034 * Math.sin(clock * 6) : 0;
    ball.style.setProperty('--turn', `${clock * 210}deg`);
    const zoom = expanded ? layout.barScale * (item ? .83 : .66) : 1;
    ball.style.transform = `translate(${x + dx}px,${y + dy - 3 * hover.x}px) translate(-50%,-50%) scale(${zoom * (.16 + .84*f + .11*hover.x + pulse)})`;
    if (flight) {
      const t = flight.inward ? flight.t : 1 - flight.t;
      const bend = Math.sin(t * Math.PI);
      token.style.transform = `translate(${x + (flight.x - m.stageX - x) * (1 - t) - bend * 85}px,${y + (flight.y - m.stageY - y) * (1 - t)}px) translate(-50%,-50%) scale(${1 - t ** 4})`;
    }
  }
  return { advance, draw, fly, hide, snapshot: () => ({ visible: !ball.hidden, hover: hover.x, pending, flight: flight?.t }) };
}
