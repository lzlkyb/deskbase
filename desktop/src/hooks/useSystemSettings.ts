import { useMutation, useQuery, useQueryClient, useIsMutating } from "@tanstack/react-query";
import { invoke } from "../lib/tauri";
import { toast } from "../components/ui/toast";

type Config = { autostartEnabled: boolean; releaseWebviewOnClose: boolean };
const key = ["system-settings"];

export async function readSettings(): Promise<Config> {
  const [config, enabled] = await Promise.all([invoke<Config>("get_config"), invoke<boolean>("get_autostart")]);
  return { ...config, autostartEnabled: enabled };
}

export async function saveSettings(patch: Partial<Config>) {
  // 串行读取最新配置，避免页面卸载后未完成的写入被新页面的旧快照覆盖。
  const config = await readSettings();
  if (patch.autostartEnabled !== undefined) {
    config.autostartEnabled = await invoke<boolean>("set_autostart", { enabled: patch.autostartEnabled });
  }
  if (patch.releaseWebviewOnClose !== undefined) config.releaseWebviewOnClose = patch.releaseWebviewOnClose;
  await invoke("save_config", { config });
  return config;
}

export function useSystemSettings() {
  const client = useQueryClient();
  const query = useQuery({ queryKey: key, queryFn: readSettings, staleTime: 0, retry: false });
  const saving = useIsMutating({ mutationKey: key });
  const mutation = useMutation({ mutationKey: key, scope: { id: key[0] }, mutationFn: saveSettings,
    onSuccess: (config) => client.setQueryData(key, config),
    onError: (e) => { toast("保存设置失败，已重新读取系统状态。" + String(e), "error"); },
    onSettled: () => client.invalidateQueries({ queryKey: key }),
  });
  return { config: query.data, save: mutation.mutate, busy: !query.data || query.isFetching || !!saving,
    failed: query.isError, retry: () => void query.refetch() };
}
