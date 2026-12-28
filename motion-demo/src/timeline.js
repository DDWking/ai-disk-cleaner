// v2 XHigh Deterministic Living Ring Timeline Engine
// Every geometry coordinate, sector elevation, micro-ping, satellite orbit, blade gaze
// and cursor click is a 100% pure deterministic function of `time` + Studio `values`.

import { C_ARCS, OFFER_IDS, CHAPTERS } from './data.js';

export function clamp01(t) {
  return Math.max(0, Math.min(1, t));
}

export function lerp(a, b, t) {
  return a + (b - a) * t;
}

export function smoothstep(t) {
  const u = clamp01(t);
  return u * u * (3 - 2 * u);
}

export function easeOutCubic(t) {
  const u = clamp01(t);
  return 1 - Math.pow(1 - u, 3);
}

export function easeInOutCubic(t) {
  const u = clamp01(t);
  return u < 0.5 ? 4 * u * u * u : 1 - Math.pow(-2 * u + 2, 3) / 2;
}

export function easeOutBack(t, strength = 1.25) {
  const u = clamp01(t);
  const c1 = strength;
  const c3 = c1 + 1;
  return 1 + c3 * Math.pow(u - 1, 3) + c1 * Math.pow(u - 1, 2);
}

export function rangeT(time, start, end) {
  if (end <= start) return time >= end ? 1 : 0;
  return clamp01((time - start) / (end - start));
}

function lerpAngle(a, b, t) {
  return a + (b - a) * t;
}

// Pixel-verified 1280 × 800 stage click targets
export const TARGETS = {
  // Top floating drive pills (centered at y = 38)
  driveC: { x: 566, y: 38 },
  driveD: { x: 712, y: 38 },

  // Adobe arc on centered ring (cx: 640, cy: 356, midR: 154, midDeg: 2° -> x: 794, y: 361)
  adobeArc: { x: 794, y: 361 },
  // Center bottom AI awaken button (x: 640, y: 680)
  aiAwakenBtn: { x: 640, y: 680 },

  // Right Offer Stage (x: 564..1240, y: 74..710)
  // Offer Card buttons sit at y = 441 inside card (y: 158..478)
  // [纳入清理] center x = 641, [先保留] center x = 745, [追问 AI] center x = 842
  offerInclude: { x: 641, y: 441 },
  offerAskAi: { x: 842, y: 441 },

  // Stable 2×2 Capsule Grid: Cell 3 (devcache, Row 2 Left) "× 撤回" pill center -> (859, 611)
  capsuleUndoDev: { x: 859, y: 611 },
  // Recycle Capsule primary CTA button center -> (902, 674)
  capsuleCleanBtn: { x: 902, y: 674 },

  // Act 5a In-Ring Confirm CTA button (centered dock y = 680, right primary pill center x = 714)
  confirmReleaseBtn: { x: 714, y: 680 },
  finalRest: { x: 960, y: 650 },
};

