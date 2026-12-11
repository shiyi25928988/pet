//! 美术资源加载与帧动画（`TODO.md` C1）。
//!
//! 契约见《桌面宠物助手_美术资源契约.md》：256×256 画布、脚底中心锚点、
//! `{pet}_{state}_{frame:02}.png` 命名、manifest 描述帧率与帧序。
//! 资源缺失或校验失败时**不报错退出**，调用方继续使用 GDI 程序化占位图形。

use image::RgbaImage;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 契约基准画布边长。
pub const BASE_SIZE: u32 = 256;
/// 契约锚点：脚底中心。
pub const ANCHOR: (u32, u32) = (128, 240);
pub const PET_SCHEMA: &str = "desktop-pet/pet-manifest@1";
pub const PACK_SCHEMA: &str = "desktop-pet/outfit-pack@1";
/// 与 `pet::BehaviorState` 一一对应的状态名。
pub const STATES: [&str; 5] = ["idle", "walk", "sleep", "interact", "alert"];
/// 契约固定的 `bodyPart` 枚举。
pub const BODY_PARTS: [&str; 6] = ["head", "body", "tail", "feet", "skin", "theme"];
pub const PET_TYPES: [&str; 2] = ["cat", "dog"];
/// 允许的图片扩展名（与导入白名单一致）。
pub const IMAGE_EXT: [&str; 2] = ["png", "webp"];

/// 文件内容的 SHA-256（64 位小写十六进制）。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 资源 ID 规则：小写字母、数字、`-`、`_`，长度 ≤ 32。
pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|c| c.is_ascii_hexdigit())
}

/// 文件名是否安全：不含路径分隔符、不含 `..`、扩展名在白名单内。
pub fn is_safe_image_name(name: &str) -> bool {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return false;
    }
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| IMAGE_EXT.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

