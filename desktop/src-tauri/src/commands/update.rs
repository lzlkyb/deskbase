//! 检查和安装共享单飞锁，检查所有源后仅允许安装用户确认的版本。

use tauri::Emitter;

// ===== 自动更新（后台线程，不阻塞 UI），採自 PastePanda 实现 =====

/// 单飞闸：同一时刻只允许一个更新 / 检查任务在跑。
///
/// 🔴 为什么需要（审查 P2）：`start_update` / `check_update` 是 **spawn 后立即返回**的，
/// 前端却把 `await invoke(...)` 当成「做完了」的信号。于是连点两次徽章 = 两个任务并发，
/// 一边下载一边又被另一个重试覆盖，`update:*` 事件交叉推送，前端状态机直接乱掉。
/// RAII 式持有：任务（含所有提前 return 分支）结束自动释放。
struct SingleFlight(&'static std::sync::atomic::AtomicBool);

impl SingleFlight {
    fn acquire(flag: &'static std::sync::atomic::AtomicBool) -> Option<Self> {
        flag.compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .ok()
        .map(|_| Self(flag))
    }
}

impl Drop for SingleFlight {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// 指数退避重试辅助函数。
///
/// `should_retry` 决定某个错误是否值得再试一次。**不能无条件重试**：更新源返回
/// "没有可用 manifest" 这类确定性结论时，重试 N 次只会让用户多等 N 次退避
/// （2026-10-22 实测：Gitee 源的 releases 分支失效后 404，旧逻辑每次检查白等
/// 1s+2s 共 3.5 秒才回退到 ghproxy，用户感知就是"点更新要转半天"）。
async fn retry_with_backoff<F, Fut, T, E>(
    max_retries: u32,
    operation_name: &str,
    should_retry: impl Fn(&E) -> bool,
    f: F,
) -> Result<T, E>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
    E: std::fmt::Display,
{
    let mut attempt = 0u32;
    loop {
        match f().await {
            Ok(val) => return Ok(val),
            Err(e) => {
                if !should_retry(&e) {
                    log::info!("[Update] {operation_name} 遇到不可重试错误，立即换源: {e}");
                    return Err(e);
                }
                attempt += 1;
                if attempt > max_retries {
                    return Err(e);
                }
                let delay_secs = 1u64 << (attempt - 1);
                // +0–511ms 抖动：无抖动时，一次服务端抖动恢复会让所有客户端在
                // 同一刻齐刷刷回源（惊群），刚缓过来的源又被自己打回去。抖动量
                // 取系统时钟纳秒取模而非 rand crate——更新链路不引新依赖
                // （二进制体积是核心卖点），且这里要的只是"错开"，不是密码学随机。
                let jitter_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| (d.subsec_nanos() % 512) as u64);
                log::warn!(
                    "[Update] {} 失败（第 {}/{} 次），{}s+{}ms 后重试: {}",
                    operation_name,
                    attempt,
                    max_retries,
                    delay_secs,
                    jitter_ms,
                    e
                );
                tokio::time::sleep(std::time::Duration::from_millis(
                    delay_secs * 1000 + jitter_ms,
                ))
                .await;
            }
        }
    }
}

/// 更新错误的机器可读类别。
///
/// `is_retryable_check_error`（要不要重试）与 `classify_update_error`（给前端什么标签）
/// 共用这一套归类——历史上两处各维护一份列表，注释里还得写"注意与本函数保持一致"，
/// 漂移只是时间问题。改成单一真相源：这里加一类，两边同时生效。
enum ErrorClass {
    /// 源内容确定性坏：404/5xx、JSON 反序列化失败、版本号/日期解析失败、缺当前平台条目。
    /// 再请求一次还是一样的坏 manifest，重试唯一的效果是让用户多等一轮退避。
    Manifest,
    /// 端点/协议配置错：URL 不合法、非 https、没有端点、平台不支持、请求头非法。
    Config,
    /// 验签失败：包可能被篡改或下载损坏，必须与「普通下载失败」区分开。
    Signature,
    /// 链路超时。
    Timeout,
    /// 链路抖动：连接重置、TLS 抖动、临时 5xx、代理认证失败。值得再试一次。
    Network,
    /// 包已经下到本地，卡在落盘 / 解开 / 启动安装器。
    Install,
    /// 插件新增的未分类变体：保守视为可重试、标签 unknown（前端回退字符串启发式）。
    Unknown,
}

/// 把插件错误映射到 [`ErrorClass`]。插件 enum 是 `#[non_exhaustive]`，
/// 通配分支保证升级插件版本时编译不破、行为保守。
fn error_class(err: &tauri_plugin_updater::Error) -> ErrorClass {
    use tauri_plugin_updater::Error as UpdaterError;
    match err {
        UpdaterError::ReleaseNotFound
        | UpdaterError::TargetNotFound(_)
        | UpdaterError::TargetsNotFound(_)
        | UpdaterError::Serialization(_)
        | UpdaterError::Semver(_)
        | UpdaterError::FormatDate => ErrorClass::Manifest,
        UpdaterError::EmptyEndpoints
        | UpdaterError::UnsupportedOs
        | UpdaterError::UnsupportedArch
        | UpdaterError::UrlParse(_)
        | UpdaterError::InsecureTransportProtocol
        | UpdaterError::Http(_)
        | UpdaterError::InvalidHeaderValue(_)
        | UpdaterError::InvalidHeaderName(_) => ErrorClass::Config,
        UpdaterError::Minisign(_) | UpdaterError::SignatureUtf8(_) | UpdaterError::Base64(_) => {
            ErrorClass::Signature
        }
        UpdaterError::Reqwest(e) if e.is_timeout() => ErrorClass::Timeout,
        UpdaterError::Reqwest(_) => ErrorClass::Network,
        UpdaterError::Network(_) | UpdaterError::AuthenticationFailed => ErrorClass::Network,
        UpdaterError::Io(_)
        | UpdaterError::PackageInstallFailed
        | UpdaterError::DebInstallFailed
        | UpdaterError::TempDirNotOnSameMountPoint
        | UpdaterError::TempDirNotFound
        | UpdaterError::BinaryNotFoundInArchive
        | UpdaterError::InvalidUpdaterFormat
        | UpdaterError::FailedToDetermineExtractPath
        | UpdaterError::Tauri(_) => ErrorClass::Install,
        // 平台差异：Extract 在插件里是 #[cfg(all(target_os = "windows", feature = "zip"))]，
        // macOS/Linux 上枚举没有这个变体，直接列在共用的 `|` 链里会 E0599 编译不过
        // （2026-11-02 首推 CI 的 macOS job 实测抓到——本地 Windows 全绿照不亮这盏灯）。
        // 本 crate 用插件默认依赖（default features 含 zip），故 Windows 上该变体恒存在，
        // 按 target_os 隔离即可；非 Windows 上落进下方通配臂（Unknown，行为保守）。
        #[cfg(windows)]
        UpdaterError::Extract(_) => ErrorClass::Install,
        _ => ErrorClass::Unknown,
    }
}

/// 判断「检查更新」的错误是否值得重试。
///
/// `Manifest` 与 `Config` 两类都是**确定性**结论 —— 源上压根没有可用 manifest
/// （404 / 空响应 / JSON 坏 / 版本号或日期解析失败 / 缺当前平台条目），或端点配置本身
/// 不合法。再请求一次还是同样的结果，唯一效果是让用户多等一轮退避
/// （2026-10-22 实测：Gitee 源的 releases 分支失效后 404，旧逻辑每次检查白等
/// 1s+2s 共 3.5 秒才回退到 ghproxy，用户感知就是"点更新要转半天"）。
/// 其余错误（连接超时、TLS 抖动、临时 5xx）保留重试。
fn is_retryable_check_error(err: &tauri_plugin_updater::Error) -> bool {
    !matches!(error_class(err), ErrorClass::Manifest | ErrorClass::Config)
}

/// 给更新失败打一个**机器可读**的原因标签，随 `update:error` 一起发给前端。
///
/// 为什么不用字符串判断：前端原先靠 `includes("fetch")` 之类猜原因，而插件的错误文案
/// 是英文常量（`Could not fetch a valid release JSON from the remote`），一句文案改动
/// 就能让整套翻译失效 —— 2026-10-22 实测就是这样：源上 404（根本没有 manifest）被
/// 翻译成「网络连接失败，请检查网络后重试」，而真正的网络错误
/// （`error sending request`）反而落到兜底「更新失败，请重试」。
///
/// 返回的标签由前端 `ERROR_TEXT` 表消费，**不要在日志或 UI 里直接展示**。
/// 标签集合与 `error_class` 一一对应，新增类别只改 `error_class` 一处。
fn classify_update_error(err: &tauri_plugin_updater::Error) -> &'static str {
    match error_class(err) {
        ErrorClass::Manifest => "manifest",
        ErrorClass::Config => "config",
        ErrorClass::Signature => "signature",
        ErrorClass::Timeout => "timeout",
        ErrorClass::Network => "network",
        ErrorClass::Install => "install",
        ErrorClass::Unknown => "unknown",
    }
}

