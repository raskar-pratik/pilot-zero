import { useEffect } from 'react';
import { IconCheck, IconClose } from '@/components/Icons';
import { Kbd } from '@/components/Kbd';
import { usePilotZeroStore } from '@/lib/store';
import type { OverlayAnnotation } from '@/lib/types';

const toSvg = (v: number): number => Math.max(0, Math.min(1000, v));

const PRIMARY_ORANGE = '#FF4F00';
const SECONDARY_INK = '#F4F4F0';
const HALO_INK = '#111113';

/** Swiss registration corner brackets with dual-keyline halo for light/dark wallpaper legibility. */
function CornerBrackets({
  x,
  y,
  w,
  h,
  stroke,
  pulse = false,
  showCenter = false,
}: {
  x: number;
  y: number;
  w: number;
  h: number;
  stroke: string;
  pulse?: boolean;
  showCenter?: boolean;
}) {
  const len = Math.max(8, Math.min(22, Math.min(w, h) * 0.28));
  const cx = x + w / 2;
  const cy = y + h / 2;
  const path = [
    `M ${x} ${y + len} L ${x} ${y} L ${x + len} ${y}`,
    `M ${x + w - len} ${y} L ${x + w} ${y} L ${x + w} ${y + len}`,
    `M ${x + w} ${y + h - len} L ${x + w} ${y + h} L ${x + w - len} ${y + h}`,
    `M ${x + len} ${y + h} L ${x} ${y + h} L ${x} ${y + h - len}`,
  ].join(' ');

  return (
    <g className={pulse ? 'pz-bracket-pulse' : undefined}>
      {/* Halo outer keyline */}
      <path d={path} fill="none" stroke={HALO_INK} strokeWidth={5} strokeLinecap="square" strokeLinejoin="miter" />
      {/* Sharp primary vector stroke */}
      <path d={path} fill="none" stroke={stroke} strokeWidth={2.2} strokeLinecap="square" strokeLinejoin="miter" />
      {showCenter && (
        <>
          <line x1={cx - 6} y1={cy} x2={cx + 6} y2={cy} stroke={HALO_INK} strokeWidth={4} />
          <line x1={cx} y1={cy - 6} x2={cx} y2={cy + 6} stroke={HALO_INK} strokeWidth={4} />
          <line x1={cx - 6} y1={cy} x2={cx + 6} y2={cy} stroke={stroke} strokeWidth={1.6} />
          <line x1={cx} y1={cy - 6} x2={cx} y2={cy + 6} stroke={stroke} strokeWidth={1.6} />
        </>
      )}
    </g>
  );
}

/** Solid matte #111113 inline SVG drafting tag with 6x6 #FF4F00 square pip. */
function DraftingTag({ x, y, label }: { x: number; y: number; label: string }) {
  const estWidth = Math.max(72, label.length * 6.8 + 26);
  const tagX = Math.max(8, Math.min(1000 - estWidth - 8, x - estWidth / 2));
  const tagY = Math.max(8, Math.min(968, y));
  return (
    <g transform={`translate(${tagX}, ${tagY})`}>
      <rect width={estWidth} height={22} rx={4} fill={HALO_INK} stroke="#27272A" strokeWidth={1} />
      <rect x={7} y={8} width={6} height={6} fill={PRIMARY_ORANGE} />
      <text
        x={19}
        y={14.5}
        fill={SECONDARY_INK}
        fontSize={10.5}
        fontWeight={600}
        fontFamily="Geist Mono, SF Mono, Cascadia Mono, ui-monospace, monospace"
      >
        {label}
      </text>
    </g>
  );
}