#[derive(Debug, Clone, Deserialize)]
pub struct Anchor {
    pub x: u32,
    pub y: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub anchor: Anchor,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AnimationSpec {
    pub fps: u32,
    #[serde(rename = "loop")]
    pub looped: bool,
    pub frames: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PetManifest {
    pub schema: String,
    pub id: String,
    pub pet: String,
    pub version: String,
    pub canvas: Canvas,
    pub animations: HashMap<String, AnimationSpec>,
    /// 文件名 → SHA-256；可为空，为空时跳过逐文件校验。
    #[serde(default)]
    pub files: HashMap<String, String>,
}

impl PetManifest {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != PET_SCHEMA {
            return Err(format!("不支持的 manifest schema：{}", self.schema));
        }
        if !PET_TYPES.contains(&self.pet.as_str()) {
            return Err(format!("未知的宠物类型：{}", self.pet));
        }
        if !is_valid_id(&self.id) {
            return Err(format!("非法的资源 ID：{}", self.id));
        }
        if self.version.trim().is_empty() {
            return Err("缺少版本号".to_string());
        }
        if self.canvas.width != BASE_SIZE || self.canvas.height != BASE_SIZE {
            return Err(format!(
                "画布必须是 {BASE_SIZE}×{BASE_SIZE}，实际为 {}×{}",
                self.canvas.width, self.canvas.height
            ));
        }
        if (self.canvas.anchor.x, self.canvas.anchor.y) != ANCHOR {
            return Err(format!(
                "锚点必须是脚底中心 {:?}，实际为 ({}, {})",
                ANCHOR, self.canvas.anchor.x, self.canvas.anchor.y
            ));
        }
        for (state, spec) in &self.animations {
            if !STATES.contains(&state.as_str()) {
                return Err(format!("未知的状态：{state}"));
            }
            if !(1..=60).contains(&spec.fps) {
                return Err(format!("状态 {state} 的帧率超出 1–60：{}", spec.fps));
            }
            if spec.frames.is_empty() || spec.frames.len() > 99 {
                return Err(format!("状态 {state} 的帧数必须在 1–99 之间"));
            }
            for frame in &spec.frames {
                if !is_safe_image_name(frame) {
                    return Err(format!("状态 {state} 的帧文件名非法：{frame}"));
                }
                if !self.files.is_empty() {
                    match self.files.get(frame) {
                        Some(hash) if is_sha256_hex(hash) => {}
                        Some(_) => return Err(format!("帧 {frame} 的 SHA-256 格式非法")),
                        None => return Err(format!("帧 {frame} 未在 files 中登记")),
                    }
                }
            }
        }
        for (name, hash) in &self.files {
            if !is_safe_image_name(name) {
                return Err(format!("files 中存在非法文件名：{name}"));
            }
            if !is_sha256_hex(hash) {
                return Err(format!("文件 {name} 的 SHA-256 格式非法"));
            }
        }
        Ok(())
    }
}

/// 已按目标窗口尺寸缩放、并转成 **BGRA 预乘 alpha** 的位图，可直接写入 DIB。
#[derive(Debug, Clone, PartialEq)]
pub struct ScaledImage {
    pub size: u32,
    pub data: Vec<u8>,
}

impl ScaledImage {
    /// 双线性缩放（在预乘 alpha 空间插值，避免半透明边缘发黑/发白）。
    pub fn from_rgba(src: &RgbaImage, size: u32) -> Self {
        let (sw, sh) = src.dimensions();
        let mut data = vec![0u8; size as usize * size as usize * 4];
        if sw == 0 || sh == 0 || size == 0 {
            return Self { size, data };
        }
        let raw = src.as_raw();
        for y in 0..size {
            let fy = ((y as f32 + 0.5) * sh as f32 / size as f32 - 0.5).max(0.0);
            let y0 = (fy.floor() as u32).min(sh - 1);
            let y1 = (y0 + 1).min(sh - 1);
            let wy = fy - fy.floor();
            for x in 0..size {
                let fx = ((x as f32 + 0.5) * sw as f32 / size as f32 - 0.5).max(0.0);
                let x0 = (fx.floor() as u32).min(sw - 1);
                let x1 = (x0 + 1).min(sw - 1);
                let wx = fx - fx.floor();
                let mut acc = [0f32; 4];
                for (px, py, weight) in [
                    (x0, y0, (1.0 - wx) * (1.0 - wy)),
                    (x1, y0, wx * (1.0 - wy)),
                    (x0, y1, (1.0 - wx) * wy),
                    (x1, y1, wx * wy),
                ] {
                    let index = ((py * sw + px) * 4) as usize;
                    let alpha = raw[index + 3] as f32 / 255.0;
                    acc[0] += raw[index] as f32 * alpha * weight;
                    acc[1] += raw[index + 1] as f32 * alpha * weight;
                    acc[2] += raw[index + 2] as f32 * alpha * weight;
                    acc[3] += raw[index + 3] as f32 * weight;
                }
                let offset = ((y * size + x) * 4) as usize;
                data[offset] = acc[2].round().clamp(0.0, 255.0) as u8;
                data[offset + 1] = acc[1].round().clamp(0.0, 255.0) as u8;
                data[offset + 2] = acc[0].round().clamp(0.0, 255.0) as u8;
                data[offset + 3] = acc[3].round().clamp(0.0, 255.0) as u8;
            }
        }
        Self { size, data }
    }

    /// 覆盖写入（宠物本体帧）。
    pub fn copy_into(&self, dst: &mut [u8]) {
        let len = self.data.len().min(dst.len());
        dst[..len].copy_from_slice(&self.data[..len]);
    }

