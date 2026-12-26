use std::{
    fs,
    io::Write,
    sync::{LazyLock, Mutex},
    time::SystemTime,
};
use tauri::Manager;

const LIMIT: u64 = 256 * 1024;
fn clean(value: &str) -> String {
    static SENSITIVE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)(?:password|passwd|authorization|cookie|token|api[-_]?key|secret|bearer|https?://|[a-z]:\\|/users/|/home/).*"
    ).unwrap()
    });
    let text: String = value.chars().take(2000).collect();
    SENSITIVE.replace_all(&text, "[已隐藏]").into_owned()
}

#[tauri::command]
pub async fn report_ui_error(
    app: tauri::AppHandle,
    source: String,
    message: String,
    detail: String,
) -> Result<(), String> {
    let path = app.path().app_log_dir().map_err(|e| e.to_string())?;
    let entry = serde_json::json!({"time":SystemTime::now(),"source":clean(&source),"message":clean(&message),"detail":clean(&detail)});
    append(&path, &entry.to_string()).map_err(|e| e.to_string())
}

fn append(dir: &std::path::Path, line: &str) -> std::io::Result<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    fs::create_dir_all(dir)?;
    let path = dir.join("ui-errors.log");
    let reset = path
        .metadata()
        .is_ok_and(|m| m.len() + line.len() as u64 + 1 > LIMIT);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!reset)
        .truncate(reset)
        .open(path)?;
    writeln!(file, "{line}")
}

#[test]
fn hides_credentials_and_caps_log() {
    assert_eq!(
        clean("token=abc\nhttps://example.com/?key=abc"),
        "[已隐藏]\n[已隐藏]"
    );
    let dir = std::env::temp_dir().join(format!("ui-log-test-{}", std::process::id()));
    append(&dir, &"x".repeat(LIMIT as usize - 1)).unwrap();
    append(&dir, "new").unwrap();
    let file = dir.join("ui-errors.log");
    assert_eq!(fs::read_to_string(&file).unwrap(), "new\n");
    fs::remove_file(file).unwrap();
    fs::remove_dir(dir).unwrap();
}
