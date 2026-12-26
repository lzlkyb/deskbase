import { friendlyError, useUpdate } from "../../contexts/UpdateContext";
import { Modal } from "../ui/Modal";
import { Button } from "../ui/button";
export function RequiredUpdate() {
  const { status, update, progress, progressIndeterminate, error, errorCode, restart,
    manualCheckForUpdate, downloadAndInstall, autoRestartIn } = useUpdate();
  const busy = status === "downloading" || status === "checking";
  const ready = status === "ready";
  const retry = status === "error";
  return (
    <Modal open onClose={() => {}} closeOnOverlay={false} ariaLabel="需要更新" className="modal-surface rounded-2xl">
      <div className="flex w-[min(440px,90vw)] flex-col gap-4 p-6">
        <h2 className="text-lg font-semibold">需要更新</h2>
        <p className="text-sm text-muted-foreground">当前版本已停止支持，请更新到 v{update?.version} 后继续使用。</p>
        {error && <p role="alert" className="text-sm text-destructive-ink">{ready ? "请重试或手动重启应用" : friendlyError(error, errorCode).friendly}</p>}
        <Button disabled={busy} onClick={ready ? restart : retry ? manualCheckForUpdate : downloadAndInstall}>
          {ready ? "立即重启" + (autoRestartIn === null ? "" : " (" + autoRestartIn + "s)") :
            retry ? "重新检查" : status === "checking" ? "检查中…" :
              busy ? (progressIndeterminate ? "下载中…" : "下载中 " + progress + "%") : "下载并安装"}
        </Button>
      </div>
    </Modal>
  );
}
