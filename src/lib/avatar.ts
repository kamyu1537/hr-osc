import { invoke } from '@tauri-apps/api/core';
import type { IConfig } from './config';
import { refreshHeartRate } from './service';
import { useAvatarMax } from './states';

function apply(value: number | null) {
  if (value === useAvatarMax.getState()) return;
  useAvatarMax.setState(value);
  refreshHeartRate();
}

export const resetAvatarMax = () => apply(null);

export function watchAvatar(config: IConfig) {
  const { osc_client_host: host, osc_client_port: port, osc_path_max: path } = config;
  if (!['localhost', '127.0.0.1', '::1'].includes(host.toLowerCase())) return;

  let active = true;
  let timer: ReturnType<typeof setTimeout>;
  async function poll() {
    const deadline = new Promise<null>((resolve) => {
      timer = setTimeout(() => resolve(null), 1000);
    });
    const value = await Promise.race([
      invoke<number | null>('avatar_max', { port, path }).catch(() => null),
      deadline,
    ]);
    if (!active) return;
    clearTimeout(timer);
    apply(value !== null && Number.isInteger(value) && value > 0 && value <= 2147483647 ? value : null);
    timer = setTimeout(poll, 1000);
  }

  poll();
  return () => {
    active = false;
    clearTimeout(timer);
  };
}