/// 解析更新源端点：优先环境变量 `APP_UPDATE_ENDPOINT`（逗号分隔多 URL，按顺序故障转移），
/// 未设置或解析为空则返回 `None`（退回 `tauri.conf.json` 的 `plugins.updater.endpoints`）。
fn resolve_update_endpoints() -> Result<Option<Vec<url::Url>>, String> {
    let raw = match std::env::var("APP_UPDATE_ENDPOINT") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => return Ok(None),
    };
    let mut eps = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        match url::Url::parse(trimmed) {
            Ok(u) => eps.push(u),
            Err(e) => return Err(format!("更新源 \"{trimmed}\" 不是合法 URL: {e}")),
        }
    }
    if eps.is_empty() {
        Ok(None)
    } else {
        Ok(Some(eps))
    }
}

/// Gitee 镜像仓库路径（owner/repo），**默认不启用**——设了环境变量
/// `APP_GITEE_REPOSITORY=owner/repo` 才把 Gitee 列为第一候选。
///
/// 启用后：CI 需要把每次发版的产物 + manifest 同步到该仓库的 `releases` 分支
/// `latest/` 目录（见 .github/workflows/build.yml 的可选镜像步骤）。国内访问远比
/// 任何公共 GitHub 代理稳定；失败时自动回退到 tauri.conf.json 配置的端点
/// （见 candidate_endpoints）。
///
/// 为何默认关：没配镜像时第一候选必然 404，每次检查更新白等一轮退避重试
/// （2026-10-22 实测：旧逻辑每次检查多花 3.5 秒）。
fn gitee_repository() -> Option<String> {
    match std::env::var("APP_GITEE_REPOSITORY") {
        Ok(v) if !v.trim().is_empty() => Some(v.trim().to_string()),
        _ => None,
    }
}

