import { useEffect } from 'react';
import { ShieldAlert } from 'lucide-react';
import { usePilotZeroStore } from '@/lib/store';
import type { OverlayAnnotation } from '@/lib/types';

/** Converts canonical [0, 1000] normalized coords into SVG viewBox [0, 1000] coords. */
const toSvg = (v: number): number => Math.max(0, Math.min(1000, v));

function renderAnnotation(ann: OverlayAnnotation) {
  switch (ann.shape) {
    case 'ring': {
      const cx = toSvg(ann.center.x);
      const cy = toSvg(ann.center.y);
      const r = Math.max(10, Math.min(120, ann.radius));
      return (
        <g key={ann.id}>
          <circle
            cx={cx}
            cy={cy}
            r={r}
            fill="none"
            stroke={ann.color}
            strokeWidth={3.2}
            className={ann.pulse ? 'animate-pulse-ring' : undefined}
          />
          <circle cx={cx} cy={cy} r={r * 0.22} fill={ann.color} opacity={0.85} />
          {ann.label && (
            <g transform={`translate(${cx}, ${Math.max(24, cy - r - 10)})`}>
              <rect
                x={-Math.max(36, ann.label.length * 3.8 + 12)}
                y={-15}
                width={Math.max(72, ann.label.length * 7.6 + 24)}
                height={24}
                rx={8}
                fill="rgba(17,17,19,0.94)"
                stroke={ann.color}
                strokeWidth={1.2}
              />
              <text
                textAnchor="middle"
                dominantBaseline="central"
                y={-3}
                fill="#F4F4F0"
                fontSize={12}
                fontWeight={600}
              >
                {ann.label}
              </text>
            </g>
          )}
        </g>
      );
    }
    case 'rect': {
      const x = toSvg(ann.rect.x);
      const y = toSvg(ann.rect.y);
      const w = Math.max(4, Math.min(1000 - x, ann.rect.width));
      const h = Math.max(4, Math.min(1000 - y, ann.rect.height));
      return (
        <g key={ann.id}>
          <rect
            x={x}
            y={y}
            width={w}
            height={h}
            rx={6}
            fill={ann.color}
            fillOpacity={ann.fill_opacity}
            stroke={ann.color}
            strokeWidth={2.4}
          />
          {ann.label && (
            <text
              x={x + 6}
              y={Math.max(16, y - 6)}
              fill={ann.color}
              fontSize={12}
              fontWeight={700}
              style={{ paintOrder: 'stroke', stroke: '#111113', strokeWidth: '4px' }}
            >
              {ann.label}
            </text>
          )}
        </g>
      );
    }
    case 'arrow': {
      const x1 = toSvg(ann.from.x);
      const y1 = toSvg(ann.from.y);
      const x2 = toSvg(ann.to.x);
      const y2 = toSvg(ann.to.y);
      const mx = (x1 + x2) / 2;
      const my = (y1 + y2) / 2 - 28;
      const markerId = `arrow-${ann.id}`;
      return (
        <g key={ann.id}>
          <defs>
            <marker
              id={markerId}
              viewBox="0 0 10 10"
              refX="8"
              refY="5"
              markerWidth="6"
              markerHeight="6"
              orient="auto-start-reverse"
            >
              <path d="M 0 0 L 10 5 L 0 10 z" fill={ann.color} />
            </marker>
          </defs>
          <path
            d={`M ${x1} ${y1} Q ${mx} ${my} ${x2} ${y2}`}
            fill="none"
            stroke={ann.color}
            strokeWidth={3}
            strokeLinecap="round"
            markerEnd={`url(#${markerId})`}
          />
          {ann.label && (
            <text
              x={mx}
              y={Math.max(18, my - 6)}
              textAnchor="middle"
              fill="#f8fafc"
              fontSize={12}
              fontWeight={600}
              style={{ paintOrder: 'stroke', stroke: '#111113', strokeWidth: '4px' }}
            >
              {ann.label}
            </text>
          )}
        </g>
      );
    }
    case 'laser_cursor': {
      if (!ann.active) return null;
      const x = toSvg(ann.point.x);
      const y = toSvg(ann.point.y);
      return (
        <g key="laser-cursor">
          <circle cx={x} cy={y} r={14} fill="rgba(56,189,248,0.22)" stroke="#38bdf8" strokeWidth={1.8} />
          <circle cx={x} cy={y} r={4} fill="#38bdf8" />
        </g>
      );
    }
    case 'callout':
      // Callouts are rendered as crisp HTML cards for sharp typography.
      return null;
  }
}

export function OverlayHudApp() {
  const { annotations, approvalBanner, initListeners } = usePilotZeroStore();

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
      {/* Vector Guide & Laser Layer */}
      <svg
        viewBox="0 0 1000 1000"
        preserveAspectRatio="none"
        className="absolute inset-0 h-full w-full"
      >
        {annotations.map(renderAnnotation)}

        {/* Amber highlight box around Tier-2 Safety Gate target */}
        {approvalBanner?.target_rect && (
          <g>
            <rect
              x={toSvg(approvalBanner.target_rect.x)}
              y={toSvg(approvalBanner.target_rect.y)}
              width={Math.max(8, approvalBanner.target_rect.width)}
              height={Math.max(8, approvalBanner.target_rect.height)}
              rx={6}
              fill="rgba(251,191,36,0.16)"
              stroke="#fbbf24"
              strokeWidth={3.2}
              strokeDasharray="8 4"
            />
          </g>
        )}
      </svg>

      {/* Crisp HTML Callout Cards */}
      {callouts.map((c) => (
        <div
          key={c.id}
          className="glass-card absolute max-w-[260px] rounded-xl border border-cyan-400/35 px-3 py-2 text-zinc-100"
          style={{
            left: `${Math.min(82, Math.max(2, c.anchor.x / 10))}%`,
            top: `${Math.min(84, Math.max(6, c.anchor.y / 10))}%`,
          }}
        >
          <div className="text-[12px] font-semibold text-cyan-300">{c.title}</div>
          <div className="mt-0.5 text-[11px] leading-snug text-zinc-300">{c.body}</div>
        </div>
      ))}

      {/* Tier-2 Safety Gate Confirmation Banner */}
      {approvalBanner && (
        <div className="absolute bottom-10 left-1/2 -translate-x-1/2">
          <div className="glass-card flex items-center gap-3 rounded-2xl border border-amber-400/50 bg-zinc-950/92 px-5 py-3.5 shadow-[0_0_40px_rgba(251,191,36,0.22)]">
            <div className="flex h-9 w-9 items-center justify-center rounded-xl bg-amber-400/20 text-amber-300">
              <ShieldAlert className="h-5 w-5" />
            </div>
            <div className="max-w-[420px]">
              <div className="flex items-center gap-2 text-[12px] font-semibold tracking-wide text-amber-300 uppercase">
                <span>Tier-2 Safety Gate</span>
                <span className="rounded bg-amber-400/15 px-1.5 py-0.5 text-[10px]">
                  {approvalBanner.category.replaceAll('_', ' ')}
                </span>
              </div>
              <div className="mt-0.5 text-[13px] text-zinc-100">{approvalBanner.reason}</div>
            </div>
            <div className="flex items-center gap-2 pl-2 text-[11px] font-medium">
              <kbd className="rounded-lg border border-amber-300/40 bg-amber-400/20 px-2 py-1 text-amber-100">
                Enter Approve
              </kbd>
              <kbd className="rounded-lg border border-white/15 bg-white/10 px-2 py-1 text-zinc-200">
                Esc Cancel
              </kbd>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
