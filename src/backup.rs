//! 本地数据库备份与恢复（对应评审 P1-6 / `TODO.md` B1）。
//!
//! 约定：
//! - SQLite 以 WAL 模式运行，启动时执行 `PRAGMA integrity_check`；
//! - 每日首次启动把 `pet.db` 备份到同目录 `backup/`，保留最近 [`KEEP_BACKUPS`] 份；
//! - 损坏时按「最近可用备份 → 默认值」顺序恢复，损坏文件另存为 `pet.db.corrupt-*` 以便排查。
//!
//! 本模块只做文件层面的策略，不持有业务连接；备份快照由 `storage::Store` 通过
//! SQLite 在线备份 API 生成，保证 WAL 模式下的一致性。

use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};

/// 保留的备份份数。
pub const KEEP_BACKUPS: usize = 7;

const FILE_PREFIX: &str = "pet-";
const FILE_SUFFIX: &str = ".db";

/// 数据库文件对应的备份目录：`<数据库所在目录>/backup`。
pub fn backup_dir_for(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("backup")
}

/// UTC 日期串 `YYYYMMDD`，用于判断「今天是否已备份」。
pub fn day_stamp(secs: i64) -> String {
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    format!("{year:04}{month:02}{day:02}")
}

/// UTC 时间串 `YYYYMMDD-HHMMSS`，用于备份文件名与损坏文件后缀。
pub fn timestamp(secs: i64) -> String {
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let rest = secs.rem_euclid(86_400);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// Howard Hinnant 的 `civil_from_days`：把「自 1970-01-01 起的天数」换算成公历年月日。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// 数据库文件是否通过完整性检查。文件不存在、打不开或检查结果不是 `ok` 都视为不可用。
pub fn integrity_ok(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    // 不带 CREATE 打开：允许 SQLite 读取/重建 WAL 伴随文件，避免把「只是没有 -shm」误判为损坏。
    let Ok(conn) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE) else {
        return false;
    };
    conn.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
        .map(|value| value.eq_ignore_ascii_case("ok"))
        .unwrap_or(false)
}

/// 备份目录下的备份文件，按文件名（内含时间戳）从新到旧排序。
pub fn list_backups(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut backups: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(FILE_PREFIX) && name.ends_with(FILE_SUFFIX))
        })
        .collect();
    backups.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    backups
}

/// 指定日期（`YYYYMMDD`）是否已有备份。
pub fn has_backup_for_day(dir: &Path, day: &str) -> bool {
    let wanted = format!("{FILE_PREFIX}{day}");
    list_backups(dir).iter().any(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(&wanted))
    })
}