fn candidate_endpoints<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<Vec<url::Url>, String> {
    if let Some(eps) = resolve_update_endpoints()? {
        return Ok(eps);
    }
    let mut sources = Vec::new();
    if let Some(repo) = gitee_repository() {
        sources.push(
            url::Url::parse(&format!(
                "https://gitee.com/{repo}/raw/releases/latest/updater-gitee.json"
            ))
            .map_err(|e| e.to_string())?,
        );
    }
    if let Some(endpoints) = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|cfg| cfg["endpoints"].as_array())
    {
        for value in endpoints {
            sources.push(serde_json::from_value(value.clone()).map_err(|e| e.to_string())?);
        }
    }
    if sources.is_empty() {
        return Err("未配置更新源".into());
    }
    Ok(sources)
}

use serde_json::{json, Value};
use std::time::Duration;
use tauri_plugin_updater::{Update, UpdaterExt};

type Failure = (&'static str, String);
async fn probe<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    endpoint: url::Url,
) -> Result<Option<Update>, Failure> {
    // 插件默认在第一个合法清单停止。分开探测才能识别仍返回旧版本的镜像。
    let updater = app
        .updater_builder()
        .endpoints(vec![endpoint])
        .and_then(|b| b.timeout(Duration::from_secs(180)).build())
        .map_err(|e| ("config", e.to_string()))?;
    tokio::time::timeout(
        Duration::from_secs(10),
        retry_with_backoff(2, "检查更新", is_retryable_check_error, || {
            updater.check()
        }),
    )
    .await
    .map_err(|_| ("timeout", "检查更新超时".into()))?
    .map_err(|e| (classify_update_error(&e), e.to_string()))
}

