//! 装扮资源包导入与安全校验（`TODO.md` C2 / 留白清单 R1）。
//!
//! 安全校验与导入功能**同版本交付**，不可后补（评审 P1-3）：
//! 扩展名白名单、解压路径规范化（防 zip slip）、体积上限、manifest SHA-256 校验。
//! 本版本不实现在线资源地址，联网拉取默认关闭。

use crate::assets::{self, BODY_PARTS, PACK_SCHEMA};
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};

/// 单个压缩包体积上限。
pub const MAX_ARCHIVE_BYTES: u64 = 20 * 1024 * 1024;
/// 解压后总量上限。
pub const MAX_TOTAL_BYTES: u64 = 60 * 1024 * 1024;
/// 单文件体积上限。
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// 条目数量上限。
pub const MAX_ENTRIES: usize = 512;
/// 允许的扩展名白名单。
pub const ALLOWED_EXT: [&str; 3] = ["png", "webp", "json"];
/// 单个包内最多装扮件数。
pub const MAX_ITEMS: usize = 64;

const CATEGORIES: [&str; 3] = ["outfit", "skin", "theme"];
const TARGET_PETS: [&str; 3] = ["cat", "dog", "all"];

#[derive(Debug, Clone, Deserialize)]
pub struct PackItem {
    pub id: String,
    pub name: String,
    pub category: String,
    #[serde(rename = "targetPet")]
    pub target_pet: String,
    #[serde(rename = "bodyPart")]
    pub body_part: String,
    pub layer: i32,
    pub price: i64,
    pub file: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PackManifest {
    pub schema: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub items: Vec<PackItem>,
}

/// 一件导入成功的装扮（可直接登记到 `outfits` 表）。
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedOutfit {
    pub id: String,
    pub name: String,
    pub category: String,
    pub target_pet: String,
    pub body_part: String,
    pub layer: i32,
    pub price: i64,
    pub asset_path: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportReport {
    pub pack_id: String,
    pub name: String,
    pub version: String,
    pub items: Vec<ImportedOutfit>,
}

/// 规范化压缩包内条目路径：拒绝绝对路径、盘符、`..` 与空路径（防 zip slip）。
/// 返回的是**相对路径**，调用方再与目标目录拼接。
pub fn sanitize_entry_path(name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.contains('\0') {
        return Err("条目路径为空或含非法字符".to_string());
    }
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(format!("拒绝绝对路径：{name}"));
    }
    if normalized.len() >= 2 && normalized.as_bytes()[1] == b':' {
        return Err(format!("拒绝盘符路径：{name}"));
    }
    let mut out = PathBuf::new();
    for segment in normalized.split('/') {
        match segment {
            "" | "." => continue,
            ".." => return Err(format!("拒绝包含 .. 的路径：{name}")),
            other => {
                if other.contains(':') {
                    return Err(format!("拒绝包含冒号的路径：{name}"));
                }
                out.push(other);
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(format!("条目路径规范化后为空：{name}"));
    }
    Ok(out)
}

/// 扩展名是否在白名单内。
pub fn is_allowed_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ALLOWED_EXT.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// 条目是否为符号链接（解压后可能指向目录外）。
fn is_symlink(unix_mode: Option<u32>) -> bool {
    unix_mode
        .map(|mode| mode & 0o170_000 == 0o120_000)
        .unwrap_or(false)
}

pub fn validate_manifest(manifest: &PackManifest) -> Result<(), String> {
    if manifest.schema != PACK_SCHEMA {
        return Err(format!("不支持的 manifest schema：{}", manifest.schema));
    }
    if !assets::is_valid_id(&manifest.id) {
        return Err(format!("非法的包 ID：{}", manifest.id));
    }
    if manifest.items.is_empty() {
        return Err("包内没有任何装扮".to_string());
    }
    if manifest.items.len() > MAX_ITEMS {
        return Err(format!("包内装扮数量超过上限 {MAX_ITEMS}"));
    }
    let mut seen = std::collections::HashSet::new();
    for item in &manifest.items {
        if !assets::is_valid_id(&item.id) {
            return Err(format!("非法的装扮 ID：{}", item.id));
        }
        if !seen.insert(item.id.clone()) {
            return Err(format!("装扮 ID 重复：{}", item.id));
        }
        if item.name.trim().is_empty() || item.name.chars().count() > 32 {
            return Err(format!("装扮 {} 的名称为空或过长", item.id));
        }
        if !CATEGORIES.contains(&item.category.as_str()) {
            return Err(format!("装扮 {} 的 category 非法：{}", item.id, item.category));
        }
        if !TARGET_PETS.contains(&item.target_pet.as_str()) {
            return Err(format!(
                "装扮 {} 的 targetPet 非法：{}",
                item.id, item.target_pet
            ));
        }
        if !BODY_PARTS.contains(&item.body_part.as_str()) {
            return Err(format!(
                "装扮 {} 的 bodyPart 非法：{}",
                item.id, item.body_part
            ));
        }
        if !(0..=100).contains(&item.layer) {
            return Err(format!("装扮 {} 的 layer 超出 0–100", item.id));
        }
        if item.price < 0 {
            return Err(format!("装扮 {} 的 price 不能为负", item.id));
        }
        if !assets::is_safe_image_name(&item.file) {
            return Err(format!("装扮 {} 的文件名非法：{}", item.id, item.file));
        }
        if !assets::is_sha256_hex(&item.sha256) {
            return Err(format!("装扮 {} 的 SHA-256 格式非法", item.id));
        }
    }
    Ok(())
}

/// 导入一个本地 zip 装扮包到 `packs_root/<pack-id>/`。
///
/// 任何一步校验失败都会**整包拒绝**并回滚临时目录，不做部分导入。
pub fn import_pack(archive: &Path, packs_root: &Path) -> Result<ImportReport, String> {
    let metadata = std::fs::metadata(archive).map_err(|error| format!("无法读取压缩包：{error}"))?;
    if metadata.len() > MAX_ARCHIVE_BYTES {
        return Err(format!(
            "压缩包体积 {} 字节超过上限 {} 字节",
            metadata.len(),
            MAX_ARCHIVE_BYTES
        ));
    }
    let file = std::fs::File::open(archive).map_err(|error| format!("无法打开压缩包：{error}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| format!("不是合法的 zip 包：{error}"))?;
    if zip.len() > MAX_ENTRIES {
        return Err(format!("条目数量超过上限 {MAX_ENTRIES}"));
    }

    // 第一遍：只读元数据，先把明显违规的条目挡掉，再决定是否解压。
    let mut planned: Vec<(usize, PathBuf)> = Vec::new();
    let mut declared_total = 0u64;
    for index in 0..zip.len() {
        let entry = zip
            .by_index(index)
            .map_err(|error| format!("读取条目失败：{error}"))?;
        let raw_name = entry
            .name()
            .map_err(|error| format!("条目名非法：{error}"))?
            .into_owned();
        if entry.is_dir() {
            continue;
        }
        if is_symlink(entry.unix_mode()) {
            return Err(format!("拒绝符号链接条目：{raw_name}"));
        }
        let relative = sanitize_entry_path(&raw_name)?;
        if !is_allowed_extension(&relative) {
            return Err(format!("扩展名不在白名单内：{raw_name}"));
        }
        if entry.size() > MAX_FILE_BYTES {
            return Err(format!("单文件超过上限 {MAX_FILE_BYTES} 字节：{raw_name}"));
        }
        declared_total = declared_total.saturating_add(entry.size());
        if declared_total > MAX_TOTAL_BYTES {
            return Err(format!("解压后总量超过上限 {MAX_TOTAL_BYTES} 字节"));
        }
        planned.push((index, relative));
    }

    let manifest_entry = planned
        .iter()
        .find(|(_, path)| path == Path::new("manifest.json"))
        .map(|(index, _)| *index)
        .ok_or_else(|| "包内缺少 manifest.json".to_string())?;
    let manifest_bytes = read_entry(&mut zip, manifest_entry, MAX_FILE_BYTES)?;
    let manifest: PackManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|error| format!("manifest 解析失败：{error}"))?;
    validate_manifest(&manifest)?;

    std::fs::create_dir_all(packs_root)
        .map_err(|error| format!("无法创建装扮包目录：{error}"))?;
    let staging = packs_root.join(format!(
        ".importing-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&staging)
        .map_err(|error| format!("无法创建临时目录：{error}"))?;

    let result = extract_and_verify(&mut zip, &planned, &staging, &manifest);
    match result {
        Ok(()) => {}
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
    }

    let target = packs_root.join(&manifest.id);
    if target.exists() {
        // 同 ID 重新导入按覆盖处理（契约：高版本覆盖低版本）。
        let _ = std::fs::remove_dir_all(&target);
    }
    if let Err(error) = std::fs::rename(&staging, &target) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("无法落盘装扮包：{error}"));
    }

    let items = manifest
        .items
        .iter()
        .map(|item| ImportedOutfit {
            id: item.id.clone(),
            name: item.name.clone(),
            category: item.category.clone(),
            target_pet: item.target_pet.clone(),
            body_part: item.body_part.clone(),
            layer: item.layer,
            price: item.price,
            asset_path: target.join(&item.file).to_string_lossy().to_string(),
        })
        .collect();
    Ok(ImportReport {
        pack_id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        items,
    })
}

fn read_entry<R: Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    index: usize,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let entry = zip
        .by_index(index)
        .map_err(|error| format!("读取条目失败：{error}"))?;
    // 用限长读取兜住「头部声明的大小不可信」的情况。
    let mut buffer = Vec::new();
    entry
        .take(limit + 1)
        .read_to_end(&mut buffer)
        .map_err(|error| format!("解压失败：{error}"))?;
    if buffer.len() as u64 > limit {
        return Err(format!("单文件超过上限 {limit} 字节"));
    }
    Ok(buffer)
}

fn extract_and_verify<R: Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    planned: &[(usize, PathBuf)],
    staging: &Path,
    manifest: &PackManifest,
) -> Result<(), String> {
    let mut written_total = 0u64;
    for (index, relative) in planned {
        let bytes = read_entry(zip, *index, MAX_FILE_BYTES)?;
        written_total = written_total.saturating_add(bytes.len() as u64);
        if written_total > MAX_TOTAL_BYTES {
            return Err(format!("解压后总量超过上限 {MAX_TOTAL_BYTES} 字节"));
        }
        let destination = staging.join(relative);
        // 防御性复核：落盘路径必须仍在临时目录内。
        if !destination.starts_with(staging) {
            return Err(format!("拒绝写到目录外的路径：{}", relative.display()));
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("无法创建目录：{error}"))?;
        }
        std::fs::write(&destination, &bytes)
            .map_err(|error| format!("写入失败：{error}"))?;
    }

    for item in &manifest.items {
        let path = staging.join(&item.file);
        let bytes = std::fs::read(&path)
            .map_err(|_| format!("manifest 引用的文件不存在：{}", item.file))?;
        let actual = assets::sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(&item.sha256) {
            return Err(format!("文件 {} 的 SHA-256 与 manifest 不一致", item.file));
        }
        // 顺手确认文件确实能被解码，避免导入一批坏图。
        assets::decode_image_bytes(&bytes)
            .map_err(|error| format!("文件 {} {error}", item.file))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("dpa-pack-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png_bytes() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        let mut buffer = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut buffer, image::ImageFormat::Png)
            .unwrap();
        buffer.into_inner()
    }

    fn manifest_json(items: &[(&str, &str, &str)]) -> String {
        let entries: Vec<String> = items
            .iter()
            .map(|(id, file, hash)| {
                format!(
                    r#"{{"id":"{id}","name":"测试装扮","category":"outfit","targetPet":"cat",
                        "bodyPart":"head","layer":3,"price":8,"file":"{file}","sha256":"{hash}"}}"#
                )
            })
            .collect();
        format!(
            r#"{{"schema":"{PACK_SCHEMA}","id":"pack-test","name":"测试包","version":"1.0.0",
                "items":[{}]}}"#,
            entries.join(",")
        )
    }

    fn write_zip(path: &Path, entries: &[(&str, Vec<u8>)]) {
        let file = std::fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn sanitize_rejects_traversal_and_absolute_paths() {
        assert_eq!(
            sanitize_entry_path("cat-hat.png").unwrap(),
            PathBuf::from("cat-hat.png")
        );
        assert_eq!(
            sanitize_entry_path("sub/dir/cat-hat.png").unwrap(),
            PathBuf::from("sub/dir/cat-hat.png")
        );
        assert!(sanitize_entry_path("../evil.png").is_err());
        assert!(sanitize_entry_path("a/../../evil.png").is_err());
        assert!(sanitize_entry_path("/etc/passwd").is_err());
        assert!(sanitize_entry_path("C:\\Windows\\evil.png").is_err());
        assert!(sanitize_entry_path("..\\evil.png").is_err());
        assert!(sanitize_entry_path("").is_err());
    }

    #[test]
    fn extension_whitelist() {
        assert!(is_allowed_extension(Path::new("a.png")));
        assert!(is_allowed_extension(Path::new("a.WEBP")));
        assert!(is_allowed_extension(Path::new("manifest.json")));
        assert!(!is_allowed_extension(Path::new("a.txt")));
        assert!(!is_allowed_extension(Path::new("a.exe")));
        assert!(!is_allowed_extension(Path::new("noext")));
    }

    #[test]
    fn manifest_validation_covers_enums() {
        let hash = "b".repeat(64);
        let manifest: PackManifest =
            serde_json::from_str(&manifest_json(&[("cat-hat", "cat-hat.png", &hash)])).unwrap();
        assert!(validate_manifest(&manifest).is_ok());

        let mut bad = manifest.clone();
        bad.items[0].category = "hat".to_string();
        assert!(validate_manifest(&bad).is_err());

        let mut bad = manifest.clone();
        bad.items[0].body_part = "ear".to_string();
        assert!(validate_manifest(&bad).is_err());

        let mut bad = manifest.clone();
        bad.items[0].target_pet = "dragon".to_string();
        assert!(validate_manifest(&bad).is_err());

        let mut bad = manifest.clone();
        bad.items[0].file = "../evil.png".to_string();
        assert!(validate_manifest(&bad).is_err());

        let mut bad = manifest.clone();
        bad.schema = "desktop-pet/outfit-pack@9".to_string();
        assert!(validate_manifest(&bad).is_err());
    }

    #[test]
    fn valid_pack_imports_and_reports_assets() {
        let dir = temp_dir("ok");
        let png = png_bytes();
        let hash = assets::sha256_hex(&png);
        let manifest = manifest_json(&[("cat-hat", "cat-hat.png", &hash)]);
        let archive = dir.join("pack.zip");
        write_zip(
            &archive,
            &[
                ("manifest.json", manifest.into_bytes()),
                ("cat-hat.png", png),
            ],
        );

        let packs = dir.join("packs");
        let report = import_pack(&archive, &packs).unwrap();
        assert_eq!(report.pack_id, "pack-test");
        assert_eq!(report.items.len(), 1);
        let item = &report.items[0];
        assert_eq!(item.id, "cat-hat");
        assert_eq!(item.category, "outfit");
        assert!(Path::new(&item.asset_path).is_file());
        assert!(packs.join("pack-test").is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_slip_entry_is_rejected_without_writing() {
        let dir = temp_dir("slip");
        let png = png_bytes();
        let hash = assets::sha256_hex(&png);
        let manifest = manifest_json(&[("cat-hat", "cat-hat.png", &hash)]);
        let archive = dir.join("pack.zip");
        write_zip(
            &archive,
            &[
                ("manifest.json", manifest.into_bytes()),
                ("../escaped.png", png),
            ],
        );

        let packs = dir.join("packs");
        let error = import_pack(&archive, &packs).unwrap_err();
        assert!(error.contains(".."), "应指出路径穿越：{error}");
        assert!(!dir.join("escaped.png").exists());
        assert!(!packs.join("pack-test").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disallowed_extension_is_rejected() {
        let dir = temp_dir("ext");
        let png = png_bytes();
        let hash = assets::sha256_hex(&png);
        let manifest = manifest_json(&[("cat-hat", "cat-hat.png", &hash)]);
        let archive = dir.join("pack.zip");
        write_zip(
            &archive,
            &[
                ("manifest.json", manifest.into_bytes()),
                ("cat-hat.png", png),
                ("payload.exe", vec![1, 2, 3]),
            ],
        );
        let packs = dir.join("packs");
        assert!(import_pack(&archive, &packs).is_err());
        assert!(!packs.join("pack-test").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sha256_mismatch_rolls_back() {
        let dir = temp_dir("hash");
        let png = png_bytes();
        let wrong = "c".repeat(64);
        let manifest = manifest_json(&[("cat-hat", "cat-hat.png", &wrong)]);
        let archive = dir.join("pack.zip");
        write_zip(
            &archive,
            &[
                ("manifest.json", manifest.into_bytes()),
                ("cat-hat.png", png),
            ],
        );
        let packs = dir.join("packs");
        let error = import_pack(&archive, &packs).unwrap_err();
        assert!(error.contains("SHA-256"), "{error}");
        assert!(!packs.join("pack-test").exists(), "校验失败必须整包回滚");
        let leftovers: Vec<_> = std::fs::read_dir(&packs)
            .map(|entries| entries.filter_map(Result::ok).collect())
            .unwrap_or_default();
        assert!(leftovers.is_empty(), "不应留下临时目录");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_manifest_is_rejected() {
        let dir = temp_dir("nomanifest");
        let archive = dir.join("pack.zip");
        write_zip(&archive, &[("cat-hat.png", png_bytes())]);
        let packs = dir.join("packs");
        assert!(import_pack(&archive, &packs).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_single_file_is_rejected() {
        let dir = temp_dir("big");
        let png = png_bytes();
        let hash = assets::sha256_hex(&png);
        let manifest = manifest_json(&[("cat-hat", "cat-hat.png", &hash)]);
        let archive = dir.join("pack.zip");
        let huge = vec![0u8; (MAX_FILE_BYTES + 1024) as usize];
        write_zip(
            &archive,
            &[
                ("manifest.json", manifest.into_bytes()),
                ("cat-hat.png", png),
                ("huge.png", huge),
            ],
        );
        let packs = dir.join("packs");
        let error = import_pack(&archive, &packs).unwrap_err();
        assert!(error.contains("上限"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn not_a_zip_is_rejected() {
        let dir = temp_dir("notzip");
        let archive = dir.join("pack.zip");
        std::fs::write(&archive, b"this is not a zip archive").unwrap();
        let packs = dir.join("packs");
        assert!(import_pack(&archive, &packs).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 手动验证：用外部工具（如 PowerShell Compress-Archive）生成的包也能导入。
    /// 设置 `DPA_SAMPLE_PACK` 指向 zip 路径后运行：
    /// `cargo test manual_import_of_external_pack -- --ignored`
    #[test]
    #[ignore]
    fn manual_import_of_external_pack() {
        let Ok(path) = std::env::var("DPA_SAMPLE_PACK") else {
            println!("跳过：未设置 DPA_SAMPLE_PACK");
            return;
        };
        let dir = temp_dir("manual");
        let report = import_pack(Path::new(&path), &dir.join("packs")).unwrap();
        println!("导入成功：{} / {} 件", report.name, report.items.len());
        for item in &report.items {
            println!("  {} -> {}", item.id, item.asset_path);
            assert!(Path::new(&item.asset_path).is_file());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
