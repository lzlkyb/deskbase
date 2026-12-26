import { useSyncExternalStore } from "react";
import { isWindows, releaseWebviewHint } from "../../lib/platform";
import { getAppearance, applyAppearance, subscribeAppearance } from "../../lib/appearance";
import { toggleTheme } from "../../lib/theme";
import { SettingsChoice } from "../ui/SettingsChoice";
import { useSystemSettings } from "../../hooks/useSystemSettings";
import { InstallRow } from "./HomeTab";
import { useEffect, useState } from "react";
import { invoke, invokeOrToast } from "../../lib/tauri";
import { toast } from "../ui/toast";
import { APP_INFO, CHANGELOG, CATEGORY_LABELS } from "../../lib/about";
import { Card } from "../ui/card";
import { Modal } from "../ui/Modal";
import { ToggleRow } from "../ui/ToggleRow";
import { SettingsRow } from "../ui/SettingsRow";
import { Button } from "../ui/button";

export function SettingsTab({ route, platform, onReadHistory }: {
  route: { anchor?: string }; platform?: string; onReadHistory: () => void;
}) {
  const [historyOpen, setHistoryOpen] = useState(false);
  const [creating, setCreating] = useState(false);
  const [section, setSection] = useState("general");
  const appearance = useSyncExternalStore(subscribeAppearance, getAppearance);
  const { config, save, busy, failed, retry } = useSystemSettings();
  const go = (id: string) => {
    const el = document.getElementById(id);
    if (!el) return;
    setSection(el.closest("[data-group]")?.id ?? id);
    el.focus({ preventScroll: true });
    el.scrollIntoView({ block: "nearest" });
  };
  useEffect(() => {
    if (route.anchor === "history") setHistoryOpen(true);
    else if (route.anchor) go(route.anchor);
  }, [route]);
  useEffect(() => { if (historyOpen) onReadHistory(); }, [historyOpen, onReadHistory]);

  return (
    <section className="shell-page">
      <h1>设置</h1>
      <nav className="shell-sections" aria-label="设置分类">
        {[["general", "常规"], ["appearance", "外观"], ["about", "安装与关于"]].map(([id, label]) => (
          <button key={id} aria-current={section === id ? "location" : undefined} onClick={() => go(id)}>{label}</button>
        ))}
      </nav>
      <div id="general" data-group tabIndex={-1}>
        <Card className="shell-group">
          {failed && <Button variant="ghost" onClick={retry}>读取设置失败，点击重试</Button>}
          <ToggleRow id="autostart" label="开机自启" sub="登录系统时自动启动" disabled={busy}
            checked={config?.autostartEnabled ?? false} onChange={(value) => save({ autostartEnabled: value })} />
          <ToggleRow id="release" label="关窗时释放界面内存" sub={releaseWebviewHint(platform)} disabled={busy}
            checked={config?.releaseWebviewOnClose ?? false} onChange={(value) => save({ releaseWebviewOnClose: value })} />
        </Card>
      </div>
      <div id="appearance" data-group tabIndex={-1}>
        <Card className="shell-group">
          <SettingsRow id="style" label="界面风格" control={<SettingsChoice label="界面风格" value={appearance}
            options={[{ value: "classic", label: "经典" }, { value: "glass", label: "柔光玻璃" }]}
            onChange={(value) => { if (!applyAppearance(value === "glass" ? "glass" : "classic")) toast("无法记住外观偏好", "warning"); }} />} />
          <SettingsRow id="theme" label="明暗" control={<Button variant="outline" size="sm" onClick={() => toggleTheme()}>切换明暗</Button>} />
        </Card>
      </div>
      <div id="about" data-group tabIndex={-1}>
        <Card className="shell-group">
          <InstallRow />
          {isWindows(platform) && <SettingsRow id="shortcut" label="桌面快捷方式" control={
            <Button variant="outline" size="sm" disabled={creating} onClick={async () => {
              setCreating(true);
              try { await invoke("create_desktop_shortcut"); toast("已创建桌面快捷方式", "success"); }
              catch (e) { toast(String(e), "error"); }
              finally { setCreating(false); }
            }}>创建</Button>} />}
          <SettingsRow label={"关于 " + APP_INFO.name} sub={APP_INFO.license} control={
            <Button variant="outline" size="sm" onClick={() => setHistoryOpen(true)}>查看更新历史</Button>} />
          <SettingsRow id="repo" label="仓库" sub={APP_INFO.repoUrl} control={<Button variant="outline" size="sm"
            onClick={() => void invokeOrToast("open_external", { url: APP_INFO.repoUrl }, "打开仓库链接失败")}>打开</Button>} />
        </Card>
      </div>
      <Modal open={historyOpen} onClose={() => setHistoryOpen(false)} ariaLabel="更新历史" className="modal-surface rounded-2xl">
        <div className="flex max-h-[60vh] w-[min(560px,90vw)] flex-col gap-3 overflow-y-auto p-5">
          <div className="flex items-center justify-between"><h2 className="text-base font-medium">更新历史</h2>
            <Button size="sm" variant="ghost" onClick={() => setHistoryOpen(false)}>关闭</Button>
          </div>
          {CHANGELOG.map((entry) => (
            <div key={entry.version} className="flex flex-col gap-1">
              <div className="flex items-baseline gap-2">
                <span className="text-sm font-medium tabular-nums">v{entry.version}</span>
                <span className="text-xs text-muted-foreground">{entry.date}</span>
              </div>
              <ul className="flex flex-col gap-0.5 pl-4">
                {entry.items.map((item, i) => (
                  <li key={i} className="text-xs text-muted-foreground">
                    [{CATEGORY_LABELS[item.category]}] {item.text}
                  </li>
                ))}
              </ul>
            </div>
          ))}
          {CHANGELOG.length === 0 && <p className="text-sm text-muted-foreground">暂无版本记录。</p>}
        </div>
      </Modal>
    </section>
  );
}