async fn download<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    update: &Update,
) -> Result<(), tauri_plugin_updater::Error> {
    retry_with_backoff(
        2,
        "下载安装",
        |e| matches!(error_class(e), ErrorClass::Network | ErrorClass::Timeout),
        || {
            let u = update.clone();
            let ap = app.clone();
            async move {
                let mut downloaded_total: u64 = 0;
                // 下载速度：窗口限流计算（~250ms 重算一次），不是每个 chunk 都重算——
                // 快网速下 chunk 回调可能每秒触发好几十次，逐次算瞬时速率会跳得难看。
                // downloaded/total 仍每 chunk 都发（百分比保持平滑），只有 bytesPerSec 在窗口
                // 间隔内复用上一次算出的值。
                let mut window_start = std::time::Instant::now();
                let mut window_bytes: u64 = 0;
                let mut last_bytes_per_sec: f64 = 0.0;
                u.download_and_install(
                    move |chunk_len, total| {
                        downloaded_total += chunk_len as u64;
                        window_bytes += chunk_len as u64;
                        let elapsed = window_start.elapsed();
                        if elapsed.as_millis() >= 250 {
                            last_bytes_per_sec = window_bytes as f64 / elapsed.as_secs_f64();
                            window_start = std::time::Instant::now();
                            window_bytes = 0;
                        }
                        let _ = ap.emit(
                            "update:progress",
                            serde_json::json!({
                                "downloaded": downloaded_total,
                                "total": total,
                                "bytesPerSec": last_bytes_per_sec,
                            }),
                        );
                    },
                    || {
                        // 🔴 插件这个回调是 on_download_finish（updater.rs:712），触发点在
                        // verify_signature **之前**。绝不能在这里发 update:ready——验签失败
                        // 时前端会误进自动重启倒计时并 relaunch，而更新根本没装上
                        // （2026-10-18 假签名实测：失败后 +9.2s app 被自行重启）。
                        // update:ready 改到 download_and_install 成功返回之后发（见 match）。
                    },
                )
                .await
            }
        },
    )
    .await
}

