import { useQuery } from "@tanstack/react-query";
import { APP_INFO, CHANGELOG } from "../../lib/about";
import { invoke, invokeOrToast } from "../../lib/tauri";
import { useUpdate } from "../../contexts/UpdateContext";
import { SettingsRow } from "../ui/SettingsRow";
import { Card } from "../ui/card";
import { Button } from "../ui/button";
import { Icon } from "../ui/icon";

export function InstallRow() {
  const { data } = useQuery({ queryKey: ["install-dir"], queryFn: () => invoke<string>("install_dir"),
    staleTime: Infinity, retry: false });
  return <SettingsRow id="install" label="安装目录" sub={data || "在文件管理器中查看应用位置"}
    control={<Button variant="outline" size="sm" onClick={() => void invokeOrToast("reveal_install_dir", undefined, "打开安装目录失败")}>
      <Icon name="folder" size={16} />打开
    </Button>} />;
}

export function HomeTab({ version, onSettings }: { version?: string; onSettings: () => void }) {
  const { status, manualCheckForUpdate, openUpdateNotes, restart } = useUpdate();
  const latest = CHANGELOG[0];
  const label = { available: "查看更新", checking: "检查中…", downloading: "下载中…", ready: "立即重启",
    idle: "检查更新", uptodate: "已是最新", error: "检查更新" }[status];
  return <section className="shell-page">
    <div className="flex items-center justify-between gap-3">
      <div><h1>{APP_INFO.name}</h1><p className="text-xs text-muted-foreground">{APP_INFO.description}</p></div>
      <Button variant="ghost" disabled={status === "checking" || status === "downloading"}
        onClick={status === "available" ? openUpdateNotes : status === "ready" ? restart : manualCheckForUpdate}>
        <Icon name="refresh" size={16} />{label}
      </Button>
    </div>
    <Card className="shell-group">
      <SettingsRow label="当前版本" sub={latest && "最近更新 · " + latest.date}
        control={<span className="text-sm tabular-nums">v{version ?? latest?.version ?? "—"}</span>} />
      <InstallRow />
    </Card>
    <Button variant="ghost" onClick={onSettings}><Icon name="settings" size={16} />打开设置</Button>
  </section>;
}