function renderAnnotation(ann: OverlayAnnotation) {
  switch (ann.shape) {
    case 'ring': {
      // Precision Swiss corner-registration reticle replacing neon circles.
      const cx = toSvg(ann.center.x);
      const cy = toSvg(ann.center.y);
      const half = Math.max(18, Math.min(90, ann.radius));
      const x = cx - half;
      const y = cy - half;
      return (
        <g key={ann.id}>
          <CornerBrackets
            x={x}
            y={y}
            w={half * 2}
            h={half * 2}
            stroke={PRIMARY_ORANGE}
            pulse={ann.pulse}
            showCenter
          />
          {ann.label && <DraftingTag x={cx} y={y - 28} label={ann.label} />}
        </g>
      );
    }
    case 'rect': {
      const x = toSvg(ann.rect.x);
      const y = toSvg(ann.rect.y);
      const w = Math.max(10, Math.min(1000 - x, ann.rect.width));
      const h = Math.max(10, Math.min(1000 - y, ann.rect.height));
      return (
        <g key={ann.id}>
          {/* Dual-keyline bounding frame */}
          <rect x={x} y={y} width={w} height={h} fill={PRIMARY_ORANGE} fillOpacity={0.07} stroke={HALO_INK} strokeWidth={4} />
          <rect x={x} y={y} width={w} height={h} fill="none" stroke={SECONDARY_INK} strokeWidth={1.25} strokeDasharray="6 4" />
          <CornerBrackets x={x} y={y} w={w} h={h} stroke={PRIMARY_ORANGE} />
          {ann.label && <DraftingTag x={x + w / 2} y={y - 28} label={ann.label} />}
        </g>
      );
    }
    case 'arrow': {
      const x1 = toSvg(ann.from.x);
      const y1 = toSvg(ann.from.y);
      const x2 = toSvg(ann.to.x);
      const y2 = toSvg(ann.to.y);
      const mx = (x1 + x2) / 2;
      const my = (y1 + y2) / 2 - 22;
      const markerHalo = `arrow-halo-${ann.id}`;
      const markerTip = `arrow-tip-${ann.id}`;
      const pathD = `M ${x1} ${y1} Q ${mx} ${my} ${x2} ${y2}`;
      return (
        <g key={ann.id}>
          <defs>
            <marker id={markerHalo} viewBox="0 0 12 12" refX="8.5" refY="6" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
              <path d="M 0 0 L 12 6 L 0 12 z" fill={HALO_INK} />
            </marker>
            <marker id={markerTip} viewBox="0 0 10 10" refX="8" refY="5" markerWidth="5.5" markerHeight="5.5" orient="auto-start-reverse">
              <path d="M 0 0 L 10 5 L 0 10 z" fill={PRIMARY_ORANGE} />
            </marker>
          </defs>
          <path d={pathD} fill="none" stroke={HALO_INK} strokeWidth={5} strokeLinecap="square" markerEnd={`url(#${markerHalo})`} />
          <path d={pathD} fill="none" stroke={PRIMARY_ORANGE} strokeWidth={2.2} strokeLinecap="square" markerEnd={`url(#${markerTip})`} />
          {ann.label && <DraftingTag x={mx} y={my - 26} label={ann.label} />}
        </g>
      );
    }
    case 'laser_cursor': {
      if (!ann.active) return null;
      const x = toSvg(ann.point.x);
      const y = toSvg(ann.point.y);
      return (
        <g key="laser-cursor">
          <CornerBrackets x={x - 14} y={y - 14} w={28} h={28} stroke={PRIMARY_ORANGE} showCenter />
        </g>
      );
    }
    case 'callout':
      return null;
  }
}

