import { LOGO_COLORS, computeSplashFrame, paintLogoSplash } from './logoSplash.js';
import { buildLayout } from './layout.js';
import { computeState } from './state.js';
import {
  paintBackdrop,
  paintBrand,
  paintBubbles,
  paintCursor,
  paintFilesPage,
  paintNav,
  paintOverview,
  paintRecyclePage,
  paintSpirit,
  paintSplashCaption,
  paintVoice,
} from './ui.js';
import { setPixelRatio } from './kit.js';
import {
  DRIVE_SCAN_DEMO_DRIVES,
  DRIVE_SCAN_DEMO_PARAMS,
  createDriveScanDemo,
  mountDriveScanDemo,
} from './driveScanDemo.js';

export { DRIVE_SCAN_DEMO_DRIVES, DRIVE_SCAN_DEMO_PARAMS, createDriveScanDemo, mountDriveScanDemo };

export default function ({ root, width, height, pixelRatio = 1, mode = 'classic', ...rest }) {
  if (mode === 'driveScan') {
    return mountDriveScanDemo({ root, width, height, pixelRatio, ...rest });
  }
  const canvas = document.createElement('canvas');
  canvas.style.width = `${width}px`;
  canvas.style.height = `${height}px`;
  canvas.style.display = 'block';
  canvas.width = Math.round(width * pixelRatio);
  canvas.height = Math.round(height * pixelRatio);

  const ctx = canvas.getContext('2d');
  // 概览页退场 / 回场时整页一起淡出：先画到离屏层，再带透明度贴回来（组透明度，不会透出内部元素）
  const layer = document.createElement('canvas');
  layer.width = canvas.width;
  layer.height = canvas.height;
  const lctx = layer.getContext('2d');

  setPixelRatio(pixelRatio);
  root.style.margin = '0';
  root.style.overflow = 'hidden';
  root.append(canvas);

  let L = null;
  let layoutBrand = null;

  return {
    prepareFrame(time, values = {}) {
      const initialHold = values.initialHold ?? 0.16;
      const sweepDuration = values.sweepDuration ?? 2.0;
      const sweepGamma = values.sweepGamma ?? 0.74;
      const logoScale = values.logoScale ?? 1.25;
      const backdrop = values.backdrop ?? 'ceramic';
      const accent = values.accent ?? '#f25408';
      const brandName = values.brandName ?? '大扫货';

      if (!L || layoutBrand !== brandName) {
        L = buildLayout(ctx, width, height, brandName);
        layoutBrand = brandName;
      }

      const t0 = initialHold + sweepDuration;
      const frame = computeSplashFrame(time, { initialHold, sweepDuration, sweepGamma });
      const S = computeState(time, t0, L, values);

      ctx.save();
      ctx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
      ctx.clearRect(0, 0, width, height);
      paintBackdrop(ctx, width, height, backdrop);

      LOGO_COLORS.bladeOrange = accent;
      if (time >= t0) {
        // 100% 之后圆环本体接管；Logo 以完全相同的几何叠在上面淡出，交接无痕
        if (S.ovA > 0.003) {
          const sh = S.ovShift;
          if (S.ovA > 0.999 && sh.dx === 0 && sh.dy === 0 && sh.s === 1) {
            paintOverview(ctx, L, S);
          } else {
            lctx.setTransform(pixelRatio, 0, 0, pixelRatio, 0, 0);
            lctx.clearRect(0, 0, width, height);
            paintOverview(lctx, L, S);
            ctx.save();
            ctx.globalAlpha = S.ovA;
            ctx.translate(width / 2 + sh.dx, height / 2 + sh.dy);
            ctx.scale(sh.s, sh.s);
            ctx.translate(-width / 2, -height / 2);
            ctx.drawImage(layer, 0, 0, width, height);
            ctx.restore();
          }
        }
        if (S.filesA > 0.003) paintFilesPage(ctx, L, S);
        if (S.recA > 0.003) paintRecyclePage(ctx, L, S);
        paintBrand(ctx, S);
        paintVoice(ctx, S);
        paintNav(ctx, L, S);
        paintSpirit(ctx, S);
        paintBubbles(ctx, L, S);
        paintCursor(ctx, S);
        if (S.logoAlpha > 0.003) {
          paintLogoSplash(ctx, S.poseC.cx, S.poseC.cy, frame, S.rOut / 84, S.logoAlpha);
        }
      } else {
        paintLogoSplash(ctx, width / 2, height / 2, frame, logoScale, 1);
      }
      if (values.splashCaption !== false) paintSplashCaption(ctx, S, frame, width, height);
      ctx.restore();
    },

    dispose() {
      canvas.remove();
    },
  };
}
