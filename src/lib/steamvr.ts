import { invoke } from '@tauri-apps/api/core';

export type SteamVrAutostartState = 'unsupported' | 'unavailable' | 'disabled' | 'enabled';

export const getSteamVrAutostart = () => invoke<SteamVrAutostartState>('get_steamvr_autostart');

export const setSteamVrAutostart = (enabled: boolean) =>
  invoke<SteamVrAutostartState>('set_steamvr_autostart', { enabled });
