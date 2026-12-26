import { beforeEach, expect, it, vi } from "vitest";
import { invoke } from "../lib/tauri";
import { saveSettings } from "./useSystemSettings";
vi.mock("../lib/tauri", () => ({ invoke: vi.fn() }));
const call = vi.mocked(invoke);
beforeEach(() => {
  call.mockReset().mockResolvedValueOnce({ autostartEnabled: false, releaseWebviewOnClose: true })
    .mockResolvedValueOnce(true);
});
it("修改关窗偏好保留系统自启状态", async () => {
  await saveSettings({ releaseWebviewOnClose: false });
  expect(call).toHaveBeenLastCalledWith("save_config", { config: { releaseWebviewOnClose: false, autostartEnabled: true } });
});
it("自启写入以系统读回为准", async () => {
  call.mockResolvedValueOnce(true);
  expect(await saveSettings({ autostartEnabled: false })).toEqual({ autostartEnabled: true, releaseWebviewOnClose: true });
});
it("写入失败不返回成功快照", async () => {
  call.mockRejectedValueOnce(new Error("disk"));
  await expect(saveSettings({ releaseWebviewOnClose: false })).rejects.toThrow("disk");
});
