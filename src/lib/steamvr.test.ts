import { beforeEach, describe, expect, it, vi } from 'vitest';
import { getSteamVrAutostart, setSteamVrAutostart } from './steamvr';

const invokeMock = vi.hoisted(() => vi.fn());

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }));

describe('SteamVR autostart', () => {
  beforeEach(() => {
    invokeMock.mockReset();
  });

  it('reads the state from SteamVR', async () => {
    invokeMock.mockResolvedValue('unavailable');
    expect(await getSteamVrAutostart()).toBe('unavailable');
    expect(invokeMock).toHaveBeenCalledWith('get_steamvr_autostart');
  });

  it('turns autostart on', async () => {
    invokeMock.mockResolvedValue('enabled');
    expect(await setSteamVrAutostart(true)).toBe('enabled');
    expect(invokeMock).toHaveBeenCalledWith('set_steamvr_autostart', { enabled: true });
  });

  it('turns autostart off', async () => {
    invokeMock.mockResolvedValue('disabled');
    expect(await setSteamVrAutostart(false)).toBe('disabled');
    expect(invokeMock).toHaveBeenCalledWith('set_steamvr_autostart', { enabled: false });
  });

  it('passes a SteamVR error through', async () => {
    invokeMock.mockRejectedValue('AddApplicationManifest failed: VRApplicationError_InvalidManifest');
    await expect(setSteamVrAutostart(true)).rejects.toBe(
      'AddApplicationManifest failed: VRApplicationError_InvalidManifest'
    );
  });
});