export function OverlayHudApp() {
  const { annotations, approvalBanner, initListeners, approve, reject } = usePilotZeroStore();

  useEffect(() => {
    let cleanup = () => {};
    void initListeners().then((fn) => {
      cleanup = fn;
    });
    return () => cleanup();
  }, [initListeners]);

  const callouts = annotations.filter(
    (a): a is Extract<OverlayAnnotation, { shape: 'callout' }> => a.shape === 'callout'
  );

  return (
    <div className="pointer-events-none relative h-screen w-screen overflow-hidden bg-transparent select-none">
      {/* Vector Technical Drafting Layer */}
      <svg
        viewBox="0 0 1000 1000"
        preserveAspectRatio="none"
        className="absolute inset-0 h-full w-full"
      >
        {annotations.map(renderAnnotation)}

        {/* Dual-keyline target bracket around Tier-2 Safety Gate target */}
        {approvalBanner?.target_rect && (
          <g>
            <rect
              x={toSvg(approvalBanner.target_rect.x)}
              y={toSvg(approvalBanner.target_rect.y)}
              width={Math.max(12, approvalBanner.target_rect.width)}
              height={Math.max(12, approvalBanner.target_rect.height)}
              fill={PRIMARY_ORANGE}
              fillOpacity={0.1}
              stroke={HALO_INK}
              strokeWidth={4}
            />
            <CornerBrackets
              x={toSvg(approvalBanner.target_rect.x)}
              y={toSvg(approvalBanner.target_rect.y)}
              w={Math.max(12, approvalBanner.target_rect.width)}
              h={Math.max(12, approvalBanner.target_rect.height)}
              stroke={PRIMARY_ORANGE}
              pulse
            />
          </g>
        )}
      </svg>

      {/* Solid Matte Callout Tags */}
      {callouts.map((c) => (
        <div
          key={c.id}
          className="pz-hud-card pz-animate-enter absolute max-w-[264px] border-l-[3px] border-l-[#FF4F00] px-3 py-2 text-[#F4F4F0]"
          style={{
            left: `${Math.min(80, Math.max(2, c.anchor.x / 10))}%`,
            top: `${Math.min(84, Math.max(6, c.anchor.y / 10))}%`,
          }}
        >
          <div className="flex items-center gap-1.5 font-mono text-[10px] font-semibold tracking-wider text-[#F4F4F0] uppercase">
            <span className="h-[6px] w-[6px] shrink-0 bg-[#FF4F00]" />
            <span>{c.title}</span>
          </div>
          <div className="mt-1 text-[12px] leading-snug text-[#A1A1AA]">{c.body}</div>
        </div>
      ))}

      {/* Tier-2 Safety Confirmation Banner */}
      {approvalBanner && (
        <div className="pointer-events-auto absolute bottom-10 left-1/2 -translate-x-1/2">
          <div className="pz-hud-card pz-animate-enter flex min-w-[460px] max-w-[600px] flex-col gap-3 border-l-[3px] border-l-[#FF4F00] px-5 py-4 text-[#F4F4F0]">
            <div className="flex items-center justify-between gap-4">
              <div className="flex items-center gap-2 font-mono text-[11px] font-semibold tracking-wider text-[#F4F4F0] uppercase">
                <span className="h-[6px] w-[6px] shrink-0 bg-[#FF4F00]" />
                <span>SAFETY GATE · CONFIRMATION REQUIRED</span>
              </div>
              <span className="rounded-[4px] border border-[#27272A] bg-[#18181B] px-1.5 py-[2px] font-mono text-[10px] text-[#8E8E93] uppercase">
                {approvalBanner.category.replaceAll('_', ' ')}
              </span>
            </div>

            <div className="text-[13px] leading-snug text-[#F4F4F0]">
              {approvalBanner.reason}
              {approvalBanner.action_summary && (
                <span className="mt-1 block font-mono text-[11px] text-[#8E8E93]">
                  {approvalBanner.action_summary}
                </span>
              )}
            </div>

            <div className="flex items-center justify-end gap-2 border-t border-[#27272A] pt-3">
              <button
                type="button"
                onClick={() => void reject(approvalBanner.approval_id)}
                className="pz-btn flex items-center gap-1.5 rounded-[4px] border border-[#2E2E32] bg-[#1C1C1F] px-3 py-1.5 text-[12px] font-medium text-[#F4F4F0] hover:bg-[#27272A]"
              >
                <IconClose size={13} />
                <span>Cancel</span>
                <Kbd variant="dark">Esc</Kbd>
              </button>
              <button
                type="button"
                onClick={() => void approve(approvalBanner.approval_id)}
                className="pz-btn flex items-center gap-1.5 rounded-[4px] bg-[#FF4F00] px-3 py-1.5 text-[12px] font-semibold text-[#111113] hover:opacity-90"
              >
                <IconCheck size={13} />
                <span>Approve</span>
                <Kbd variant="accent">Enter</Kbd>
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