async fn run_update<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    expected: Option<String>,
) -> Result<(&'static str, Value), Failure> {
    let endpoints = candidate_endpoints(app).map_err(|e| ("config", e))?;
    let results =
        futures_util::future::join_all(endpoints.into_iter().map(|url| probe(app, url))).await;
    let mut candidates = Vec::new();
    let mut current = false;
    let mut last = ("manifest", "没有可用清单".to_string());
    for result in results {
        match result {
            Ok(Some(update)) => {
                if let Ok(version) = semver::Version::parse(&update.version) {
                    candidates.push((version, update));
                }
            }
            Ok(None) => current = true,
            Err(e) => {
                log::warn!("更新源不可用: {}", e.1);
                last = e;
            }
        }
    }
    if candidates.is_empty() && !current {
        return Err(last);
    }
    // 同版保留配置优先顺序，异版选最高版本；下载前若版本已变化必须重新确认。
    candidates.sort_by(|a, b| b.0.cmp_precedence(&a.0));
    let Some((_, best)) = candidates.first() else {
        if expected.is_some() {
            return Err(("stale", "更新已撤回，请重新检查".into()));
        }
        return Ok(("update:uptodate", Value::Null));
    };
    if let Some(version) = expected {
        if version != best.version {
            return Err(("stale", "可用版本已变化，请重新检查".into()));
        }
        let _ = app.emit("update:downloading", ());
        let mut attempted = std::collections::HashSet::new();
        for (_, update) in &candidates {
            if update.version != version || !attempted.insert(update.download_url.as_str()) {
                continue;
            }
            match download(app, update).await {
                Ok(()) => return Ok(("update:ready", Value::Null)),
                Err(e) => {
                    last = (classify_update_error(&e), e.to_string());
                    if !matches!(error_class(&e), ErrorClass::Timeout | ErrorClass::Network) {
                        break;
                    }
                }
            }
        }
        return Err(last);
    }
    let key = app
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|c| c["pubkey"].as_str())
        .unwrap_or_default();
    let required = candidates.iter().any(|(_, u)| {
        u.version == best.version
            && super::update_policy::required(
                &u.raw_json["policy"],
                key,
                &app.config().identifier,
                &u.current_version,
                &u.version,
            )
    });
    Ok((
        "update:available",
        json!({"version":best.version,"body":best.body,"date":best.date.map(|d|d.to_string()),
        "currentVersion":best.current_version,"required":required}),
    ))
}

static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn launch<R: tauri::Runtime>(app: tauri::AppHandle<R>, expected: Option<String>) -> bool {
    let Some(guard) = SingleFlight::acquire(&RUNNING) else {
        return false;
    };
    tauri::async_runtime::spawn(async move {
        if expected.is_none() {
            let _ = app.emit("update:checking", ());
        }
        let (event, payload) =
            run_update(&app, expected)
                .await
                .unwrap_or_else(|(code, message)| {
                    ("update:error", json!({"code":code,"message":message}))
                });
        // 事件处理器可能立即发起下一步，先释放锁再投递终态。
        drop(guard);
        let _ = app.emit(event, payload);
    });
    true
}

#[tauri::command]
pub fn start_update<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    expected_version: String,
) -> Result<(), String> {
    launch(app, Some(expected_version))
        .then_some(())
        .ok_or_else(|| "已有更新任务，请稍后重试".into())
}