function buildCursorKeyframes(dt) {
  const s = (t) => t + dt;
  return [
    { t: s(3.45), x: 860, y: 510, visible: 0 },
    { t: s(3.75), x: 760, y: 196, visible: 1 },
    { t: s(4.08), x: TARGETS.driveD.x, y: TARGETS.driveD.y, visible: 1 },
    { t: s(4.18), x: TARGETS.driveD.x, y: TARGETS.driveD.y, visible: 1, click: true },
    { t: s(4.70), x: TARGETS.driveD.x + 18, y: TARGETS.driveD.y + 22, visible: 1 },
    { t: s(5.08), x: TARGETS.driveC.x, y: TARGETS.driveC.y, visible: 1 },
    { t: s(5.18), x: TARGETS.driveC.x, y: TARGETS.driveC.y, visible: 1, click: true },
    { t: s(5.72), x: TARGETS.adobeArc.x, y: TARGETS.adobeArc.y, visible: 1 },
    { t: s(5.82), x: TARGETS.adobeArc.x, y: TARGETS.adobeArc.y, visible: 1, click: true },
    // Drift gently clear of the orange blade & elevated Adobe sector while inspecting drilldown
    { t: s(6.22), x: 836, y: 438, visible: 1 },
    { t: s(6.55), x: 814, y: 468, visible: 1 },
    { t: s(6.95), x: TARGETS.aiAwakenBtn.x, y: TARGETS.aiAwakenBtn.y, visible: 1 },
    { t: s(7.05), x: TARGETS.aiAwakenBtn.x, y: TARGETS.aiAwakenBtn.y, visible: 1, click: true },
    { t: s(7.65), x: 845, y: 575, visible: 0.16 },
    { t: s(10.80), x: 760, y: 472, visible: 0.45 },
    // Offer #1 Adobe -> Include
    { t: s(11.35), x: TARGETS.offerInclude.x, y: TARGETS.offerInclude.y, visible: 1 },
    { t: s(11.45), x: TARGETS.offerInclude.x, y: TARGETS.offerInclude.y, visible: 1, click: true },
    // Offer #2 WinOld -> Include
    { t: s(12.12), x: TARGETS.offerInclude.x, y: TARGETS.offerInclude.y, visible: 1 },
    { t: s(12.22), x: TARGETS.offerInclude.x, y: TARGETS.offerInclude.y, visible: 1, click: true },
    // Offer #3 DevCache -> Include
    { t: s(12.85), x: TARGETS.offerInclude.x, y: TARGETS.offerInclude.y, visible: 1 },
    { t: s(12.95), x: TARGETS.offerInclude.x, y: TARGETS.offerInclude.y, visible: 1, click: true },
    // Offer #4 Downloads -> Ask AI first!
    { t: s(13.58), x: TARGETS.offerAskAi.x, y: TARGETS.offerAskAi.y, visible: 1 },
    { t: s(13.68), x: TARGETS.offerAskAi.x, y: TARGETS.offerAskAi.y, visible: 1, click: true },
    { t: s(14.30), x: TARGETS.offerAskAi.x + 24, y: TARGETS.offerAskAi.y + 4, visible: 1 },
    // Then Include Downloads!
    { t: s(14.62), x: TARGETS.offerInclude.x, y: TARGETS.offerInclude.y, visible: 1 },
    { t: s(14.72), x: TARGETS.offerInclude.x, y: TARGETS.offerInclude.y, visible: 1, click: true },
    // Undo DevCache from stable 2×2 Capsule Grid (Row 2 Left!) -> returns arc to ring!
    { t: s(15.22), x: TARGETS.capsuleUndoDev.x, y: TARGETS.capsuleUndoDev.y, visible: 1 },
    { t: s(15.35), x: TARGETS.capsuleUndoDev.x, y: TARGETS.capsuleUndoDev.y, visible: 1, click: true },
    { t: s(15.65), x: TARGETS.capsuleUndoDev.x + 8, y: TARGETS.capsuleUndoDev.y + 8, visible: 1 },
    // Click Move to Recycle Bin
    { t: s(16.12), x: TARGETS.capsuleCleanBtn.x, y: TARGETS.capsuleCleanBtn.y, visible: 1 },
    { t: s(16.25), x: TARGETS.capsuleCleanBtn.x, y: TARGETS.capsuleCleanBtn.y, visible: 1, click: true },
    // Click Confirm Release under centered ring
    { t: s(17.24), x: TARGETS.confirmReleaseBtn.x, y: TARGETS.confirmReleaseBtn.y, visible: 1 },
    { t: s(17.38), x: TARGETS.confirmReleaseBtn.x, y: TARGETS.confirmReleaseBtn.y, visible: 1, click: true },
    { t: s(18.10), x: TARGETS.finalRest.x, y: TARGETS.finalRest.y, visible: 0 },
  ];
}

function sampleCursor(time, dt) {
  const kfs = buildCursorKeyframes(dt);
  if (time <= kfs[0].t) {
    return { x: kfs[0].x, y: kfs[0].y, opacity: 0, press: 0, rippleT: -1, rippleX: 0, rippleY: 0, rippleColor: 'accent' };
  }
  let idx = kfs.length - 2;
  for (let i = 0; i < kfs.length - 1; i++) {
    if (time >= kfs[i].t && time <= kfs[i + 1].t) {
      idx = i;
      break;
    }
  }
  const a = kfs[idx];
  const b = kfs[idx + 1];
  const u = easeInOutCubic(rangeT(time, a.t, b.t));
  const x = lerp(a.x, b.x, u);
  const y = lerp(a.y, b.y, u);
  const opacity = lerp(a.visible, b.visible, smoothstep(rangeT(time, a.t, b.t)));

  let press = 0;
  let rippleT = -1;
  let rippleX = x;
  let rippleY = y;
  let rippleColor = 'accent';

  for (const kf of kfs) {
    if (!kf.click) continue;
    const since = time - kf.t;
    if (since >= -0.04 && since <= 0.14) {
      press = Math.max(press, clamp01(1 - Math.abs((since - 0.04) / 0.1)));
    }
    if (since >= 0 && since <= 0.46) {
      rippleT = since / 0.46;
      rippleX = kf.x;
      rippleY = kf.y;
      // Emerald ripple when clicking the Undo DevCache button!
      if (Math.abs(kf.x - TARGETS.capsuleUndoDev.x) < 2 && Math.abs(kf.y - TARGETS.capsuleUndoDev.y) < 2) {
        rippleColor = 'emerald';
      } else {
        rippleColor = 'accent';
      }
    }
  }
  return { x, y, opacity, press, rippleT, rippleX, rippleY, rippleColor };
}

