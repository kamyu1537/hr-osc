import { invoke } from '@tauri-apps/api/core';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { resetAvatarMax, watchAvatar } from './avatar';
import { defaultConfig } from './config';
import { disconnected, sendOscHeartRate } from './service';
import { useAvatarMax, useConfig } from './states';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

const query = vi.fn<() => Promise<number | null>>();
let stop: (() => void) | undefined;

beforeEach(() => {
  vi.useFakeTimers();
  query.mockReset().mockResolvedValue(null);
  vi.mocked(invoke).mockClear().mockImplementation(async <T>(command: string) =>
    (command === 'avatar_max' ? await query() : undefined) as T
  );
  useConfig.setState({ config: { ...defaultConfig } });
});

afterEach(() => {
  disconnected();
  stop?.();
  resetAvatarMax();
  vi.useRealTimers();
});

it('switches from Salt to a legacy avatar without another BPM sample or a settings write', async () => {
  query.mockResolvedValueOnce(150);
  stop = watchAvatar(defaultConfig);
  await vi.advanceTimersByTimeAsync(0);
  sendOscHeartRate(90);
  expect(useAvatarMax.getState()).toBe(150);
  await vi.advanceTimersByTimeAsync(1000);
  expect(useAvatarMax.getState()).toBeNull();
  expect(useConfig.getState().config?.max_heart_rate).toBe(200);
  const output = { host: '127.0.0.1', port: 9000, path: '/avatar/parameters/hr_percent' };
  const request = { port: 9000, path: '/avatar/parameters/hr_max' };
  expect(vi.mocked(invoke).mock.calls).toEqual([
    ['avatar_max', request],
    ['send_float', { ...output, value: 0.6 }],
    ['avatar_max', request],
    ['send_float', { ...output, value: 0.45 }],
  ]);
});

it('uses the saved max without querying local VRChat for a remote OSC destination', async () => {
  const config = { ...defaultConfig, osc_client_host: '192.0.2.1', max_heart_rate: 180 };
  useConfig.getState().setConfig(config);
  stop = watchAvatar(config);
  await vi.advanceTimersByTimeAsync(2000);
  sendOscHeartRate(90);
  expect(query).not.toHaveBeenCalled();
  expect(invoke).toHaveBeenCalledWith('send_float', {
    host: config.osc_client_host, port: 9000, path: config.osc_path_percent, value: 0.5,
  });
});

it('expires a slow request and ignores it after recovery', async () => {
  let resolve!: (value: number) => void;
  query.mockResolvedValueOnce(150).mockReturnValueOnce(new Promise((done) => { resolve = done; }))
    .mockResolvedValueOnce(180);
  stop = watchAvatar(defaultConfig);
  await vi.advanceTimersByTimeAsync(2000);
  expect(useAvatarMax.getState()).toBeNull();
  await vi.advanceTimersByTimeAsync(1000);
  resolve(120);
  await vi.advanceTimersByTimeAsync(0);
  expect(useAvatarMax.getState()).toBe(180);
});

it('ignores the previous session after reconnect with a custom path', async () => {
  let resolve!: (value: number) => void;
  query.mockReturnValueOnce(new Promise((done) => { resolve = done; })).mockResolvedValueOnce(160);
  stop = watchAvatar(defaultConfig);
  stop?.();
  resetAvatarMax();
  const path = '/avatar/parameters/custom';
  stop = watchAvatar({ ...defaultConfig, osc_path_max: path });
  await vi.advanceTimersByTimeAsync(0);
  resolve(150);
  await vi.advanceTimersByTimeAsync(0);
  expect(invoke).toHaveBeenLastCalledWith('avatar_max', { port: 9000, path });
  expect(useAvatarMax.getState()).toBe(160);
});

it('refreshes on source connection without sending a temporary fallback', async () => {
  query.mockResolvedValue(150);
  stop = watchAvatar(defaultConfig);
  await vi.advanceTimersByTimeAsync(0);
  sendOscHeartRate(90);
  stop?.();
  stop = watchAvatar(defaultConfig);
  await vi.advanceTimersByTimeAsync(0);
  expect(query).toHaveBeenCalledTimes(2);
  expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'send_float')).toHaveLength(1);
});

it('falls back to the latest saved setting on query failure and stops resending after disconnect', async () => {
  query.mockResolvedValueOnce(150).mockRejectedValueOnce(new Error('offline')).mockResolvedValueOnce(180);
  stop = watchAvatar(defaultConfig);
  await vi.advanceTimersByTimeAsync(0);
  sendOscHeartRate(90);
  useConfig.getState().setConfig({ ...defaultConfig, max_heart_rate: 180 });
  await vi.advanceTimersByTimeAsync(1000);
  expect(invoke).toHaveBeenLastCalledWith('send_float', expect.objectContaining({ value: 0.5 }));
  disconnected();
  await vi.advanceTimersByTimeAsync(1000);
  expect(useAvatarMax.getState()).toBe(180);
  expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'send_float')).toHaveLength(2);
});
