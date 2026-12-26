import { useEffect } from "react";
import { getCurrentWindow, type Window } from "@tauri-apps/api/window";
import { LogicalSize, PhysicalPosition } from "@tauri-apps/api/dpi";
import { WINDOW_SIZE_KEY, parseSavedSize, saveSize, fitToWorkArea, fitMarginFor,
  overflowsWorkArea, isWorkAreaSize } from "../lib/windowState";
import { readCurrentMonitorArea } from "../lib/windowArea";
import { isMacRuntime } from "../lib/platform";
import { readMacWindowMode, setMacTitlebarHeight } from "../lib/macWindow";
import { watchMacWindowChrome } from "../lib/macWindowChrome";

async function normal(win: Window) {
  if (isMacRuntime(navigator.userAgent) && await readMacWindowMode() !== "windowed") return false;
  return !(await win.isMaximized() || await win.isMinimized() || await win.isFullscreen());
}

async function restore(win: Window, active: () => boolean) {
  const saved = parseSavedSize(localStorage.getItem(WINDOW_SIZE_KEY));
  const monitor = await readCurrentMonitorArea(saved?.position);
  if (!monitor || !active() || !await normal(win)) return;
  const { area, scale } = monitor;
  const [inner, pos, currentScale] = await Promise.all([win.innerSize(), win.outerPosition(), win.scaleFactor()]);
  const current = inner.toLogical(currentScale);
  const fit = fitToWorkArea(saved ?? current, area, fitMarginFor(saved));
  const { width, height } = fit.size;
  const { x, y } = saved?.position ?? pos;
  // 先移动到目标屏幕，再按目标屏幕的缩放比例设置内容尺寸。
  const target = overflowsWorkArea({ x: x / scale, y: y / scale, width, height }, area)
    ? new PhysicalPosition(Math.round(fit.position.x * scale), Math.round(fit.position.y * scale))
    : new PhysicalPosition(x, y);
  if (active() && (pos.x !== target.x || pos.y !== target.y)) await win.setPosition(target);
  if (active() && (width !== current.width || height !== current.height || currentScale !== scale)) {
    await win.setSize(new LogicalSize(width, height));
  }
}

export function useWindowSizePersistence() {
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    const win = getCurrentWindow();
    const stops: (() => void)[] = [];
    let disposed = false;
    let timer: ReturnType<typeof setTimeout>;
    if (isMacRuntime(navigator.userAgent)) {
      stops.push(watchMacWindowChrome(win));
      void setMacTitlebarHeight(52).catch(() => {});
    }
    const save = async () => {
      const [monitor, inner, outer, pos] = await Promise.all([
        readCurrentMonitorArea(), win.innerSize(), win.outerSize(), win.outerPosition(),
      ]);
      if (!monitor || isWorkAreaSize(outer.toLogical(monitor.scale), monitor.area)) return;
      if (!await normal(win) || disposed) return;
      const size = inner.toLogical(monitor.scale);
      saveSize(size.width, size.height, { x: pos.x, y: pos.y });
    };
    const schedule = () => {
      clearTimeout(timer);
      if (!disposed) timer = setTimeout(() => void save().catch(() => {}), 300);
    };
    void restore(win, () => !disposed).catch(() => {}).then(() => {
      if (disposed) return;
      for (const registration of [win.onMoved(schedule), win.onResized(schedule)]) {
        void registration.then((stop) => disposed ? stop() : stops.push(stop)).catch(() => {});
      }
    });
    return () => {
      disposed = true;
      clearTimeout(timer);
      stops.forEach((stop) => stop());
    };
  }, []);
}