    /// 预乘 alpha 叠加（装扮图层）。
    pub fn blend_into(&self, dst: &mut [u8]) {
        let len = self.data.len().min(dst.len());
        let mut index = 0;
        while index + 4 <= len {
            let src_alpha = self.data[index + 3] as u32;
            if src_alpha == 255 {
                dst[index..index + 4].copy_from_slice(&self.data[index..index + 4]);
            } else if src_alpha > 0 {
                let inverse = 255 - src_alpha;
                for channel in 0..3 {
                    let blended = self.data[index + channel] as u32
                        + dst[index + channel] as u32 * inverse / 255;
                    dst[index + channel] = blended.min(255) as u8;
                }
                let alpha = src_alpha + dst[index + 3] as u32 * inverse / 255;
                dst[index + 3] = alpha.min(255) as u8;
            }
            index += 4;
        }
    }
}

#[derive(Debug, Clone)]
pub struct Animation {
    pub fps: u32,
    pub looped: bool,
    pub frames: Vec<ScaledImage>,
}

/// 内存中的资源库：按当前窗口尺寸预缩放，渲染时只做拷贝/叠加。
#[derive(Debug, Clone, Default)]
pub struct AssetLibrary {
    pets: HashMap<String, HashMap<String, Animation>>,
    outfits: HashMap<String, ScaledImage>,
}

impl AssetLibrary {
    pub fn empty() -> Self {
        Self {
            pets: HashMap::new(),
            outfits: HashMap::new(),
        }
    }

    /// 加载内置资源根目录（`<root>/pets/<pet>/manifest.json`）与已登记的装扮图片。
    /// 返回资源库与需要提示用户的告警；单个资源失败只跳过，不影响其它资源。
    pub fn load(
        size: u32,
        asset_roots: &[PathBuf],
        outfit_files: &[(String, PathBuf)],
    ) -> (Self, Vec<String>) {
        let mut library = Self::empty();
        let mut warnings = Vec::new();
        for root in asset_roots {
            for pet in PET_TYPES {
                let dir = root.join("pets").join(pet);
                let manifest_path = dir.join("manifest.json");
                if !manifest_path.is_file() {
                    continue;
                }
                match load_pet(&dir, &manifest_path, size) {
                    Ok(animations) => {
                        library.pets.insert(pet.to_string(), animations);
                    }
                    Err(error) => warnings.push(format!("宠物资源 {pet} 加载失败：{error}")),
                }
            }
        }
        for (id, path) in outfit_files {
            match decode_image(path).map(|image| ScaledImage::from_rgba(&image, size)) {
                Ok(image) => {
                    library.outfits.insert(id.clone(), image);
                }
                Err(error) => warnings.push(format!("装扮 {id} 加载失败：{error}")),
            }
        }
        (library, warnings)
    }

    pub fn animation(&self, pet: &str, state: &str) -> Option<&Animation> {
        self.pets.get(pet).and_then(|states| states.get(state))
    }

    pub fn outfit(&self, id: &str) -> Option<&ScaledImage> {
        self.outfits.get(id)
    }
}

/// 解码 PNG / WebP 为 RGBA8。
pub fn decode_image(path: &Path) -> Result<RgbaImage, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("读取失败：{error}"))?;
    decode_image_bytes(&bytes)
}

pub fn decode_image_bytes(bytes: &[u8]) -> Result<RgbaImage, String> {
    image::load_from_memory(bytes)
        .map(|image| image.to_rgba8())
        .map_err(|error| format!("解码失败：{error}"))
}

