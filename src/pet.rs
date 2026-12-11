use crate::assets::AssetLibrary;
use crate::config::AppSettings;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, POINT};
use windows::Win32::Graphics::Gdi::{
    CreatePen, CreateSolidBrush, DeleteObject, Ellipse, LineTo, MoveToEx, Polygon, Rectangle,
    SelectObject, SetBkMode, SetTextColor, TextOutW, HDC, HGDIOBJ, PS_SOLID, TRANSPARENT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BehaviorState {
    Idle,
    Walk,
    Sleep,
    Interact,
    Alert,
}

impl BehaviorState {
    /// 与资源契约一致的状态名（`{pet}_{state}_{frame:02}.png`）。
    pub fn name(self) -> &'static str {
        match self {
            BehaviorState::Idle => "idle",
            BehaviorState::Walk => "walk",
            BehaviorState::Sleep => "sleep",
            BehaviorState::Interact => "interact",
            BehaviorState::Alert => "alert",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetTick {
    Redraw,
    Move(i32),
}

/// 运行期宠物表现体：行为状态、动画帧与渲染缓存。
///
/// 命名与《开发指导文档 v1.1》对齐（评审 P2 消歧）：
/// - 运行期行为状态叫 [`BehaviorState`]；
/// - 持久化档案叫 `PetProfileState`（当前由 `AppSettings` 与 `owned_items` 表承担）。
pub struct PetActor {
    state: BehaviorState,
    frame: u64,
    last_interaction: Instant,
    state_started: Instant,
    direction: i32,
    /// 已穿戴装扮的**渲染缓存**，唯一真源是 `owned_items.equipped`。
    equipped: Vec<String>,
}

impl Default for PetActor {
    fn default() -> Self {
        Self::new()
    }
}

impl PetActor {
    pub fn new() -> Self {
        Self {
            state: BehaviorState::Idle,
            frame: 0,
            last_interaction: Instant::now(),
            state_started: Instant::now(),
            direction: 1,
            equipped: Vec::new(),
        }
    }

    pub fn state(&self) -> BehaviorState {
        self.state
    }

    pub fn notify_interaction(&mut self) {
        self.last_interaction = Instant::now();
        self.state = BehaviorState::Interact;
        self.state_started = self.last_interaction;
        self.frame = 0;
    }

    pub fn notify_reminder(&mut self) {
        self.state = BehaviorState::Alert;
        self.state_started = Instant::now();
        self.frame = 0;
    }

    pub fn set_equipped(&mut self, equipped: Vec<String>) {
        self.equipped = equipped;
    }

    /// 当前应显示的帧序号：按状态持续时间与帧率推进；非循环动画停在最后一帧。
    pub fn frame_index(&self, count: usize, fps: u32, looped: bool, now: Instant) -> usize {
        if count == 0 {
            return 0;
        }
        let elapsed = now.duration_since(self.state_started).as_millis() as u64;
        let step = elapsed * fps.max(1) as u64 / 1000;
        if looped {
            (step % count as u64) as usize
        } else {
            (step as usize).min(count - 1)
        }
    }

    pub fn tick(&mut self, now: Instant) -> PetTick {
        self.frame += 1;
        let idle = now.duration_since(self.last_interaction);

        let next = if self.state == BehaviorState::Alert && self.frame < 120 {
            BehaviorState::Alert
        } else if idle >= Duration::from_secs(90) {
            BehaviorState::Sleep
        } else if self.state == BehaviorState::Interact && self.frame < 40 {
            BehaviorState::Interact
        } else if self.frame % 900 < 180 {
            BehaviorState::Walk
        } else {
            BehaviorState::Idle
        };
        if next != self.state {
            self.state = next;
            self.state_started = now;
        }

        if self.state == BehaviorState::Walk && self.frame % 240 == 0 {
            if self.frame % 1800 == 0 {
                self.direction = -self.direction;
            }
            return PetTick::Move(self.direction * 2);
        }
        PetTick::Redraw
    }
}

pub fn hit_test(x: i32, y: i32, size: u32) -> bool {
    let s = size as f32;
    let px = x as f32;
    let py = y as f32;
    let cx = s / 2.0;
    let body = ((px - cx) / (s * 0.31)).powi(2) + ((py - s * 0.63) / (s * 0.25)).powi(2) <= 1.0;
    let head = ((px - cx) / (s * 0.20)).powi(2) + ((py - s * 0.36) / (s * 0.20)).powi(2) <= 1.0;
    let ear_left = px >= cx - s * 0.22
        && px <= cx - s * 0.06
        && py >= s * 0.14
        && py <= s * 0.33;
    let ear_right = px >= cx + s * 0.06
        && px <= cx + s * 0.22
        && py >= s * 0.14
        && py <= s * 0.33;
    body || head || ear_left || ear_right
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(((b as u32) << 16) | ((g as u32) << 8) | r as u32)
}

unsafe fn draw_cat(hdc: HDC, size: u32, frame: u64) {
    let s = size as i32;
    let cx = s / 2;
    let bob = if frame % 40 < 20 { 1 } else { 0 };
    let body_brush = CreateSolidBrush(rgb(196, 178, 152));
    let body = SelectObject(hdc, HGDIOBJ(body_brush.0));
    let outline = CreatePen(PS_SOLID, 2, rgb(72, 66, 58));
    let pen = SelectObject(hdc, HGDIOBJ(outline.0));

    Ellipse(hdc, cx - s * 31 / 100, s * 39 / 100 + bob, cx + s * 31 / 100, s * 88 / 100 + bob);

    let ear_brush = CreateSolidBrush(rgb(214, 143, 143));
    let old_ear = SelectObject(hdc, HGDIOBJ(ear_brush.0));
    let ear_l = [
        POINT { x: cx - s * 22 / 100, y: s * 28 / 100 },
        POINT { x: cx - s * 16 / 100, y: s * 12 / 100 },
        POINT { x: cx - s * 5 / 100, y: s * 29 / 100 },
    ];
    let ear_r = [
        POINT { x: cx + s * 5 / 100, y: s * 29 / 100 },
        POINT { x: cx + s * 16 / 100, y: s * 12 / 100 },
        POINT { x: cx + s * 22 / 100, y: s * 28 / 100 },
    ];
    Polygon(hdc, &ear_l);
    Polygon(hdc, &ear_r);
    SelectObject(hdc, old_ear);
    DeleteObject(HGDIOBJ(ear_brush.0));

    SelectObject(hdc, HGDIOBJ(body_brush.0));
    Ellipse(hdc, cx - s * 20 / 100, s * 24 / 100 + bob, cx + s * 20 / 100, s * 55 / 100 + bob);

    let eye_brush = CreateSolidBrush(rgb(48, 44, 40));
    let old_eye = SelectObject(hdc, HGDIOBJ(eye_brush.0));
    if frame % 180 < 8 {
        MoveToEx(hdc, cx - s * 11 / 100, s * 39 / 100 + bob, None);
        LineTo(hdc, cx - s * 4 / 100, s * 39 / 100 + bob);
        MoveToEx(hdc, cx + s * 4 / 100, s * 39 / 100 + bob, None);
        LineTo(hdc, cx + s * 11 / 100, s * 39 / 100 + bob);
    } else {
        Ellipse(hdc, cx - s * 11 / 100, s * 35 / 100 + bob, cx - s * 5 / 100, s * 42 / 100 + bob);
        Ellipse(hdc, cx + s * 5 / 100, s * 35 / 100 + bob, cx + s * 11 / 100, s * 42 / 100 + bob);
    }
    SelectObject(hdc, old_eye);
    DeleteObject(HGDIOBJ(eye_brush.0));

    let nose_brush = CreateSolidBrush(rgb(214, 143, 143));
    let old_nose = SelectObject(hdc, HGDIOBJ(nose_brush.0));
    Ellipse(hdc, cx - s * 2 / 100, s * 45 / 100 + bob, cx + s * 2 / 100, s * 48 / 100 + bob);
    SelectObject(hdc, old_nose);
    DeleteObject(HGDIOBJ(nose_brush.0));

    let tail_wag = if frame % 30 < 15 { 1 } else { -1 };
    MoveToEx(hdc, cx + s * 28 / 100, s * 78 / 100 + bob, None);
    LineTo(hdc, cx + s * 42 / 100, s * (67 + tail_wag) / 100 + bob);
    LineTo(hdc, cx + s * 47 / 100, s * (52 + tail_wag) / 100 + bob);

    SelectObject(hdc, pen);
    SelectObject(hdc, body);
    DeleteObject(HGDIOBJ(outline.0));
    DeleteObject(HGDIOBJ(body_brush.0));
}

unsafe fn draw_dog(hdc: HDC, size: u32, frame: u64) {
    let s = size as i32;
    let cx = s / 2;
    let bob = if frame % 44 < 22 { 1 } else { 0 };
    let body_brush = CreateSolidBrush(rgb(206, 168, 118));
    let body = SelectObject(hdc, HGDIOBJ(body_brush.0));
    let outline = CreatePen(PS_SOLID, 2, rgb(80, 62, 42));
    let pen = SelectObject(hdc, HGDIOBJ(outline.0));

    Ellipse(hdc, cx - s * 32 / 100, s * 39 / 100 + bob, cx + s * 32 / 100, s * 88 / 100 + bob);

    let ear_brush = CreateSolidBrush(rgb(140, 104, 70));
    let old_ear = SelectObject(hdc, HGDIOBJ(ear_brush.0));
    Ellipse(hdc, cx - s * 27 / 100, s * 22 / 100 + bob, cx - s * 8 / 100, s * 47 / 100 + bob);
    Ellipse(hdc, cx + s * 8 / 100, s * 22 / 100 + bob, cx + s * 27 / 100, s * 47 / 100 + bob);
    SelectObject(hdc, old_ear);
    DeleteObject(HGDIOBJ(ear_brush.0));

    SelectObject(hdc, HGDIOBJ(body_brush.0));
    Ellipse(hdc, cx - s * 21 / 100, s * 24 / 100 + bob, cx + s * 21 / 100, s * 56 / 100 + bob);

    let eye_brush = CreateSolidBrush(rgb(48, 40, 32));
    let old_eye = SelectObject(hdc, HGDIOBJ(eye_brush.0));
    Ellipse(hdc, cx - s * 11 / 100, s * 35 / 100 + bob, cx - s * 5 / 100, s * 41 / 100 + bob);
    Ellipse(hdc, cx + s * 5 / 100, s * 35 / 100 + bob, cx + s * 11 / 100, s * 41 / 100 + bob);
    SelectObject(hdc, old_eye);
    DeleteObject(HGDIOBJ(eye_brush.0));

    let nose_brush = CreateSolidBrush(rgb(48, 40, 32));
    let old_nose = SelectObject(hdc, HGDIOBJ(nose_brush.0));
    Ellipse(hdc, cx - s * 3 / 100, s * 45 / 100 + bob, cx + s * 3 / 100, s * 49 / 100 + bob);
    SelectObject(hdc, old_nose);
    DeleteObject(HGDIOBJ(nose_brush.0));

    let tail_wag = if frame % 24 < 12 { 1 } else { -1 };
    MoveToEx(hdc, cx + s * 30 / 100, s * 76 / 100 + bob, None);
    LineTo(hdc, cx + s * 44 / 100, s * (65 + tail_wag) / 100 + bob);
    LineTo(hdc, cx + s * 48 / 100, s * (51 + tail_wag) / 100 + bob);

    SelectObject(hdc, pen);
    SelectObject(hdc, body);
    DeleteObject(HGDIOBJ(outline.0));
    DeleteObject(HGDIOBJ(body_brush.0));
}

unsafe fn draw_outfits(hdc: HDC, size: u32, pet_type: &str, equipped: &[String]) {
    let s = size as i32;
    let cx = s / 2;
    for item in equipped {
        if item.as_str() == format!("{pet_type}-hat") {
            let brush = CreateSolidBrush(rgb(190, 70, 70));
            let old = SelectObject(hdc, HGDIOBJ(brush.0));
            Rectangle(hdc, cx - s * 19 / 100, s * 12 / 100, cx + s * 19 / 100, s * 25 / 100);
            Ellipse(hdc, cx - s * 25 / 100, s * 22 / 100, cx + s * 25 / 100, s * 28 / 100);
            SelectObject(hdc, old);
            DeleteObject(HGDIOBJ(brush.0));
        } else if item.as_str() == format!("{pet_type}-scarf") {
            let brush = CreateSolidBrush(rgb(70, 130, 180));
            let old = SelectObject(hdc, HGDIOBJ(brush.0));
            Rectangle(hdc, cx - s * 18 / 100, s * 53 / 100, cx + s * 18 / 100, s * 60 / 100);
            SelectObject(hdc, old);
            DeleteObject(HGDIOBJ(brush.0));
        } else if item.as_str() == format!("{pet_type}-glasses") {
            let pen = CreatePen(PS_SOLID, 2, rgb(60, 60, 70));
            let old = SelectObject(hdc, HGDIOBJ(pen.0));
            Ellipse(hdc, cx - s * 13 / 100, s * 33 / 100, cx - s * 3 / 100, s * 43 / 100);
            Ellipse(hdc, cx + s * 3 / 100, s * 33 / 100, cx + s * 13 / 100, s * 43 / 100);
            MoveToEx(hdc, cx - s * 3 / 100, s * 38 / 100, None);
            LineTo(hdc, cx + s * 3 / 100, s * 38 / 100);
            SelectObject(hdc, old);
            DeleteObject(HGDIOBJ(pen.0));
        }
    }
}

pub unsafe fn render_pet(
    hdc: HDC,
    bits: *mut u8,
    settings: &AppSettings,
    pet: &PetActor,
    assets: &AssetLibrary,
) {
    let size = settings.window_size as usize;
    if bits.is_null() {
        return;
    }
    let pixels = std::slice::from_raw_parts_mut(bits, size * size * 4);
    pixels.fill(0);
    SetBkMode(hdc, TRANSPARENT);

    // 本体：优先用帧资源，缺失时回退到 GDI 程序化占位图形。
    let mut used_frames = false;
    if let Some(animation) = assets.animation(&settings.pet_type, pet.state().name()) {
        if !animation.frames.is_empty() {
            let index = pet.frame_index(
                animation.frames.len(),
                animation.fps,
                animation.looped,
                Instant::now(),
            );
            animation.frames[index].copy_into(pixels);
            used_frames = true;
        }
    }
    if !used_frames {
        if settings.pet_type == "dog" {
            draw_dog(hdc, size as u32, pet.frame);
        } else {
            draw_cat(hdc, size as u32, pet.frame);
        }
    }

    // 装扮：有资源图片的按 layer 顺序做预乘 alpha 叠加，其余走内置程序化绘制。
    let mut procedural: Vec<String> = Vec::new();
    for id in &pet.equipped {
        match assets.outfit(id) {
            Some(image) => image.blend_into(pixels),
            None => procedural.push(id.clone()),
        }
    }
    if !procedural.is_empty() {
        draw_outfits(hdc, size as u32, &settings.pet_type, &procedural);
    }

    let name: Vec<u16> = settings
        .pet_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    SetTextColor(hdc, rgb(64, 56, 48));
    TextOutW(hdc, size as i32 / 2 - 24, size as i32 * 92 / 100, &name);

    if pet.state() == BehaviorState::Sleep {
        let zzz: Vec<u16> = "Zzz".encode_utf16().chain(std::iter::once(0)).collect();
        SetTextColor(hdc, rgb(110, 110, 150));
        TextOutW(hdc, size as i32 * 68 / 100, size as i32 * 18 / 100, &zzz);
    }

    // GDI 写入的像素 alpha 恒为 0，需要补成不透明；
    // 帧资源是预乘 alpha，全透明像素的 RGB 必为 0，不会被这条规则误伤。
    for pixel in pixels.chunks_exact_mut(4) {
        if pixel[3] == 0 && (pixel[0] != 0 || pixel[1] != 0 || pixel[2] != 0) {
            pixel[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_covers_body_and_rejects_corner() {
        assert!(hit_test(110, 140, 220));
        assert!(hit_test(110, 80, 220));
        assert!(!hit_test(5, 5, 220));
        assert!(!hit_test(215, 215, 220));
    }

    #[test]
    fn interaction_resets_to_interact_state() {
        let mut pet = PetActor::new();
        pet.notify_interaction();
        assert_eq!(pet.state(), BehaviorState::Interact);
        let _ = pet.tick(Instant::now());
    }

    #[test]
    fn long_idle_enters_sleep() {
        let mut pet = PetActor::new();
        pet.last_interaction = Instant::now() - Duration::from_secs(120);
        let _ = pet.tick(Instant::now());
        assert_eq!(pet.state(), BehaviorState::Sleep);
    }

    #[test]
    fn state_names_match_resource_contract() {
        assert_eq!(BehaviorState::Idle.name(), "idle");
        assert_eq!(BehaviorState::Walk.name(), "walk");
        assert_eq!(BehaviorState::Sleep.name(), "sleep");
        assert_eq!(BehaviorState::Interact.name(), "interact");
        assert_eq!(BehaviorState::Alert.name(), "alert");
    }

    #[test]
    fn frame_index_advances_and_clamps() {
        let pet = PetActor::new();
        let start = pet.state_started;
        // 12fps × 4 帧循环：250ms → 第 3 帧，1s → 回到第 0 帧
        assert_eq!(pet.frame_index(4, 12, true, start), 0);
        assert_eq!(
            pet.frame_index(4, 12, true, start + Duration::from_millis(250)),
            3
        );
        assert_eq!(
            pet.frame_index(4, 12, true, start + Duration::from_millis(1000)),
            0
        );
        // 非循环动画停在最后一帧
        assert_eq!(
            pet.frame_index(4, 12, false, start + Duration::from_secs(5)),
            3
        );
        assert_eq!(pet.frame_index(0, 12, true, start), 0);
    }

    #[test]
    fn state_change_restarts_animation_clock() {
        let mut pet = PetActor::new();
        let before = pet.state_started;
        std::thread::sleep(Duration::from_millis(5));
        pet.notify_interaction();
        assert_eq!(pet.state(), BehaviorState::Interact);
        assert!(pet.state_started > before);
    }
}
