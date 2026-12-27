//! Stable version parsing shared by the Windows and macOS updaters.
use anyhow::{ensure, Context, Result};

pub fn version(value: &str) -> Result<[u16; 3]> {
    let mut fields = value.split('.');
    let mut parts = [0; 3];
    for part in &mut parts {
        let field = fields.next().context("版本号不完整")?;
        *part = field.parse()?;
        ensure!(field == part.to_string(), "版本号格式不正确");
    }
    ensure!(fields.next().is_none(), "只接受正式版");
    Ok(parts)
}

/// OpenList mounts contain release directories, not a root latest.json.
/// Only use canonical tags. Never use an untrusted directory as a URL.
pub fn latest_directory(body: &str) -> Result<[u16; 3]> {
    let listing: serde_json::Value = serde_json::from_str(body)?;
    ensure!(listing["code"] == 200, "读取版本列表失败");
    listing["data"]["content"]
        .as_array()
        .context("版本列表无效")?
        .iter()
        .filter(|item| item["is_dir"] == true)
        .filter_map(|item| version(item["name"].as_str()?.strip_prefix('v')?).ok())
        .max()
        .context("镜像中没有正式版")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latest_directory_requires_canonical_stable_tags() {
        let listing = serde_json::json!({"code":200,"data":{"content":[
            {"name":"v1.10.1","is_dir":true},
            {"name":"v1.9.11","is_dir":true},
            {"name":"v4.0.0","is_dir":false},
            {"name":"v3.0.0-rc.1","is_dir":true},
            {"name":"v9.0.0/..","is_dir":true},
            {"name":"v02.0.0","is_dir":true},
            {"name":"9.0.0","is_dir":true}
        ]}});
        assert_eq!(latest_directory(&listing.to_string()).unwrap(), [1, 10, 1]);
        for bad in [
            r#"{"code":200,"data":{"content":[]}}"#,
            r#"{"code":500}"#,
            "<html>",
        ] {
            assert!(latest_directory(bad).is_err());
        }
    }
}
