//! 普通清单并不可信。只有独立验签并绑定应用和目标版本的策略才可阻止继续使用。
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde_json::Value;

const PREFIX: &str = "Desktop update policy v1\n";
fn decode(text: &str) -> Option<String> {
    String::from_utf8(STANDARD.decode(text.trim()).ok()?).ok()
}

fn verified(envelope: &Value, key: &str) -> Option<Value> {
    let payload = envelope["payload"].as_str()?;
    let body = payload.strip_prefix(PREFIX)?;
    let public = PublicKey::decode(&decode(key)?).ok()?;
    let signature = Signature::decode(&decode(envelope["signature"].as_str()?)?).ok()?;
    public.verify(payload.as_bytes(), &signature, true).ok()?;
    serde_json::from_str(body).ok()
}

fn applies(policy: &Value, id: &str, current: &str, target: &str, now: u64) -> Option<bool> {
    let minimum = Version::parse(policy["minSupportedVersion"].as_str()?).ok()?;
    let from = policy["issuedAt"].as_u64()?;
    let until = policy["expiresAt"].as_u64()?;
    Some(
        policy["identifier"] == id
            && policy["version"] == target
            && policy["enforced"] == true
            && from <= now
            && now < until
            && until - from <= 90 * 86400
            && Version::parse(current).ok()? < minimum
            && minimum <= Version::parse(target).ok()?,
    )
}

pub(super) fn required(envelope: &Value, key: &str, id: &str, current: &str, target: &str) -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    verified(envelope, key)
        .and_then(|p| applies(&p, id, current, target, now))
        .unwrap_or(false)
}

#[test]
fn only_signed_applicable_policy_can_block() {
    let p = serde_json::json!({"identifier":"app","version":"2.0.0","minSupportedVersion":"1.5.0","enforced":true,"issuedAt":100,"expiresAt":200});
    assert_eq!(applies(&p, "app", "1.4.0", "2.0.0", 150), Some(true));
    for (id, v, target, t) in [
        ("app", "1.5.0", "2.0.0", 150),
        ("app", "1.0.0", "2.0.0", 200),
        ("other", "1.0.0", "2.0.0", 150),
        ("app", "1.0.0", "1.8.0", 150),
    ] {
        assert_eq!(applies(&p, id, v, target, t), Some(false));
    }
    assert!(verified(
        &serde_json::json!({"payload":format!("{PREFIX}{p}"),"signature":"invalid"}),
        "invalid"
    )
    .is_none());
}

// 用临时密钥经 Tauri CLI 签出的固定样本，仅保留公钥和测试签名。
#[test]
fn accepts_cli_envelope_and_rejects_modified_payload() {
    let key = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEY3OEJBREIzOTEwQTQ4RjkKUldUNVNBcVJzNjJMOXhWamxmQlkzK01mZlRXNS8yRG8rSTUvRUJsRStqVFpKTVpwVGhHQ0dGMDMK";
    let mut envelope = serde_json::json!({
        "payload": "Desktop update policy v1\n{\"identifier\":\"test.app\",\"version\":\"1.10.0\",\"minSupportedVersion\":\"1.10.0\",\"enforced\":true,\"issuedAt\":1750000000,\"expiresAt\":1757776000}",
        "signature": "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUNVNBcVJzNjJMOTFGb2lPcjU1dFEvb1BMc211ZFREWWp1MWdad014YUROdGZldGhmZzB6Q2lHS2pobE9iTmZVN2VMcVQ0YU0wNlAvZEZGeTZGcjR0UEFMMk81ZUJ1SmdrPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4MjcwMzAzCWZpbGU6cG9saWN5LnR4dApVMDJKL09PUUc1Q2l4eHVmbjVXeGpXQnZ2WFlLVVNsdUxIK3lYMFZqbjk0ZHVDOTY0WXFBWGFKaGZhR3ZFY2NrdldYRDZ0bjVrQVArbW5ERC9jVk1Edz09Cg=="
    });
    let policy = verified(&envelope, key).expect("valid CLI signature");
    assert_eq!(
        applies(&policy, "test.app", "1.0.0", "1.10.0", 1750000010),
        Some(true)
    );
    envelope["payload"] = Value::String(
        envelope["payload"]
            .as_str()
            .unwrap()
            .replace("test.app", "example.app"),
    );
    assert!(verified(&envelope, key).is_none());
}
