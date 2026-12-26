import { afterEach, expect, it, vi } from 'vitest';

afterEach(() => {
  vi.unstubAllEnvs();
  vi.resetModules();
});

it('keeps unsupported preferences without starting a native background task for them', async () => {
  vi.stubEnv('VITE_MAAPETIT_NATIVE', '1');
  const native = await import('../src/types/exploration');
  const saved = native.normalizeExplorationSettings({ AssistDialogue: false, AssistHarvestStats: false, AssistRhythm: true });
  expect(saved.AssistRhythm).toBe(true);
  expect(native.explorationFeatures.some(({ key }) => key === 'AssistRhythm')).toBe(false);
  expect(native.hasAgentExploration(saved)).toBe(false);
  expect(native.hasAgentExploration({ ...saved, AssistPickup: true })).toBe(true);

  vi.resetModules();
  vi.stubEnv('VITE_MAAPETIT_NATIVE', '0');
  const regular = await import('../src/types/exploration');
  expect(regular.hasAgentExploration(regular.normalizeExplorationSettings(saved))).toBe(true);
});
