// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { PhysicalPosition, PhysicalSize } from "@tauri-apps/api/dpi";
import { WINDOW_SIZE_KEY } from "../lib/windowState";
import { useWindowSizePersistence } from "./useWindowSizePersistence";

const win = vi.hoisted(() => ({
  isMaximized: vi.fn(async () => false), isMinimized: async () => false, isFullscreen: async () => false,
  innerSize: async () => new PhysicalSize(1280, 840), outerSize: async () => new PhysicalSize(1280, 840),
  outerPosition: async () => new PhysicalPosition(0, 0), scaleFactor: async () => 1,
  setSize: vi.fn(), setPosition: vi.fn(), onMoved: vi.fn(async (_fn: () => void) => vi.fn()),
  onResized: vi.fn(async (_fn: () => void) => vi.fn()),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => win,
  availableMonitors: async () => [],
  currentMonitor: async () => ({ scaleFactor: 1, workArea: { position: { x: 0, y: 0 }, size: { width: 1024, height: 768 } } }),
}));
function Probe() { useWindowSizePersistence(); return null; }
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.useFakeTimers();
  root = createRoot(document.createElement("div"));
  localStorage.clear();
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});
it("小屏首启留出工作区边距", async () => {
  await act(async () => root.render(<Probe />));
  expect(win.setSize).toHaveBeenCalledWith(expect.objectContaining({ width: 944, height: 688 }));
});
it("恢复合法尺寸，副屏已拔除时回到当前工作区，最大化不覆盖上次记录", async () => {
  const saved = JSON.stringify({ width: 800, height: 640, position: { x: -1100, y: 20 } });
  localStorage.setItem(WINDOW_SIZE_KEY, saved);
  await act(async () => root.render(<Probe />));
  expect(win.setPosition).toHaveBeenCalledWith(expect.objectContaining({ x: 112, y: 64 }));
  expect(win.setSize).toHaveBeenCalledWith(expect.objectContaining({ width: 800, height: 640 }));
  win.isMaximized.mockResolvedValueOnce(true);
  win.onResized.mock.calls[0][0]();
  await vi.advanceTimersByTimeAsync(400);
  expect(localStorage.getItem(WINDOW_SIZE_KEY)).toBe(saved);
});
it("位置改变时防抖保存实际尺寸和物理坐标", async () => {
  await act(async () => root.render(<Probe />));
  win.onMoved.mock.calls[0][0]();
  expect(localStorage.getItem(WINDOW_SIZE_KEY)).toBeNull();
  await vi.advanceTimersByTimeAsync(400);
  expect(JSON.parse(localStorage.getItem(WINDOW_SIZE_KEY)!)).toEqual({ width: 1280, height: 840, position: { x: 0, y: 0 } });
});
