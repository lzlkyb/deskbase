import fs from "node:fs";
import path from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";

const ROOT = fileURLToPath(new URL("../", import.meta.url));

// 最低版本只允许正式版本。由发版者明确开启，默认不会调用签名工具。
export function releasePolicy({ identifier, version }, policy, sign = signPolicy, now = Date.now()) {
  if (policy?.enforced !== true) return undefined;
  const minSupportedVersion = policy.minSupportedVersion ?? version;
  const stable = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
  if (!identifier || !stable.test(minSupportedVersion) || !stable.test(version) ||
      minSupportedVersion.localeCompare(version, "en", { numeric: true }) > 0) {
    throw Error("强制更新需要有效的应用标识和不超过发布版本的最低支持版本");
  }
  const issuedAt = Math.floor(now / 1000);
  const payload = "Desktop update policy v1\n" + JSON.stringify({ identifier, version,
    minSupportedVersion, enforced: true, issuedAt, expiresAt: issuedAt + 90 * 86400 });
  const signature = sign(payload).trim();
  if (!signature) throw Error("更新策略缺少签名");
  return { payload, signature };
}

function signPolicy(payload) {
  const dir = fs.mkdtempSync(path.join(tmpdir(), "desktop-update-policy-"));
  const input = path.join(dir, "policy.txt");
  const signature = input + ".sig";
  try {
    fs.writeFileSync(input, payload, "utf-8");
    const cli = path.join(ROOT, "node_modules", "@tauri-apps", "cli", "tauri.js");
    // CLI 的 signer sign 区分私钥内容和私钥文件路径，CI 传入的是路径。
    const env = { ...process.env, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD || "" };
    if (env.TAURI_KEY_FILE) {
      env.TAURI_SIGNING_PRIVATE_KEY_PATH = env.TAURI_KEY_FILE;
      delete env.TAURI_SIGNING_PRIVATE_KEY;
    }
    execFileSync(process.execPath, [cli, "signer", "sign", input], { stdio: "pipe", env });
    return fs.readFileSync(signature, "utf-8");
  } catch {
    throw new Error("无法签署更新策略，请检查发布签名密钥");
  } finally {
    fs.rmSync(signature, { force: true });
    fs.rmSync(input, { force: true });
    fs.rmdirSync(dir);
  }
}