fn load_pet(
    dir: &Path,
    manifest_path: &Path,
    size: u32,
) -> Result<HashMap<String, Animation>, String> {
    let text = std::fs::read_to_string(manifest_path).map_err(|error| error.to_string())?;
    let manifest: PetManifest =
        serde_json::from_str(&text).map_err(|error| format!("manifest 解析失败：{error}"))?;
    manifest.validate()?;
    let mut animations = HashMap::new();
    for (state, spec) in &manifest.animations {
        let mut frames = Vec::with_capacity(spec.frames.len());
        for name in &spec.frames {
            let path = dir.join(name);
            let bytes = std::fs::read(&path)
                .map_err(|error| format!("帧 {name} 读取失败：{error}"))?;
            if let Some(expected) = manifest.files.get(name) {
                let actual = sha256_hex(&bytes);
                if !actual.eq_ignore_ascii_case(expected) {
                    return Err(format!("帧 {name} 的 SHA-256 与 manifest 不一致"));
                }
            }
            let image = decode_image_bytes(&bytes)
                .map_err(|error| format!("帧 {name} {error}"))?;
            frames.push(ScaledImage::from_rgba(&image, size));
        }
        animations.insert(
            state.clone(),
            Animation {
                fps: spec.fps,
                looped: spec.looped,
                frames,
            },
        );
    }
    Ok(animations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn manifest_json(extra_files: &str) -> String {
        format!(
            r#"{{
              "schema": "{PET_SCHEMA}",
              "id": "cat-default",
              "pet": "cat",
              "version": "1.0.0",
              "canvas": {{ "width": 256, "height": 256, "anchor": {{ "x": 128, "y": 240 }} }},
              "animations": {{
                "idle": {{ "fps": 12, "loop": true, "frames": ["cat_idle_00.png"] }},
                "interact": {{ "fps": 24, "loop": false, "frames": ["cat_interact_00.png"] }}
              }}{extra_files}
            }}"#
        )
    }

    #[test]
    fn manifest_validation_accepts_contract_shape() {
        let manifest: PetManifest = serde_json::from_str(&manifest_json("")).unwrap();
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn manifest_validation_rejects_bad_values() {
        let mut manifest: PetManifest = serde_json::from_str(&manifest_json("")).unwrap();
        manifest.schema = "desktop-pet/pet-manifest@2".to_string();
        assert!(manifest.validate().is_err());

        let mut manifest: PetManifest = serde_json::from_str(&manifest_json("")).unwrap();
        manifest.canvas.anchor.y = 100;
        assert!(manifest.validate().is_err());

        let mut manifest: PetManifest = serde_json::from_str(&manifest_json("")).unwrap();
        manifest.animations.get_mut("idle").unwrap().fps = 0;
        assert!(manifest.validate().is_err());

        let mut manifest: PetManifest = serde_json::from_str(&manifest_json("")).unwrap();
        manifest.animations.get_mut("idle").unwrap().frames =
            vec!["../evil.png".to_string()];
        assert!(manifest.validate().is_err());

        let mut manifest: PetManifest = serde_json::from_str(&manifest_json("")).unwrap();
        manifest.animations.insert(
            "dance".to_string(),
            AnimationSpec {
                fps: 12,
                looped: true,
                frames: vec!["cat_dance_00.png".to_string()],
            },
        );
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn manifest_requires_registered_files_when_files_present() {
        let hash = "a".repeat(64);
        let json = manifest_json(&format!(
            r#", "files": {{ "cat_idle_00.png": "{hash}" }}"#
        ));
        let manifest: PetManifest = serde_json::from_str(&json).unwrap();
        // interact 帧未登记在 files 中，应被拒绝
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn id_and_name_rules() {
        assert!(is_valid_id("cat-winter_hat01"));
        assert!(!is_valid_id(""));
        assert!(!is_valid_id("Cat"));
        assert!(!is_valid_id(&"x".repeat(33)));
        assert!(is_safe_image_name("cat_idle_00.png"));
        assert!(is_safe_image_name("cat_idle_00.webp"));
        assert!(!is_safe_image_name("cat_idle_00.jpg"));
        assert!(!is_safe_image_name("../cat_idle_00.png"));
        assert!(!is_safe_image_name("sub/cat_idle_00.png"));
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn scaling_preserves_premultiplied_alpha() {
        // 2×2：左上不透明红，其余全透明
        let mut src = RgbaImage::new(2, 2);
        src.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        let scaled = ScaledImage::from_rgba(&src, 4);
        assert_eq!(scaled.data.len(), 4 * 4 * 4);
        // 左上角像素：BGRA 预乘，应为 B=0 G=0 R=255 A=255
        assert_eq!(&scaled.data[0..4], &[0, 0, 255, 255]);
        // 透明像素必须连 RGB 一起为 0，否则会被渲染层的 alpha 修正规则误伤
        let last = scaled.data.len() - 4;
        assert_eq!(&scaled.data[last..], &[0, 0, 0, 0]);
    }

    #[test]
    fn blend_over_respects_alpha() {
        let mut base = ScaledImage {
            size: 1,
            data: vec![0, 0, 255, 255], // 不透明红（BGRA）
        };
        let overlay = ScaledImage {
            size: 1,
            data: vec![255, 255, 255, 128], // 半透明白（预乘）
        };
        overlay.blend_into(&mut base.data);
        // 预乘叠加：dst = src + dst * (255-128)/255
        assert_eq!(base.data[0], 255);
        assert_eq!(base.data[1], 255);
        assert_eq!(base.data[2], 255);
        assert_eq!(base.data[3], 255);

        let mut empty = vec![0u8; 4];
        let opaque = ScaledImage {
            size: 1,
            data: vec![10, 20, 30, 255],
        };
        opaque.blend_into(&mut empty);
        assert_eq!(empty, vec![10, 20, 30, 255]);
    }

    #[test]
    fn empty_library_has_no_resources() {
        let library = AssetLibrary::empty();
        assert!(library.animation("cat", "idle").is_none());
        assert!(library.outfit("cat-hat").is_none());
    }

    fn write_png(path: &Path, color: [u8; 4]) {
        let image = RgbaImage::from_pixel(256, 256, Rgba(color));
        let mut buffer = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut buffer, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(path, buffer.into_inner()).unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("dpa-assets-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn build_asset_dir(root: &Path, tamper_hash: bool) {
        let pet_dir = root.join("pets").join("cat");
        std::fs::create_dir_all(&pet_dir).unwrap();
        write_png(&pet_dir.join("cat_idle_00.png"), [200, 60, 60, 255]);
        write_png(&pet_dir.join("cat_idle_01.png"), [60, 200, 60, 255]);
        let first = std::fs::read(pet_dir.join("cat_idle_00.png")).unwrap();
        let second = std::fs::read(pet_dir.join("cat_idle_01.png")).unwrap();
        let hash_one = if tamper_hash {
            "d".repeat(64)
        } else {
            sha256_hex(&first)
        };
        let manifest = format!(
            r#"{{
              "schema": "{PET_SCHEMA}",
              "id": "cat-test",
              "pet": "cat",
              "version": "1.0.0",
              "canvas": {{ "width": 256, "height": 256, "anchor": {{ "x": 128, "y": 240 }} }},
              "animations": {{
                "idle": {{ "fps": 12, "loop": true,
                           "frames": ["cat_idle_00.png", "cat_idle_01.png"] }}
              }},
              "files": {{
                "cat_idle_00.png": "{hash_one}",
                "cat_idle_01.png": "{}"
              }}
            }}"#,
            sha256_hex(&second)
        );
        std::fs::write(pet_dir.join("manifest.json"), manifest).unwrap();
    }

    #[test]
    fn loads_frames_from_disk_and_scales_to_window() {
        let root = temp_dir("load");
        build_asset_dir(&root, false);
        let (library, warnings) = AssetLibrary::load(220, &[root.clone()], &[]);
        assert!(warnings.is_empty(), "{warnings:?}");
        let animation = library.animation("cat", "idle").expect("应加载出 idle 动画");
        assert_eq!(animation.frames.len(), 2);
        assert_eq!(animation.fps, 12);
        assert!(animation.looped);
        assert_eq!(animation.frames[0].data.len(), 220 * 220 * 4);
        // 没有声明的状态不应凭空出现
        assert!(library.animation("cat", "walk").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn frame_hash_mismatch_is_reported() {
        let root = temp_dir("tamper");
        build_asset_dir(&root, true);
        let (_, warnings) = AssetLibrary::load(220, &[root.clone()], &[]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("SHA-256"), "{warnings:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
