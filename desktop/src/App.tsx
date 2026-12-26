import { useEffect, useState, useCallback, lazy, Suspense } from "react";
import { useQuery } from "@tanstack/react-query";
import { invoke } from "./lib/tauri";
import { APP_SLUG, CHANGELOG } from "./lib/about";
import {
  getLastSeenVersion,
  setLastSeenVersion,
  countUnreadVersions,
} from "./lib/utils";
import { transitionPage } from "./lib/pageTransition";
import { Header } from "./components/layout/Header";
import { SideNav, WORKSPACE_NAV } from "./components/layout/SideNav";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { useAppHiddenFlag } from "./hooks/useAppHiddenFlag";
import { useWindowSizePersistence } from "./hooks/useWindowSizePersistence";
import { CommandPalette } from "./components/CommandPalette";
import { UpgradeWelcomeBar } from "./components/update/UpgradeWelcomeBar";
import { isMacRuntime } from "./lib/platform";
import { Skeleton } from "./components/ui/Skeleton";
import { HomeTab } from "./components/tabs/HomeTab";

// 非首屏 Tab 懒加载：减小首屏 JS，切到对应 Tab 时才加载（fallback 用骨架屏）。
// 业务页照此模式追加：lazy(() => import("./components/tabs/XxxTab").then(m => ({ default: m.XxxTab })))
const SettingsTab = lazy(() =>
  import("./components/tabs/SettingsTab").then((m) => ({ default: m.SettingsTab })),
);

const sideKey = APP_SLUG + ".sidebar.collapsed";
const versions = CHANGELOG.map((entry) => entry.version);

export default function App() {
  useAppHiddenFlag();
  // 窗口尺寸持久化：启动恢复上次尺寸 + resize 防抖落盘（纯前端方案）
  useWindowSizePersistence();
  const [route, setRoute] = useState<{ tab: string; anchor?: string }>({ tab: "home" });
  const [search, setSearch] = useState(false);
  const [collapsed, setCollapsed] = useState(() => {
    try { return localStorage.getItem(sideKey) === "1"; } catch { return false; }
  });
  const [unread, setUnread] = useState(() => countUnreadVersions(versions, getLastSeenVersion()));
  const { data: status } = useQuery({
    queryKey: ["app-status"],
    queryFn: () => invoke<{ version: string; platform: string }>("get_app_info"),
    staleTime: Infinity,
    retry: false,
  });
  const navigate = useCallback((tab: string, anchor?: string) => {
    setSearch(false);
    transitionPage(() => setRoute({ tab, anchor }), tab !== route.tab);
  }, [route.tab]);
  const readHistory = useCallback(() => {
    if (versions[0]) setLastSeenVersion(versions[0]);
    setUnread(0);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing || e.altKey || e.shiftKey || e.repeat ||
          !(isMacRuntime(navigator.userAgent) ? e.metaKey : e.ctrlKey)) return;
      if (document.querySelector('[aria-modal="true"]')) return;
      if (e.key.toLowerCase() === "k") {
        e.preventDefault();
        setSearch(true);
      } else {
        const item = WORKSPACE_NAV[Number(e.key) - 1];
        if (item) { e.preventDefault(); navigate(item.key); }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [navigate]);

  return (
    <div className="app-shell app-boot-fade h-screen overflow-hidden">
      <SideNav activeTab={route.tab} onNavigate={navigate} unreadCount={unread}
        status={status} collapsed={collapsed} navItems={WORKSPACE_NAV} />
      <div className="app-content flex min-w-0 flex-col">
        <Header collapsed={collapsed} onOpenSearch={() => setSearch(true)} onNavigate={navigate}
          onToggleCollapse={() => {
            setCollapsed(!collapsed);
            try { localStorage.setItem(sideKey, collapsed ? "0" : "1"); } catch { /* 本次仍可折叠 */ }
          }} />
        <UpgradeWelcomeBar currentVersion={status?.version} onOpenHistory={() => navigate("settings", "history")} />
        <main key={route.tab} data-page-panel data-page-motion="slide"
          onScroll={e => e.currentTarget.toggleAttribute("data-scroll-started", e.currentTarget.scrollTop > 0)}
          className="app-main animate-tab-in flex-1 overflow-y-auto">
          <ErrorBoundary>
            <Suspense fallback={<Skeleton className="m-4 h-40" />}>
              {route.tab === "settings"
                ? <SettingsTab route={route} platform={status?.platform} onReadHistory={readHistory} />
                : <HomeTab version={status?.version} onSettings={() => navigate("settings")} />}
            </Suspense>
          </ErrorBoundary>
        </main>
      </div>
      <CommandPalette open={search} platform={status?.platform} onClose={() => setSearch(false)} onNavigate={navigate} />
    </div>
  );
}
