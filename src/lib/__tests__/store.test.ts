import { describe, expect, it } from 'vitest';
import { usePilotZeroStore } from '../store';
import { DEFAULT_SETTINGS, DEFAULT_SNAPSHOT } from '../types';

describe('Pilot Zero frontend store & protocol invariants', () => {
  it('initializes with safe Act mode and default Gemini Helium preset', () => {
    expect(DEFAULT_SETTINGS.active_provider).toBe('gemini_helium');
    expect(DEFAULT_SETTINGS.gemini_helium_model).toBe('gemini-helium');
    expect(DEFAULT_SETTINGS.gemini_live_model).toBe('gemini-live-1');
    expect(DEFAULT_SETTINGS.enable_safety_gate).toBe(true);
    expect(DEFAULT_SETTINGS.debug_trace_enabled).toBe(false);
    expect(DEFAULT_SNAPSHOT.state.kind).toBe('idle');
  });

  it('applies overlay annotations and clears them cleanly on clear_all', () => {
    const store = usePilotZeroStore.getState();
    store.applyOverlayCommand({
      cmd: 'set_annotations',
      annotations: [
        {
          shape: 'ring',
          id: 'ring-1',
          center: { x: 500, y: 500 },
          radius: 36,
          color: '#38bdf8',
          label: 'Click here',
          pulse: true,
        },
      ],
    });
    expect(usePilotZeroStore.getState().annotations).toHaveLength(1);

    store.applyOverlayCommand({
      cmd: 'show_approval',
      banner: {
        approval_id: 'appr-1',
        tier: 'high',
        category: 'payment_or_checkout',
        reason: 'Confirm payment',
        action_summary: 'Pay Now',
        target_rect: { x: 400, y: 600, width: 140, height: 48 },
        expires_at_ms: Date.now() + 60_000,
      },
    });
    expect(usePilotZeroStore.getState().approvalBanner?.approval_id).toBe('appr-1');

    store.applyOverlayCommand({ cmd: 'clear_all' });
    expect(usePilotZeroStore.getState().annotations).toHaveLength(0);
    expect(usePilotZeroStore.getState().approvalBanner).toBeNull();
  });
});