#[tauri::command]
pub fn check_update<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
    launch(app, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tauri_plugin_updater::Error as UpdaterError;

    /// 源上找不到 manifest（Gitee releases 分支失效时的真实形态）不该重试：
    /// 重试只会让用户多等一轮 1s+2s 退避。
    #[test]
    fn checking_and_installing_cannot_overlap() {
        let guard = SingleFlight::acquire(&RUNNING).unwrap();
        assert!(SingleFlight::acquire(&RUNNING).is_none());
        drop(guard);
        assert!(SingleFlight::acquire(&RUNNING).is_some());
    }

    #[test]
    fn manifest_missing_is_not_retryable() {
        assert!(!is_retryable_check_error(&UpdaterError::ReleaseNotFound));
        assert!(!is_retryable_check_error(&UpdaterError::TargetNotFound(
            "windows-x86_64".into()
        )));
        assert!(!is_retryable_check_error(&UpdaterError::TargetsNotFound(
            vec!["windows-x86_64".into()]
        )));
    }

    /// manifest 内容确定性坏（JSON 反序列化失败、版本号/日期解析失败）同样不该重试：
    /// 换来的还是同一份坏 manifest。这类曾被误判为"其余错误保留重试"。
    #[test]
    fn deterministic_content_errors_are_not_retryable() {
        assert!(!is_retryable_check_error(&UpdaterError::FormatDate));
        assert!(!is_retryable_check_error(&UpdaterError::Serialization(
            serde_json::from_str::<i32>("not json").unwrap_err()
        )));
        assert!(!is_retryable_check_error(&UpdaterError::Semver(
            semver::Version::parse("not-a-version").unwrap_err()
        )));
    }

    /// 端点配置错（URL 不合法、非 https、没有端点、平台不支持）也不该重试：
    /// 配置不修，重试一万次还是同样的错。
    #[test]
    fn config_errors_are_not_retryable() {
        assert!(!is_retryable_check_error(&UpdaterError::UrlParse(
            url::ParseError::RelativeUrlWithoutBase
        )));
        assert!(!is_retryable_check_error(
            &UpdaterError::InsecureTransportProtocol
        ));
        assert!(!is_retryable_check_error(&UpdaterError::EmptyEndpoints));
        assert!(!is_retryable_check_error(&UpdaterError::UnsupportedOs));
    }

    /// 链路抖动值得再试一次：换源前多试一轮是划算的。
    #[test]
    fn transient_errors_stay_retryable() {
        assert!(is_retryable_check_error(&UpdaterError::Network(
            "connection reset".into()
        )));
        assert!(is_retryable_check_error(
            &UpdaterError::AuthenticationFailed
        ));
        assert!(is_retryable_check_error(&UpdaterError::Io(
            std::io::Error::new(std::io::ErrorKind::ConnectionReset, "reset")
        )));
    }

    /// 源上没有 manifest（404/5xx/缺当前平台条目/内容确定性坏）必须与「网络故障」区分开：
    /// 前者该告诉用户「服务暂时不可用」，后者才是「检查网络」。
    /// 前端按这个标签出文案，所以标签本身不能漂。
    #[test]
    fn classify_separates_manifest_from_network() {
        assert_eq!(
            classify_update_error(&UpdaterError::ReleaseNotFound),
            "manifest"
        );
        assert_eq!(
            classify_update_error(&UpdaterError::TargetNotFound("windows-x86_64".into())),
            "manifest"
        );
        // manifest 内容坏（JSON/版本号/日期）同样归 manifest：源的问题，不是用户的网络问题。
        assert_eq!(classify_update_error(&UpdaterError::FormatDate), "manifest");
        assert_eq!(
            classify_update_error(&UpdaterError::Semver(
                semver::Version::parse("not-a-version").unwrap_err()
            )),
            "manifest"
        );
        assert_eq!(
            classify_update_error(&UpdaterError::Network("connection reset".into())),
            "network"
        );
        assert_eq!(
            classify_update_error(&UpdaterError::EmptyEndpoints),
            "config"
        );
        assert_eq!(
            classify_update_error(&UpdaterError::UnsupportedOs),
            "config"
        );
        // 端点 URL 不合法归 config：修配置，不是重试。
        assert_eq!(
            classify_update_error(&UpdaterError::UrlParse(
                url::ParseError::RelativeUrlWithoutBase
            )),
            "config"
        );
        // 落盘/安装失败与下载失败分开：前者多半是磁盘权限或磁盘空间。
        assert_eq!(
            classify_update_error(&UpdaterError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "denied"
            ))),
            "install"
        );
    }

    /// 不可重试错误必须**只调用一次**（改动前是 3 次，本测试即失败）。
    #[tokio::test]
    async fn non_retryable_error_is_attempted_once() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let result: Result<(), UpdaterError> =
            retry_with_backoff(2, "检查更新", is_retryable_check_error, || {
                let counter = counter.clone();
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Err(UpdaterError::ReleaseNotFound)
                }
            })
            .await;

        assert!(result.is_err());
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "404 类确定性错误不应重试（每次重试都要白等一轮退避）"
        );
    }

    /// 可重试错误保留原有语义：`max_retries=1` ⇒ 首次 + 重试 1 次 = 2 次调用。
    #[tokio::test]
    async fn retryable_error_is_attempted_again() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let result: Result<(), UpdaterError> =
            retry_with_backoff(1, "检查更新", is_retryable_check_error, || {
                let counter = counter.clone();
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Err(UpdaterError::Network("connection reset".into()))
                }
            })
            .await;

        assert!(result.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 2, "可重试错误应再试一次");
    }
}
