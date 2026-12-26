import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { releasePolicy } from "./update-policy.mjs";

const conf = { identifier: "test.app", version: "1.10.0" };
test("默认不签发强制策略，显式开启时绑定版本、应用和有效期", () => {
  assert.equal(releasePolicy(conf, {}), undefined);
  const enabled = { enforced: true, minSupportedVersion: "1.9.0" };
  let signed;
  const envelope = releasePolicy(conf, enabled, text => { signed = text; return "test"; }, 1000);
  assert.equal(envelope.payload, signed);
  assert.deepEqual(JSON.parse(signed.split("\n")[1]), { ...conf, ...enabled, issuedAt: 1, expiresAt: 7776001 });
  assert.throws(() => releasePolicy(conf, { ...enabled, minSupportedVersion: "2.0.0" }), /最低支持版本/);
  assert.throws(() => releasePolicy(conf, enabled, () => ""), /缺少签名/);
});

test("清单合并拒绝缺失、错版、缺签名、非 HTTPS、超限及歧义产物", t => {
  const dir = fs.mkdtempSync(path.join(tmpdir(), "desktop-manifest-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const bundle = path.join(dir, "src-tauri/target/release/bundle/nsis");
  fs.mkdirSync(bundle, { recursive: true });
  fs.mkdirSync(path.join(dir, "scripts"));
  for (const file of ["generate-updater-json.mjs", "update-policy.mjs", "update-release-notes.mjs"]) {
    fs.copyFileSync(new URL(file, import.meta.url), path.join(dir, "scripts", file));
  }
  fs.writeFileSync(path.join(dir, "src-tauri/tauri.conf.json"), JSON.stringify(conf));
  const fragment = path.join(dir, "mac.json");
  const run = () => spawnSync(process.execPath, ["scripts/generate-updater-json.mjs"], {
    cwd: dir, encoding: "utf8", env: { ...process.env, UPDATER_MERGE_INTO: fragment,
      GITHUB_RELEASE_TAG: "v1.10.0", UPDATER_OUTPUT_FILENAME: "updater.json" },
  });
  const mac = { url: "https://example.org/app.tar.gz", signature: "mac" };
  const writeMac = (version, entry) => fs.writeFileSync(fragment, JSON.stringify({ version, platforms: { "darwin-aarch64": entry } }));
  // 纯文本占位，只测生成器使用的路径、大小和签名字段。
  const stub = path.join(bundle, "fixture.exe");
  fs.writeFileSync(stub, "fixture");
  fs.writeFileSync(stub + ".sig", "test");
  assert.notEqual(run().status, 0);
  writeMac("1.8.0", mac);
  assert.notEqual(run().status, 0);
  writeMac(conf.version, { ...mac, signature: " " });
  assert.notEqual(run().status, 0);
  writeMac(conf.version, { ...mac, url: "http://example.org/app" });
  assert.notEqual(run().status, 0);
  writeMac(conf.version, mac);
  const ok = run();
  assert.equal(ok.status, 0, ok.stderr);
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, "dist/updater.json"), "utf8"));
  assert.equal(manifest.policy, undefined);
  assert.deepEqual(manifest.platforms["darwin-aarch64"], mac);
  assert.equal(manifest.platforms["windows-x86_64"].signature, "test");
  fs.truncateSync(stub, 15 * 1024 * 1024 + 1);
  assert.match(run().stderr, /15 MiB/);
  fs.writeFileSync(path.join(bundle, "second.exe"), "test");
  assert.match(run().stderr, /多个候选/);
});

test("CI 通过独立的临时密钥文件签署策略", t => {
  const dir = fs.mkdtempSync(path.join(tmpdir(), "policy-test-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const key = path.join(dir, "test.key");
  execFileSync(process.execPath, ["node_modules/@tauri-apps/cli/tauri.js", "signer", "generate", "--ci", "-w", key, "-p", ""], { stdio: "pipe" });
  const env = { ...process.env, TAURI_KEY_FILE: key, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: "" };
  delete env.TAURI_SIGNING_PRIVATE_KEY;
  delete env.TAURI_SIGNING_PRIVATE_KEY_PATH;
  const result = spawnSync(process.execPath, ["--input-type=module", "-e",
    'import { releasePolicy } from "./scripts/update-policy.mjs"; console.log(releasePolicy(' +
    JSON.stringify(conf) + ', {enforced:true}).signature);'], { env, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(Buffer.from(result.stdout.trim(), "base64").toString(), /^untrusted comment:/);
});
