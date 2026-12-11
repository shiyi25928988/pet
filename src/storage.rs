use crate::backup;
use crate::config;
use rusqlite::{params, Connection, OptionalExtension, Result};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Store {
    conn: Connection,
    path: PathBuf,
}

/// 装扮类别（评审 P2 术语统一）：装扮 / 皮肤 / 主题。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutfitCategory {
    Outfit,
    Skin,
    Theme,
}

impl OutfitCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            OutfitCategory::Outfit => "outfit",
            OutfitCategory::Skin => "skin",
            OutfitCategory::Theme => "theme",
        }
    }

    /// 界面展示名。
    pub fn label(self) -> &'static str {
        match self {
            OutfitCategory::Outfit => "装扮",
            OutfitCategory::Skin => "皮肤",
            OutfitCategory::Theme => "主题",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "outfit" => Some(OutfitCategory::Outfit),
            "skin" => Some(OutfitCategory::Skin),
            "theme" => Some(OutfitCategory::Theme),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outfit {
    pub id: String,
    pub name: String,
    pub category: OutfitCategory,
    pub target_pet: String,
    pub price: i64,
    pub layer: i32,
    pub body_part: String,
    pub owned: bool,
    pub equipped: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatMessage {
    pub id: i64,
    pub role: String,
    pub content: String,
    /// 写入时估算的 token 数（评审 P2 新增），用于按 token 控制上下文长度。
    pub token_count: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Todo {
    pub id: String,
    pub title: String,
    pub due_at: i64,
    pub source: String,
    pub confirmed_at: Option<i64>,
    pub done: bool,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn unique_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{prefix}-{nanos}")
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("备份文件")
        .to_string()
}

impl Store {
    /// 打开（或创建）本地数据库，并在启动时完成完整性检查、损坏恢复与每日备份。
    /// 返回数据库以及需要提示用户的信息（`None` 表示一切正常）。
    pub fn open_with_recovery() -> (Self, Option<String>) {
        let dir = config::config_dir();
        if let Err(error) = std::fs::create_dir_all(&dir) {
            return (
                Self::memory_store(),
                Some(format!(
                    "无法创建数据目录（{error}），本次运行使用内存数据，不会保存。"
                )),
            );
        }
        let db_path = dir.join("pet.db");
        let backup_dir = backup::backup_dir_for(&db_path);
        let mut notice = None;
        if let Some(recovery) = backup::recover_if_corrupt(&db_path, &backup_dir, now_secs()) {
            notice = Some(match (&recovery.restored_from, &recovery.quarantined) {
                (Some(source), _) => format!(
                    "检测到本地数据损坏，已从备份 {} 恢复。",
                    display_name(source)
                ),
                (None, Some(saved)) => format!(
                    "检测到本地数据损坏且没有可用备份，已重置为默认数据；损坏文件已另存为 {}。",
                    display_name(saved)
                ),
                (None, None) => {
                    "检测到本地数据损坏且没有可用备份，已重置为默认数据。".to_string()
                }
            });
        }
        let store = match Self::open_path(db_path.clone()) {
            Ok(store) => store,
            Err(error) => {
                // 恢复后仍打不开：隔离现场并退回内存库，保证宠物本体功能可用。
                let saved = backup::quarantine(&db_path, now_secs());
                let detail = match saved {
                    Some(path) => format!("损坏文件已另存为 {}。", display_name(&path)),
                    None => String::new(),
                };
                notice = Some(format!(
                    "本地数据库无法打开（{error}），本次运行使用内存数据，不会保存。{detail}"
                ));
                Self::memory_store()
            }
        };
        let _ = store.ensure_daily_backup();
        (store, notice)
    }

    /// 内存数据库：用于启动兜底与单元测试，不落盘。
    pub fn memory_store() -> Self {
        Self::open_path(PathBuf::from(":memory:")).expect("内存数据库")
    }

    pub fn is_persistent(&self) -> bool {
        self.path.as_os_str() != ":memory:"
    }

    /// 每日首次启动生成一份备份并清理旧备份；返回新生成的备份路径。
    pub fn ensure_daily_backup(&self) -> Option<PathBuf> {
        if !self.is_persistent() {
            return None;
        }
        let dir = backup::backup_dir_for(&self.path);
        std::fs::create_dir_all(&dir).ok()?;
        let now = now_secs();
        if backup::has_backup_for_day(&dir, &backup::day_stamp(now)) {
            return None;
        }
        let target = dir.join(format!("pet-{}.db", backup::timestamp(now)));
        // 在线备份 API：WAL 模式下也能拿到一致性快照。
        if self
            .conn
            .backup(rusqlite::MAIN_DB, &target, rusqlite::backup::NO_PROGRESS)
            .is_err()
        {
            let _ = std::fs::remove_file(&target);
            return None;
        }
        if !backup::seal_backup(&target) {
            let _ = std::fs::remove_file(&target);
            return None;
        }
        backup::prune(&dir, backup::KEEP_BACKUPS);
        Some(target)
    }

    pub fn open_path(path: PathBuf) -> Result<Self> {
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS points_ledger (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 delta INTEGER NOT NULL,
                 reason TEXT NOT NULL,
                 balance_after INTEGER NOT NULL,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS outfits (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 category TEXT NOT NULL,
                 target_pet TEXT NOT NULL,
                 price INTEGER NOT NULL,
                 layer INTEGER NOT NULL,
                 body_part TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS owned_items (
                 outfit_id TEXT PRIMARY KEY REFERENCES outfits(id),
                 acquired_at INTEGER NOT NULL,
                 equipped INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS todos (
                 id TEXT PRIMARY KEY,
                 title TEXT NOT NULL,
                 due_at INTEGER NOT NULL,
                 source TEXT NOT NULL,
                 confirmed_at INTEGER,
                 done INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS chat_sessions (
                 id TEXT PRIMARY KEY,
                 persona_id TEXT NOT NULL,
                 title TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS chat_messages (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 session_id TEXT NOT NULL,
                 role TEXT NOT NULL,
                 content TEXT NOT NULL,
                 token_count INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS memory_context (
                 session_id TEXT PRIMARY KEY,
                 summary TEXT NOT NULL,
                 last_message_id INTEGER NOT NULL DEFAULT 0,
                 updated_at INTEGER NOT NULL
             );
             INSERT OR IGNORE INTO meta(key, value) VALUES ('points', '0');
             -- 术语统一（评审 P2）：category 收敛为 outfit / skin / theme，旧值按装扮处理。
             UPDATE outfits SET category='outfit'
              WHERE category NOT IN ('outfit','skin','theme');",
        )?;
        let seeds = [
            ("cat-hat", "小猫帽", OutfitCategory::Outfit.as_str(), "cat", 5, 3, "head"),
            ("cat-scarf", "小猫围巾", OutfitCategory::Outfit.as_str(), "cat", 8, 2, "body"),
            ("cat-glasses", "小猫眼镜", OutfitCategory::Outfit.as_str(), "cat", 12, 4, "head"),
            ("dog-hat", "小狗帽", OutfitCategory::Outfit.as_str(), "dog", 5, 3, "head"),
            ("dog-scarf", "小狗围巾", OutfitCategory::Outfit.as_str(), "dog", 8, 2, "body"),
            ("dog-glasses", "小狗眼镜", OutfitCategory::Outfit.as_str(), "dog", 12, 4, "head"),
        ];
        for seed in seeds {
            conn.execute(
                "INSERT OR IGNORE INTO outfits(id,name,category,target_pet,price,layer,body_part)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![seed.0, seed.1, seed.2, seed.3, seed.4, seed.5, seed.6],
            )?;
        }
        Ok(Self { conn, path })
    }

    pub fn balance(&self) -> i64 {
        self.conn
            .query_row("SELECT value FROM meta WHERE key='points'", [], |row| {
                row.get::<_, String>(0)
            })
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0)
    }

    pub fn add_points(&self, delta: i64, reason: &str) -> Result<i64> {
        let tx = self.conn.unchecked_transaction()?;
        let current: String = tx.query_row("SELECT value FROM meta WHERE key='points'", [], |row| {
            row.get(0)
        })?;
        let balance = current.parse::<i64>().unwrap_or(0).max(0) + delta;
        tx.execute(
            "UPDATE meta SET value=?1 WHERE key='points'",
            params![balance.to_string()],
        )?;
        tx.execute(
            "INSERT INTO points_ledger(delta,reason,balance_after,created_at)
             VALUES (?1,?2,?3,?4)",
            params![delta, reason, balance, now_secs()],
        )?;
        tx.commit()?;
        Ok(balance)
    }

    pub fn grant_daily_start(&self) -> Result<i64> {
        let day = now_secs() / 86400;
        let last: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key='last_daily_bonus'", [], |row| {
                row.get(0)
            })
            .optional()?;
        if last.as_deref() == Some(&day.to_string()) {
            return Ok(self.balance());
        }
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES ('last_daily_bonus', ?1)",
            params![day.to_string()],
        )?;
        tx.execute(
            "UPDATE meta SET value=CAST(CAST(value AS INTEGER)+3 AS TEXT) WHERE key='points'",
            [],
        )?;
        let balance: String = tx.query_row("SELECT value FROM meta WHERE key='points'", [], |row| {
            row.get(0)
        })?;
        tx.execute(
            "INSERT INTO points_ledger(delta,reason,balance_after,created_at)
             VALUES (3,'每日首次启动',?1,?2)",
            params![balance.parse::<i64>().unwrap_or(0), now_secs()],
        )?;
        tx.commit()?;
        Ok(self.balance())
    }

    pub fn list_outfits(&self, pet_type: &str) -> Vec<Outfit> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT o.id,o.name,o.category,o.target_pet,o.price,o.layer,o.body_part,
                        CASE WHEN i.outfit_id IS NULL THEN 0 ELSE 1 END,
                        COALESCE(i.equipped,0)
                 FROM outfits o LEFT JOIN owned_items i ON i.outfit_id=o.id
                 WHERE o.target_pet=?1 OR o.target_pet='all'
                 ORDER BY o.price,o.id",
            )
            .unwrap();
        statement
            .query_map(params![pet_type], |row| {
                Ok(Outfit {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    category: OutfitCategory::parse(&row.get::<_, String>(2)?)
                        .unwrap_or(OutfitCategory::Outfit),
                    target_pet: row.get(3)?,
                    price: row.get(4)?,
                    layer: row.get(5)?,
                    body_part: row.get(6)?,
                    owned: row.get::<_, i32>(7)? != 0,
                    equipped: row.get::<_, i32>(8)? != 0,
                })
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect()
    }

    pub fn buy_outfit(&self, id: &str) -> Result<bool> {
        let price: i64 = self.conn.query_row(
            "SELECT price FROM outfits WHERE id=?1",
            params![id],
            |row| row.get(0),
        )?;
        if self.balance() < price {
            return Ok(false);
        }
        let tx = self.conn.unchecked_transaction()?;
        let owned: i32 = tx
            .query_row(
                "SELECT COUNT(*) FROM owned_items WHERE outfit_id=?1",
                params![id],
                |row| row.get(0),
            )
            .unwrap_or(0);
        if owned > 0 {
            return Ok(true);
        }
        let balance = self.balance() - price;
        tx.execute(
            "UPDATE meta SET value=?1 WHERE key='points'",
            params![balance.to_string()],
        )?;
        tx.execute(
            "INSERT INTO points_ledger(delta,reason,balance_after,created_at)
             VALUES (?1,?2,?3,?4)",
            params![-price, format!("购买装扮 {id}"), balance, now_secs()],
        )?;
        tx.execute(
            "INSERT INTO owned_items(outfit_id,acquired_at,equipped) VALUES (?1,?2,0)",
            params![id, now_secs()],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn set_equipped(&self, id: &str, equip: bool) -> Result<()> {
        if equip {
            self.conn.execute(
                "UPDATE owned_items SET equipped=0 WHERE equipped=1",
                [],
            )?;
        }
        self.conn.execute(
            "UPDATE owned_items SET equipped=?1 WHERE outfit_id=?2",
            params![if equip { 1 } else { 0 }, id],
        )?;
        Ok(())
    }

    pub fn equipped(&self) -> Vec<String> {
        self.conn
            .prepare("SELECT outfit_id FROM owned_items WHERE equipped=1")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| row.get::<_, String>(0))
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default()
    }

    pub fn add_todo(&self, title: &str, due_at: i64, source: &str, confirmed: bool) -> Result<String> {
        let id = unique_id("todo");
        self.conn.execute(
            "INSERT INTO todos(id,title,due_at,source,confirmed_at,done,created_at)
             VALUES (?1,?2,?3,?4,?5,0,?6)",
            params![
                id.clone(),
                title.trim(),
                due_at,
                source,
                if confirmed { Some(now_secs()) } else { None::<i64> },
                now_secs()
            ],
        )?;
        Ok(id)
    }

    pub fn list_todos(&self) -> Vec<Todo> {
        let mut statement = self
            .conn
            .prepare("SELECT id,title,due_at,source,confirmed_at,done FROM todos ORDER BY due_at")
            .unwrap();
        statement
            .query_map([], |row| {
                Ok(Todo {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    due_at: row.get(2)?,
                    source: row.get(3)?,
                    confirmed_at: row.get(4)?,
                    done: row.get::<_, i32>(5)? != 0,
                })
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect()
    }

    pub fn due_todos(&self) -> Vec<Todo> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id,title,due_at,source,confirmed_at,done FROM todos
                 WHERE done=0 AND due_at<=?1 ORDER BY due_at",
            )
            .unwrap();
        statement
            .query_map(params![now_secs()], |row| {
                Ok(Todo {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    due_at: row.get(2)?,
                    source: row.get(3)?,
                    confirmed_at: row.get(4)?,
                    done: row.get::<_, i32>(5)? != 0,
                })
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect()
    }

    pub fn complete_todo(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE todos SET done=1 WHERE id=?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn delete_todo(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM todos WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn create_session(&self, title: &str, persona_id: &str) -> Result<String> {
        let id = unique_id("chat");
        self.conn.execute(
            "INSERT INTO chat_sessions(id,persona_id,title,created_at,updated_at)
             VALUES (?1,?2,?3,?4,?4)",
            params![id, persona_id, title, now_secs()],
        )?;
        Ok(id)
    }

    #[allow(dead_code)]
    pub fn list_sessions(&self) -> Vec<(String, String)> {
        self.conn
            .prepare("SELECT id,title FROM chat_sessions ORDER BY updated_at DESC")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default()
    }

    pub fn append_message(&self, session_id: &str, role: &str, content: &str) -> Result<i64> {
        let tokens = (content.chars().count() / 4).max(1) as i64;
        self.conn.execute(
            "INSERT INTO chat_messages(session_id,role,content,token_count,created_at)
             VALUES (?1,?2,?3,?4,?5)",
            params![session_id, role, content, tokens, now_secs()],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute(
            "UPDATE chat_sessions SET updated_at=?1 WHERE id=?2",
            params![now_secs(), session_id],
        )?;
        self.conn.execute(
            "INSERT OR REPLACE INTO memory_context(session_id,summary,last_message_id,updated_at)
             VALUES (?1,'',?2,?3)",
            params![session_id, id, now_secs()],
        )?;
        Ok(id)
    }

    pub fn recent_messages(&self, session_id: &str, limit: usize) -> Vec<ChatMessage> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id,role,content,token_count FROM (
                     SELECT id,role,content,token_count FROM chat_messages WHERE session_id=?1
                     ORDER BY id DESC LIMIT ?2
                 ) ORDER BY id ASC",
            )
            .unwrap();
        statement
            .query_map(params![session_id, limit as i64], |row| {
                Ok(ChatMessage {
                    id: row.get(0)?,
                    role: row.get(1)?,
                    content: row.get(2)?,
                    token_count: row.get(3)?,
                })
            })
            .unwrap()
            .filter_map(Result::ok)
            .collect()
    }

    /// 构造发送给模型的上下文：最近 `rounds` 轮（1 轮 = 1 条 user 消息 + 其后的回复），
    /// 并按 `max_tokens` 从新到旧裁剪；最新一条消息始终保留，避免当前提问被丢掉。
    pub fn context_messages(&self, session_id: &str, rounds: usize, max_tokens: i64) -> Vec<ChatMessage> {
        if rounds == 0 {
            return Vec::new();
        }
        // 多取一些候选：system 消息不计入轮数，避免窗口过窄。
        let window = (rounds * 4 + 8) as i64;
        let candidates: Vec<ChatMessage> = self
            .conn
            .prepare(
                "SELECT id,role,content,token_count FROM (
                     SELECT id,role,content,token_count FROM chat_messages WHERE session_id=?1
                     ORDER BY id DESC LIMIT ?2
                 ) ORDER BY id ASC",
            )
            .and_then(|mut statement| {
                statement
                    .query_map(params![session_id, window], |row| {
                        Ok(ChatMessage {
                            id: row.get(0)?,
                            role: row.get(1)?,
                            content: row.get(2)?,
                            token_count: row.get(3)?,
                        })
                    })
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .unwrap_or_default();

        // 从新到旧回溯：每遇到一条 user 消息就收束一轮；收满 rounds 轮后，
        // 更早的消息无论角色都属于被丢弃的旧轮次，立即停止。
        let mut picked: Vec<ChatMessage> = Vec::new();
        let mut user_rounds = 0usize;
        let mut tokens = 0i64;
        for message in candidates.into_iter().rev() {
            if user_rounds >= rounds {
                break;
            }
            if !picked.is_empty() && tokens + message.token_count > max_tokens {
                break;
            }
            tokens += message.token_count;
            if message.role == "user" {
                user_rounds += 1;
            }
            picked.push(message);
        }
        picked.reverse();
        picked
    }

    pub fn clear_context(&self, session_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM chat_messages WHERE session_id=?1",
            params![session_id],
        )?;
        self.conn.execute(
            "DELETE FROM memory_context WHERE session_id=?1",
            params![session_id],
        )?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn delete_session(&self, id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM chat_messages WHERE session_id=?1", params![id])?;
        tx.execute("DELETE FROM memory_context WHERE session_id=?1", params![id])?;
        tx.execute("DELETE FROM chat_sessions WHERE id=?1", params![id])?;
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn memory_store() -> Store {
        Store::memory_store()
    }

    fn temp_db(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("dpa-store-{tag}-{nanos}-{unique}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("pet.db")
    }

    #[test]
    fn points_start_at_zero_and_accumulate() {
        let store = memory_store();
        assert_eq!(store.balance(), 0);
        assert_eq!(store.add_points(5, "测试").unwrap(), 5);
        assert_eq!(store.add_points(-2, "测试扣减").unwrap(), 3);
        assert_eq!(store.balance(), 3);
    }

    #[test]
    fn buying_outfit_deducts_points_once() {
        let store = memory_store();
        store.add_points(10, "测试").unwrap();
        assert_eq!(store.buy_outfit("cat-hat").unwrap(), true);
        assert_eq!(store.balance(), 5);
        assert_eq!(store.buy_outfit("cat-hat").unwrap(), true);
        assert_eq!(store.balance(), 5);
        let outfits = store.list_outfits("cat");
        assert!(outfits.iter().any(|o| o.id == "cat-hat" && o.owned));
    }

    #[test]
    fn equipping_is_exclusive() {
        let store = memory_store();
        store.add_points(30, "测试").unwrap();
        store.buy_outfit("cat-hat").unwrap();
        store.buy_outfit("cat-scarf").unwrap();
        store.set_equipped("cat-hat", true).unwrap();
        store.set_equipped("cat-scarf", true).unwrap();
        assert_eq!(store.equipped(), vec!["cat-scarf".to_string()]);
    }

    #[test]
    fn chat_context_keeps_recent_rounds_only() {
        let store = memory_store();
        let session = store.create_session("测试会话", "auto").unwrap();
        for i in 0..8 {
            store
                .append_message(&session, "user", &format!("消息 {i}"))
                .unwrap();
        }
        let recent = store.recent_messages(&session, 4);
        assert_eq!(recent.len(), 4);
        assert_eq!(recent[0].content, "消息 4");
        store.clear_context(&session).unwrap();
        assert!(store.recent_messages(&session, 4).is_empty());
    }

    #[test]
    fn due_todo_can_be_completed() {
        let store = memory_store();
        let id = store.add_todo("喝水", now_secs() - 1, "manual", true).unwrap();
        assert_eq!(store.due_todos().len(), 1);
        store.complete_todo(&id).unwrap();
        assert!(store.due_todos().is_empty());
    }

    #[test]
    fn messages_carry_token_counts() {
        let store = memory_store();
        let session = store.create_session("测试会话", "auto").unwrap();
        store
            .append_message(&session, "user", "这是一段用于估算 token 的中文内容")
            .unwrap();
        let messages = store.recent_messages(&session, 4);
        assert_eq!(messages.len(), 1);
        assert!(messages[0].token_count > 0);
    }

    #[test]
    fn context_is_limited_by_rounds_and_tokens() {
        let store = memory_store();
        let session = store.create_session("测试会话", "auto").unwrap();
        for i in 0..5 {
            store
                .append_message(&session, "user", &format!("提问 {i}"))
                .unwrap();
            store
                .append_message(&session, "assistant", &format!("回答 {i}"))
                .unwrap();
        }
        // 只保留最近 2 轮 = 4 条消息
        let by_rounds = store.context_messages(&session, 2, 100_000);
        assert_eq!(by_rounds.len(), 4);
        assert_eq!(by_rounds[0].content, "提问 3");
        assert_eq!(by_rounds[3].content, "回答 4");

        // token 上限很紧时只保留最新消息，且当前提问不会被丢掉
        let by_tokens = store.context_messages(&session, 12, 1);
        assert_eq!(by_tokens.len(), 1);
        assert_eq!(by_tokens[0].content, "回答 4");

        assert!(store.context_messages(&session, 0, 100_000).is_empty());
    }

    #[test]
    fn legacy_outfit_category_is_normalised() {
        let db = temp_db("category");
        {
            let store = Store::open_path(db.clone()).unwrap();
            store
                .conn
                .execute(
                    "INSERT INTO outfits(id,name,category,target_pet,price,layer,body_part)
                     VALUES ('legacy','旧装扮','帽子','cat',1,1,'head')",
                    [],
                )
                .unwrap();
        }
        let reopened = Store::open_path(db.clone()).unwrap();
        let outfits = reopened.list_outfits("cat");
        let legacy = outfits.iter().find(|o| o.id == "legacy").unwrap();
        assert_eq!(legacy.category, OutfitCategory::Outfit);
        assert!(outfits
            .iter()
            .all(|o| matches!(o.category, OutfitCategory::Outfit)));
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[test]
    fn daily_backup_runs_once_per_day() {
        let db = temp_db("backup");
        let store = Store::open_path(db.clone()).unwrap();
        store.add_points(7, "测试").unwrap();

        let first = store.ensure_daily_backup().expect("首次启动应生成备份");
        assert!(first.exists());
        assert!(backup::integrity_ok(&first));
        assert!(
            store.ensure_daily_backup().is_none(),
            "同一天再次启动不应重复备份"
        );

        let dir = backup::backup_dir_for(&db);
        assert_eq!(backup::list_backups(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    #[test]
    fn memory_store_is_not_persistent() {
        let store = memory_store();
        assert!(!store.is_persistent());
        assert!(store.ensure_daily_backup().is_none());
    }
}