export function computeLivingState(time, params = {}) {
  const initialHold = params.initialHold ?? 0.16;
  const sweepDuration = params.sweepDuration ?? 2.0;
  const splashEnd = initialHold + sweepDuration;
  const dt = splashEnd - 2.16;
  const t = time - dt; // normalized timeline where splash completes at t = 2.16

  const startScale = params.logoScale ?? 1.25;

  // --- 1. Splash -> Living Ring Seamless In-Place Bloom (t: 2.16 -> 3.25) ---
  // Splash Logo renders at (640, 368) with rOut = 84 * startScale, rIn = 31.6 * startScale
  const handoffT = smoothstep(rangeT(t, 2.20, 2.38));
  const splashAlpha = 1 - handoffT;
  const livingRingAlpha = handoffT;

  const bloomT = easeInOutCubic(rangeT(t, 2.26, 3.22));
  const splitT = easeOutCubic(rangeT(t, 2.52, 3.25)); // Black ring fractures into sculptural arcs
  const chromeRevealT = easeOutCubic(rangeT(t, 2.60, 3.25));
  const splashMetaAlpha =
    smoothstep(rangeT(time, 0.10, 0.45)) * (1 - smoothstep(rangeT(t, 2.08, 2.40)));

  const scanProg = easeOutCubic(rangeT(time, initialHold, splashEnd));
  const mftCount = Math.round(scanProg * 428910);
  const mftElapsedSec = (scanProg * 0.68).toFixed(2);

  // --- 2. Organic Living Breathing & Center of Gravity ---
  // Calmer, deeper breath after Big Exhale; brisk attentive pulse while AI thinks
  const exhaleT = easeInOutCubic(rangeT(t, 18.42, 19.65));
  const breathFreq = lerp(2.35, 1.65, exhaleT);
  const breath = Math.sin(Math.max(0, t - 2.2) * breathFreq) * 0.5 + 0.5;
  const thinkPulse = Math.sin(Math.max(0, t - 7.0) * 6.4) * 0.5 + 0.5;

  // Ring shifts cleanly left in Act 4 (10.48 -> 11.15), returns to center in Act 5 (16.28 -> 16.95)
  const shiftLeftT = easeInOutCubic(rangeT(t, 10.48, 11.15));
  const returnCenterT = easeInOutCubic(rangeT(t, 16.28, 16.95));
  const stageModeShift = shiftLeftT * (1 - returnCenterT); // 0 = centered, 1 = left living host

  // Gentle compaction in Act 5a confirmation so floating satellites have a crisp 22px air gap!
  const confirmCompactT =
    easeInOutCubic(rangeT(t, 16.32, 16.92)) * (1 - easeInOutCubic(rangeT(t, 18.35, 19.45)));

  const centeredCy = lerp(368, 356, bloomT); // Pixel-locked at 368 during handoff, lifts 12px for golden balance!
  const ringCx = lerp(640, 292, stageModeShift);
  const ringCy = lerp(centeredCy, 386, stageModeShift);

  const splashROut = 84.0 * startScale;
  const splashRIn = 31.6 * startScale;
  const baseCenterROut = lerp(184, 160, confirmCompactT);
  const baseCenterRIn = lerp(124, 106, confirmCompactT);
  const expandedROut = lerp(baseCenterROut, 166, stageModeShift);
  const expandedRIn = lerp(baseCenterRIn, 110, stageModeShift);
  const breathAmp =
    t >= 7.05 && t <= 10.5
      ? 3.8 * thinkPulse
      : lerp(2.0, 2.8, exhaleT) * breath;

  const ringROut = lerp(splashROut, expandedROut + breathAmp * bloomT, bloomT);
  const ringRIn = lerp(splashRIn, expandedRIn - breathAmp * 0.35 * bloomT, bloomT);

  // Smooth core disc inflation from exact Logo center pill (25.5 * startScale) -> inner porcelain lens
  const coreDiscR = lerp(25.5 * startScale, ringRIn - 10, bloomT);

  // --- 3. Active Drive & Smooth C: <-> D: Ring Morph ---
  const dMorphIn = easeInOutCubic(rangeT(t, 4.18, 4.58));
  const dMorphOut = easeInOutCubic(rangeT(t, 5.18, 5.58));
  const driveDT = dMorphIn * (1 - dMorphOut); // 0 = C:, 1 = D:
  const activeDrive = driveDT > 0.5 ? 'D' : 'C';

  // --- 4. Adobe Sector Drill-Down (5.82 -> 7.05) ---
  const drillT =
    t < 5.82
      ? 0
      : t < 7.05
        ? easeOutCubic(rangeT(t, 5.82, 6.24))
        : 1 - smoothstep(rangeT(t, 7.05, 7.35));
  const drillBounce = t >= 5.82 && t < 7.05 ? easeOutBack(rangeT(t, 5.82, 6.26), 1.15) : drillT;
  const drillBarT = t >= 5.88 && t < 7.35 ? easeOutCubic(rangeT(t, 5.92, 6.42)) : 0;

  // --- 5. AI Brain Thinking & 360° Living Scan (7.05 -> 10.55) ---
  const aiAwakenRippleT = t >= 7.05 && t <= 7.85 ? easeOutCubic(rangeT(t, 7.05, 7.85)) : -1;
  const aiModeT = easeOutCubic(rangeT(t, 7.05, 7.55));
  const aiScanSweepT = easeInOutCubic(rangeT(t, 7.30, 9.75)); // 0 -> 1 full 360° scan
  const aiThinkingActive = t >= 7.05 && t < 10.55;
  const aiScanDoneT = easeOutCubic(rangeT(t, 9.75, 10.25));
  const shieldT = easeOutCubic(rangeT(t, 9.15, 9.70)); // Protective shield wraps WeChat!

  // --- 6. Act 4: Proactive Offer Stage (10.55 -> 16.30) ---
  const offerStageT =
    smoothstep(rangeT(t, 10.60, 11.12)) * (1 - smoothstep(rangeT(t, 16.25, 16.65)));

  // Active offered item transitions cleanly after each decision
  let activeOfferId = 'adobe';
  let offerSwitchAt = 10.60;
  if (t >= 11.68 && t < 12.42) {
    activeOfferId = 'winold';
    offerSwitchAt = 11.68;
  } else if (t >= 12.42 && t < 13.16) {
    activeOfferId = 'devcache';
    offerSwitchAt = 12.42;
  } else if (t >= 13.16) {
    activeOfferId = 'downloads';
    offerSwitchAt = 13.16;
  }
  const offerCardEnterT = easeOutCubic(rangeT(t, offerSwitchAt, offerSwitchAt + 0.28));

  // Item decision states (strictly 0 pre-selected!)
  const itemStates = {
    adobe: t >= 11.45 ? 'included' : 'pending',
    winold: t >= 12.22 ? 'included' : 'pending',
    devcache: t >= 15.35 ? 'kept' : t >= 12.95 ? 'included' : 'pending',
    downloads: t >= 14.72 ? 'included' : 'pending',
    wechat: 'protected',
  };

  // Per-arc physical elevation, scan-pass micro-ping, detachment & undo return glow!
  const arcPhysics = {};
  const includeTimes = { adobe: 11.45, winold: 12.22, devcache: 12.95, downloads: 14.72 };
  const scanHeadDeg = -41 + aiScanSweepT * 360;

  for (const arc of C_ARCS) {
    let elevate = 0;
    let detach = 0;
    let returnGlow = 0;

    if (arc.id === 'adobe' && drillT > 0.01) {
      elevate = Math.max(elevate, drillBounce);
    }

    if (offerStageT > 0.01 && OFFER_IDS.includes(arc.id)) {
      if (activeOfferId === arc.id && itemStates[arc.id] === 'pending') {
        const focusPop = easeOutBack(rangeT(t, offerSwitchAt, offerSwitchAt + 0.34), 0.9);
        elevate = Math.max(elevate, offerStageT * focusPop);
      }
    }

    if (includeTimes[arc.id] !== undefined) {
      const incT = easeInOutCubic(rangeT(t, includeTimes[arc.id], includeTimes[arc.id] + 0.44));
      if (arc.id === 'devcache' && t >= 15.35) {
        const undoT = easeOutBack(rangeT(t, 15.35, 15.84), 1.15);
        detach = incT * (1 - clamp01(undoT));
        returnGlow = Math.sin(clamp01(rangeT(t, 15.35, 16.12)) * Math.PI);
      } else {
        detach = incT;
      }
    }

    // AI semantic color reveal + brief tactile radial "ping" lift as scan blade sweeps past!
    const relAngle = arc.scanAngle < -41 ? arc.scanAngle + 360 : arc.scanAngle;
    const aiReveal = t >= 7.25 ? easeOutCubic(rangeT(scanHeadDeg, relAngle - 10, relAngle + 22)) : 0;
    const pingWindow = t >= 7.25 && t < 10.45 ? rangeT(scanHeadDeg, relAngle - 14, relAngle + 34) : 0;
    const scanPing = pingWindow > 0 && pingWindow < 1 ? Math.sin(pingWindow * Math.PI) : 0;

    arcPhysics[arc.id] = { elevate, detach, returnGlow, aiReveal, scanPing };
  }

  // Smooth selected GB counter + subtle capsule intake pulse on each include
  const gbStops = [
    { at: 11.45, from: 0, to: 41.2 },
    { at: 12.22, from: 41.2, to: 77.6 },
    { at: 12.95, from: 77.6, to: 102.2 },
    { at: 14.72, from: 102.2, to: 123.6 },
    { at: 15.35, from: 123.6, to: 99.0 },
  ];
  let selectedGb = 0;
  let capsulePulseT = 0;
  for (const st of gbStops) {
    if (t >= st.at) {
      selectedGb = lerp(st.from, st.to, easeOutCubic(rangeT(t, st.at, st.at + 0.36)));
    }
    if (st.at < 15.0 && t >= st.at + 0.16 && t <= st.at + 0.62) {
      capsulePulseT = Math.max(capsulePulseT, Math.sin(rangeT(t, st.at + 0.16, st.at + 0.62) * Math.PI));
    }
  }
  const selectedIds = OFFER_IDS.filter((id) => itemStates[id] === 'included');
  const devcacheUndone = t >= 15.35;
  const devcacheUndoT = easeOutCubic(rangeT(t, 15.35, 15.72));

  // Inline AI Q&A inside Downloads Offer Card
  const qaOpenT = easeOutCubic(rangeT(t, 13.68, 14.02)) * (t < 16.3 ? 1 : 0);
  const qaStreamT = clamp01(rangeT(t, 13.92, 14.56));
  const undoToastT =
    t >= 15.35 && t < 16.30
      ? easeOutCubic(rangeT(t, 15.35, 15.56)) * (1 - smoothstep(rangeT(t, 16.08, 16.30)))
      : 0;

  // --- 7. Act 5: In-Ring Satellite Confirmation, Vortex Release & The Big Exhale (16.25 -> 21.00) ---
  const confirmBarT =
    smoothstep(rangeT(t, 16.52, 16.92)) * (1 - smoothstep(rangeT(t, 17.38, 17.65)));
  const confirmFloat = smoothstep(rangeT(t, 16.30, 16.92));
  const releaseSweepT = easeInOutCubic(rangeT(t, 17.42, 18.58)); // 0 -> 1 vortex sweep
  const isReleasing = t >= 17.40 && t < 18.65;
  const celebrationT = easeOutCubic(rangeT(t, 18.65, 19.25));

  const freedDisplayGb =
    t < 17.42
      ? 0
      : t < 18.62
        ? releaseSweepT * 99.0
        : 99.0;
  const currentUsedGb = lerp(441.2, 342.2, exhaleT);
  const currentFreeGb = lerp(70.8, 169.8, exhaleT);
  const currentUsedPct = lerp(86.2, 66.8, exhaleT);

  // --- 8. Living Orange Blade Target Angle (Continuous across ALL 21 seconds!) ---
  // Logo rests at center angle = (303.5 + 334.5)/2 = 319° = -41°
  let bladeCenterDeg = -41;
  if (driveDT > 0.01) {
    // Swings smoothly into D: drive open horizon (-68°)
    bladeCenterDeg = lerp(-41, -68, driveDT);
  }
  if (drillT > 0.01) {
    // Spotlights cleanly in the open channel just above Adobe (-24°) without covering the elevated sector!
    bladeCenterDeg = lerp(bladeCenterDeg, -24, drillT);
  }
  if (t >= 7.25 && t < 10.55) {
    // Sweeps smoothly 360° around the entire ring scanning every sector!
    bladeCenterDeg = -41 + aiScanSweepT * 360;
  } else if (t >= 10.55 && t < 16.30) {
    // Points gracefully toward whichever candidate arc AI is proactively offering!
    const offerAngles = { adobe: 2, winold: 35, devcache: 62, downloads: 85 };
    const a1 = lerpAngle(-41, offerAngles.adobe, easeInOutCubic(rangeT(t, 10.55, 11.08)));
    const a2 = lerpAngle(a1, offerAngles.winold, easeInOutCubic(rangeT(t, 11.65, 12.05)));
    const a3 = lerpAngle(a2, offerAngles.devcache, easeInOutCubic(rangeT(t, 12.38, 12.78)));
    const a4 = lerpAngle(a3, offerAngles.downloads, easeInOutCubic(rangeT(t, 13.12, 13.52)));
    // Affectionate glance toward devcache when user undoes it at 15.35 (pauses in open slot at 44° so returning sector stays 100% unobstructed!)
    const a5 = lerpAngle(a4, 44, Math.sin(clamp01(rangeT(t, 15.32, 16.02)) * Math.PI) * 0.85);
    bladeCenterDeg = a5;
  } else if (t >= 16.30 && t < 17.42) {
    // Returns to top-right poised rest during floating satellite confirmation
    bladeCenterDeg = lerpAngle(85, -41, easeInOutCubic(rangeT(t, 16.30, 16.92)));
  } else if (t >= 17.42) {
    // Triumphant 360° release sweep, then settles gracefully along the top crest of the emerald horizon (-50°)!
    const releaseRot = -41 + releaseSweepT * 360;
    const settleRest = lerp(0, -9, easeInOutCubic(rangeT(t, 18.48, 19.35)));
    bladeCenterDeg = releaseRot + settleRest;
  }

  // Active particle flight stream when an arc detaches into Capsule or returns to Ring!
  let flyingStream = null;
  for (const id of OFFER_IDS) {
    const start = includeTimes[id];
    if (t >= start && t <= start + 0.54) {
      flyingStream = {
        id,
        dir: 'toCapsule',
        progress: easeOutCubic(rangeT(t, start, start + 0.54)),
      };
    }
  }
  if (t >= 15.35 && t <= 15.96) {
    flyingStream = {
      id: 'devcache',
      dir: 'toRing',
      progress: easeOutCubic(rangeT(t, 15.35, 15.96)),
    };
  }

  // Current chapter beat
  let chapter = CHAPTERS[0];
  for (const ch of CHAPTERS) {
    if (t >= ch.start && t <= ch.end) {
      chapter = ch;
      break;
    }
  }
  if (t > CHAPTERS[CHAPTERS.length - 1].end) chapter = CHAPTERS[CHAPTERS.length - 1];

  const cursor = sampleCursor(time, dt);

  return {
    t,
    splashEnd,
    splashAlpha,
    livingRingAlpha,
    bloomT,
    splitT,
    chromeRevealT,
    splashMetaAlpha,
    scanProg,
    mftCount,
    mftElapsedSec,
    breath,
    thinkPulse,
    stageModeShift,
    confirmCompactT,
    confirmFloat,
    ringCx,
    ringCy,
    ringROut,
    ringRIn,
    coreDiscR,
    driveDT,
    activeDrive,
    drillT,
    drillBarT,
    aiAwakenRippleT,
    aiModeT,
    aiScanSweepT,
    aiThinkingActive,
    aiScanDoneT,
    shieldT,
    offerStageT,
    activeOfferId,
    offerCardEnterT,
    itemStates,
    arcPhysics,
    selectedIds,
    selectedGb,
    capsulePulseT,
    devcacheUndone,
    devcacheUndoT,
    qaOpenT,
    qaStreamT,
    undoToastT,
    confirmBarT,
    releaseSweepT,
    isReleasing,
    exhaleT,
    celebrationT,
    freedDisplayGb,
    currentUsedGb,
    currentFreeGb,
    currentUsedPct,
    bladeCenterDeg,
    flyingStream,
    chapter,
    cursor,
  };
}