/// 只保留最新的 `keep` 份备份，返回删除的份数。
pub fn prune(dir: &Path, keep: usize) -> usize {
    let backups = list_backups(dir);
    let mut removed = 0;
    for path in backups.iter().skip(keep) {
        if fs::remove_file(path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 把数据库文件改名为 `pet.db.corrupt-<时间戳>`，并清掉它的 WAL 伴随文件。
/// 返回损坏文件的存档路径；文件不存在或改名失败时返回 `None`。
pub fn quarantine(db_path: &Path, now_secs: i64) -> Option<PathBuf> {
    if !db_path.exists() {
        return None;
    }
    let mut name = db_path.file_name()?.to_os_string();
    name.push(format!(".corrupt-{}", timestamp(now_secs)));
    let target = db_path.with_file_name(name);
    remove_sidecars(db_path);
    fs::rename(db_path, &target).ok().map(|_| target)
}

/// 按「从新到旧」顺序找到第一份通过完整性检查的备份并覆盖回数据库文件。
/// 返回所用备份的路径；没有可用备份时返回 `None`。
pub fn restore_newest_valid(db_path: &Path, dir: &Path) -> Option<PathBuf> {
    for backup in list_backups(dir) {
        if !integrity_ok(&backup) {
            continue;
        }
        remove_sidecars(db_path);
        let _ = fs::remove_file(db_path);
        if fs::copy(&backup, db_path).is_ok() {
            return Some(backup);
        }
    }
    None
}

/// 启动时的恢复结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovery {
    /// 恢复所用的备份；`None` 表示没有可用备份，数据库将按默认值重建。
    pub restored_from: Option<PathBuf>,
    /// 被隔离保存的损坏文件。
    pub quarantined: Option<PathBuf>,
}

/// 数据库文件存在且损坏时执行恢复；健康或尚未创建时返回 `None`。
pub fn recover_if_corrupt(db_path: &Path, dir: &Path, now_secs: i64) -> Option<Recovery> {
    if !db_path.exists() || integrity_ok(db_path) {
        return None;
    }
    let quarantined = quarantine(db_path, now_secs);
    let restored_from = restore_newest_valid(db_path, dir);
    Some(Recovery {
        restored_from,
        quarantined,
    })
}

/// 删除数据库的 `-wal` / `-shm` 伴随文件，避免旧 WAL 覆盖恢复后的数据。
pub fn remove_sidecars(db_path: &Path) {
    for suffix in ["-wal", "-shm"] {
        let mut name = db_path.as_os_str().to_os_string();
        name.push(suffix);
        let _ = fs::remove_file(PathBuf::from(name));
    }
}

/// 把一份刚生成的备份收敛成「单文件、无 WAL」形态：checkpoint 后切回回滚日志模式，
/// 再删掉伴随文件。这样恢复时只需要复制一个 `.db`。
pub fn seal_backup(path: &Path) -> bool {
    let Ok(conn) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE) else {
        return false;
    };
    let _ = conn.execute_batch(
        "PRAGMA wal_checkpoint(TRUNCATE);
         PRAGMA journal_mode=DELETE;",
    );
    drop(conn);
    remove_sidecars(path);
    integrity_ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let unique = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("dpa-backup-{tag}-{nanos}-{unique}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_db(path: &Path, marker: &str) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch("CREATE TABLE IF NOT EXISTS notes (body TEXT NOT NULL);")
            .unwrap();
        conn.execute("INSERT INTO notes(body) VALUES (?1)", [marker])
            .unwrap();
    }

    fn read_marker(path: &Path) -> Option<String> {
        let conn = Connection::open(path).ok()?;
        conn.query_row("SELECT body FROM notes ORDER BY rowid DESC LIMIT 1", [], |row| {
            row.get::<_, String>(0)
        })
        .ok()
    }

    #[test]
    fn timestamps_use_utc() {
        assert_eq!(timestamp(0), "19700101-000000");
        assert_eq!(day_stamp(0), "19700101");
        assert_eq!(timestamp(1_700_000_000), "20231114-221320");
        assert_eq!(day_stamp(1_700_000_000), "20231114");
        assert_eq!(timestamp(86_399), "19700101-235959");
    }

    #[test]
    fn integrity_check_flags_garbage_and_accepts_real_db() {
        let dir = temp_dir("integrity");
        let db = dir.join("pet.db");
        assert!(!integrity_ok(&db), "缺失文件应视为不可用");
        make_db(&db, "ok");
        assert!(integrity_ok(&db));
        fs::write(&db, b"this is not a sqlite database at all").unwrap();
        assert!(!integrity_ok(&db));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_keeps_newest_seven() {
        let dir = temp_dir("prune");
        for day in 1..=9 {
            fs::write(dir.join(format!("pet-2026010{day}-010000.db")), b"x").unwrap();
        }
        fs::write(dir.join("pet.db.corrupt-20260101-000000"), b"x").unwrap();
        let backups = list_backups(&dir);
        assert_eq!(backups.len(), 9, "非备份文件不应被计入");
        assert!(backups[0].ends_with("pet-20260109-010000.db"));
        assert_eq!(prune(&dir, KEEP_BACKUPS), 2);
        let kept = list_backups(&dir);
        assert_eq!(kept.len(), KEEP_BACKUPS);
        assert!(kept.iter().all(|path| !path.ends_with("pet-20260101-010000.db")));
        assert!(kept.iter().all(|path| !path.ends_with("pet-20260102-010000.db")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn has_backup_for_day_matches_prefix() {
        let dir = temp_dir("day");
        fs::write(dir.join("pet-20260105-090000.db"), b"x").unwrap();
        assert!(has_backup_for_day(&dir, "20260105"));
        assert!(!has_backup_for_day(&dir, "20260106"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_skips_corrupt_backups() {
        let dir = temp_dir("restore");
        let backups = dir.join("backup");
        fs::create_dir_all(&backups).unwrap();
        let db = dir.join("pet.db");

        make_db(&db, "旧备份");
        let old = backups.join("pet-20260101-010000.db");
        fs::copy(&db, &old).unwrap();
        assert!(seal_backup(&old));

        make_db(&db, "新备份");
        let new = backups.join("pet-20260102-010000.db");
        fs::copy(&db, &new).unwrap();
        fs::write(&new, b"broken").unwrap();

        fs::write(&db, b"broken main db").unwrap();
        let used = restore_newest_valid(&db, &backups).expect("应回退到较旧但可用的备份");
        assert_eq!(used, old);
        assert_eq!(read_marker(&db).as_deref(), Some("旧备份"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recover_quarantines_corrupt_file_and_restores() {
        let dir = temp_dir("recover");
        let backups = dir.join("backup");
        fs::create_dir_all(&backups).unwrap();
        let db = dir.join("pet.db");

        make_db(&db, "可恢复");
        let backup = backups.join("pet-20260103-010000.db");
        fs::copy(&db, &backup).unwrap();
        assert!(seal_backup(&backup));

        fs::write(&db, b"broken").unwrap();
        fs::write(dir.join("pet.db-wal"), b"stale wal").unwrap();

        let recovery = recover_if_corrupt(&db, &backups, 1_700_000_000).expect("应触发恢复");
        assert_eq!(recovery.restored_from.as_deref(), Some(backup.as_path()));
        let quarantined = recovery.quarantined.expect("损坏文件应被存档");
        assert!(quarantined.exists());
        assert!(quarantined.ends_with("pet.db.corrupt-20231114-221320"));
        assert!(!dir.join("pet.db-wal").exists(), "旧 WAL 必须清除");
        assert_eq!(read_marker(&db).as_deref(), Some("可恢复"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recover_without_backup_leaves_no_database() {
        let dir = temp_dir("reset");
        let backups = dir.join("backup");
        let db = dir.join("pet.db");
        fs::write(&db, b"broken").unwrap();

        let recovery = recover_if_corrupt(&db, &backups, 0).expect("应触发恢复");
        assert!(recovery.restored_from.is_none());
        assert!(recovery.quarantined.is_some());
        assert!(!db.exists(), "无备份时由调用方按默认值重建");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn healthy_database_is_left_untouched() {
        let dir = temp_dir("healthy");
        let db = dir.join("pet.db");
        make_db(&db, "健康");
        assert!(recover_if_corrupt(&db, &dir.join("backup"), 0).is_none());
        assert_eq!(read_marker(&db).as_deref(), Some("健康"));
        let _ = fs::remove_dir_all(&dir);
    }
}
