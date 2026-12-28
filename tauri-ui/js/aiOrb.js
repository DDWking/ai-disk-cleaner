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
  const marks = new Map();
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
    for (const mark of marks.values()) if (!mark.hidden) mark.hidden = true;
  }
  function fly(item, inward, point) {
    if (ball.hidden) return;
    flight = { inward, t: 0, x: point.x + point.width / 2, y: point.y + point.height / 2 };
    token.hidden = false;
    token.textContent = `${inward ? '纳入' : '移出'} · ${item.displayName}`;
    token.classList.toggle('out', !inward);
  }
  function draw(s, S, m, width) {
    if (!['summary', 'cards', 'plan'].includes(s.view)) return hide();
    const { plan, drill } = s;
    const scale = m.viewScale;
    if (plan !== lastPlan) {
      lastPlan = plan;
      number.textContent = plan.items.length;
      size.textContent = capacity(plan.bytes);
      ball.setAttribute('aria-label', `核对清单，${number.textContent} 项，${plan.bytes} 字节`);
      for (const mark of marks.values()) mark.textContent = '';
      for (const { bucket } of plan.items) {
        if (!marks.has(bucket)) marks.set(bucket, element('span', 'ai-sector-count'));
        const mark = marks.get(bucket);
        mark.dataset.bucket = bucket;
        mark.textContent = Number(mark.textContent) + 1;
      }
    }
    for (const [bucket, mark] of marks) {
      const a = S.specC.arcs.find(arc => arc.bucketId === bucket);
      mark.hidden = !a || !mark.textContent;
      if (mark.hidden) continue;
      const mid = (a.a0 + a.a1) * Math.PI / 360;
      // Leave the native capacity label at the centre of the band.
      const r = (a.r0 + .78 * (a.r1 - a.r0)) * S.poseC.s;
      mark.style.transform = `translate(${(S.poseC.cx + r * Math.cos(mid)) * scale}px, ${(S.poseC.cy + r * Math.sin(mid)) * scale}px) translate(-50%,-50%)`;
    }
    if (s.view !== 'plan' && (!drill?.cards[drill.index] || drill.loading)) return detach();
    if (ball.hidden) {
      anchor = getDockedBladeGeometry(S).centerLogical;
      ball.hidden = false;
    }
    const x = m.vpW - m.stageX - Math.round(24 * scale) - width + 42;
    const y = parseFloat(panel.style.top) + 38;
    const f = lift.x;
    const arc = Math.sin(Math.PI * f);
    const dx = (anchor.x * scale - x) * (1 - f);
    const dy = (anchor.y * scale - y) * (1 - f) - 40 * arc;
    S.specC.blade.alpha = Math.max(0, 1 - f * 2);
    S.spiritDocked = false;
    pending = s.view === 'cards' && !!drill?.followUp?.pending;
    ball.classList.toggle('waiting', pending);
    const pulse = pending ? .034 * Math.sin(clock * 6) : 0;
    ball.style.setProperty('--turn', `${clock * 210}deg`);
    ball.style.transform = `translate(${x + dx}px,${y + dy - 3 * hover.x}px) translate(-50%,-50%) scale(${.16 + .84*f + .11*hover.x + pulse})`;
    if (flight) {
      const t = flight.inward ? flight.t : 1 - flight.t;
      const bend = Math.sin(t * Math.PI);
      token.style.transform = `translate(${x + (flight.x - m.stageX - x) * (1 - t) - bend * 85}px,${y + (flight.y - m.stageY - y) * (1 - t)}px) translate(-50%,-50%) scale(${1 - t ** 4})`;
    }
  }
  return { advance, draw, fly, hide, snapshot: () => ({ visible: !ball.hidden, hover: hover.x, pending, flight: flight?.t }) };
}
