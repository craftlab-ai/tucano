//! Agendador local de tarefas recorrentes (cron de 5 campos) em Rust puro.
//!
//! Suporta expressões padrão `min hora dia mês dia_semana` com `*`, `*/n`,
//! intervalos `a-b`, passos `a-b/n` e listas `a,b,c`, além de persistência JSON
//! retrocompatível em `state.json`.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDateTime, Timelike};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledTask {
    pub id: usize,
    pub name: String,
    pub project_id: usize,
    pub prompt: String,
    pub cron_expr: String,
    pub mode: String,
    pub enabled: bool,
    pub last_run: Option<String>,
    pub last_status: Option<String>,
    pub last_conversation_id: Option<usize>,
    /// Chave `"YYYY-MM-DD HH:MM"` do último disparo para impedir execuções duplicadas no mesmo minuto.
    pub last_triggered_minute: Option<String>,
}

pub const CRON_PRESETS: &[(&str, &str)] = &[
    ("A cada 15 min", "*/15 * * * *"),
    ("A cada hora", "0 * * * *"),
    ("Diário 09:00", "0 9 * * *"),
    ("Seg-Sex 09:00", "0 9 * * 1-5"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct CronSchedule {
    minutes: [bool; 60],
    hours: [bool; 24],
    days: [bool; 32],
    months: [bool; 13],
    weekdays: [bool; 7],
    dom_restricted: bool,
    dow_restricted: bool,
}

fn parse_field(field: &str, min: u32, max: u32, normalize_sunday: bool) -> Result<Vec<u32>, String> {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return Err("Campo cron vazio.".into());
    }
    let mut values = Vec::new();
    for part in trimmed.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(format!("Lista cron inválida em '{}'.", field));
        }
        let (range_part, step, has_step) = if let Some((lhs, rhs)) = part.split_once('/') {
            let s: u32 = rhs
                .trim()
                .parse()
                .map_err(|_| format!("Passo cron inválido '{}'.", rhs))?;
            if s == 0 {
                return Err("Passo cron não pode ser zero.".into());
            }
            (lhs.trim(), s, true)
        } else {
            (part, 1, false)
        };

        let max_allowed = if normalize_sunday { 7 } else { max };
        let (start, end) = if range_part == "*" {
            (min, max)
        } else if let Some((a, b)) = range_part.split_once('-') {
            let a_v: u32 = a
                .trim()
                .parse()
                .map_err(|_| format!("Valor inicial inválido '{}'.", a))?;
            let b_v: u32 = b
                .trim()
                .parse()
                .map_err(|_| format!("Valor final inválido '{}'.", b))?;
            if a_v > b_v {
                return Err(format!("Intervalo invertido '{}'.", range_part));
            }
            (a_v, b_v)
        } else {
            let single: u32 = range_part
                .parse()
                .map_err(|_| format!("Valor cron inválido '{}'.", range_part))?;
            if has_step {
                if single > max_allowed {
                    return Err(format!(
                        "Valor '{}' fora do intervalo permitido ({}-{}).",
                        range_part, min, max_allowed
                    ));
                }
                let step_end = if normalize_sunday && single == 7 {
                    7
                } else {
                    max
                };
                (single, step_end)
            } else {
                (single, single)
            }
        };

        if start < min || end > max_allowed || start > max_allowed {
            return Err(format!(
                "Valor '{}' fora do intervalo permitido ({}-{}).",
                range_part, min, max_allowed
            ));
        }

        let mut v = start;
        while v <= end {
            let normalized = if normalize_sunday && v == 7 { 0 } else { v };
            values.push(normalized);
            match v.checked_add(step) {
                Some(next) => v = next,
                None => break,
            }
        }
    }
    if values.is_empty() {
        return Err(format!("Nenhum valor válido em '{}'.", field));
    }
    Ok(values)
}

fn parse_cron(expr: &str) -> Result<CronSchedule, String> {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return Err("Expressão cron deve ter exatamente 5 campos: min hora dia mês dia_semana.".into());
    }
    let mut sched = CronSchedule {
        minutes: [false; 60],
        hours: [false; 24],
        days: [false; 32],
        months: [false; 13],
        weekdays: [false; 7],
        dom_restricted: parts[2].trim() != "*",
        dow_restricted: parts[4].trim() != "*",
    };

    for m in parse_field(parts[0], 0, 59, false)? {
        sched.minutes[m as usize] = true;
    }
    for h in parse_field(parts[1], 0, 23, false)? {
        sched.hours[h as usize] = true;
    }
    for d in parse_field(parts[2], 1, 31, false)? {
        sched.days[d as usize] = true;
    }
    for mo in parse_field(parts[3], 1, 12, false)? {
        sched.months[mo as usize] = true;
    }
    for w in parse_field(parts[4], 0, 6, true)? {
        sched.weekdays[w as usize] = true;
    }
    Ok(sched)
}

impl CronSchedule {
    fn matches_day(&self, day: usize, dow: usize) -> bool {
        let dom_ok = self.days[day];
        let dow_ok = self.weekdays[dow];
        if self.dom_restricted && self.dow_restricted {
            dom_ok || dow_ok
        } else {
            dom_ok && dow_ok
        }
    }

    fn matches_naive(&self, dt: NaiveDateTime) -> bool {
        let min = dt.minute() as usize;
        let hour = dt.hour() as usize;
        let day = dt.day() as usize;
        let month = dt.month() as usize;
        let dow = dt.weekday().num_days_from_sunday() as usize;
        self.minutes[min]
            && self.hours[hour]
            && self.months[month]
            && self.matches_day(day, dow)
    }
}

pub fn validate_cron(expr: &str) -> Result<(), String> {
    parse_cron(expr).map(|_| ())
}

pub fn validate_task(task: &ScheduledTask) -> Result<(), String> {
    if task.name.trim().is_empty() {
        return Err("Informe um nome para a automação.".into());
    }
    if task.prompt.trim().is_empty() {
        return Err("Informe o prompt que será executado pela automação.".into());
    }
    validate_cron(&task.cron_expr)
}

pub fn minute_key(dt: DateTime<Local>) -> String {
    dt.format("%Y-%m-%d %H:%M").to_string()
}

pub fn matches_datetime(expr: &str, dt: DateTime<Local>) -> bool {
    parse_cron(expr)
        .map(|s| s.matches_naive(dt.naive_local()))
        .unwrap_or(false)
}

pub fn is_due(task: &ScheduledTask, now: DateTime<Local>) -> bool {
    if !task.enabled || task.prompt.trim().is_empty() {
        return false;
    }
    let key = minute_key(now);
    if task.last_triggered_minute.as_deref() == Some(key.as_str()) {
        return false;
    }
    matches_datetime(&task.cron_expr, now)
}

/// Calcula a próxima execução estritamente após `from`, pesquisando até 4 anos (4 * 366 dias).
pub fn next_run_label(expr: &str, from: DateTime<Local>) -> String {
    match next_run_naive(expr, from.naive_local()) {
        Ok(dt) => dt.format("%d/%m %H:%M").to_string(),
        Err(_) => "Cron inválido".into(),
    }
}

pub fn next_run_naive(expr: &str, from: NaiveDateTime) -> Result<NaiveDateTime, String> {
    let sched = parse_cron(expr)?;
    let mut cursor = from
        .with_second(0)
        .and_then(|d| d.with_nanosecond(0))
        .unwrap_or(from)
        + Duration::minutes(1);

    let limit = cursor + Duration::days(4 * 366);
    while cursor <= limit {
        if !sched.months[cursor.month() as usize] {
            let (ny, nm) = if cursor.month() == 12 {
                (cursor.year() + 1, 1)
            } else {
                (cursor.year(), cursor.month() + 1)
            };
            if let Some(next_date) = chrono::NaiveDate::from_ymd_opt(ny, nm, 1) {
                cursor = next_date.and_hms_opt(0, 0, 0).unwrap_or(cursor + Duration::days(1));
                continue;
            }
        }
        let dow = cursor.weekday().num_days_from_sunday() as usize;
        if !sched.matches_day(cursor.day() as usize, dow) {
            cursor = (cursor + Duration::days(1))
                .date()
                .and_hms_opt(0, 0, 0)
                .unwrap_or(cursor + Duration::days(1));
            continue;
        }
        if !sched.hours[cursor.hour() as usize] {
            cursor = (cursor + Duration::hours(1))
                .with_minute(0)
                .unwrap_or(cursor + Duration::hours(1));
            continue;
        }
        if sched.matches_naive(cursor) {
            return Ok(cursor);
        }
        cursor += Duration::minutes(1);
    }
    Err("Nenhuma execução encontrada nos próximos 4 anos.".into())
}

pub fn task_to_storage_json(task: &ScheduledTask) -> Value {
    json!({
        "id": task.id,
        "name": task.name,
        "project_id": task.project_id,
        "prompt": task.prompt,
        "cron_expr": task.cron_expr,
        "mode": task.mode,
        "enabled": task.enabled,
        "last_run": task.last_run,
        "last_status": task.last_status,
        "last_conversation_id": task.last_conversation_id,
        "last_triggered_minute": task.last_triggered_minute,
    })
}

pub fn task_from_storage_json(item: &Value, idx: usize) -> Result<ScheduledTask, String> {
    let obj = item
        .as_object()
        .ok_or_else(|| format!("Automação agendada {} deve ser um objeto.", idx))?;
    let id = obj
        .get("id")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(idx + 1);
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Automação")
        .to_string();
    let project_id = obj
        .get("project_id")
        .and_then(Value::as_u64)
        .map(|v| v as usize)
        .unwrap_or(0);
    let prompt = obj
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let cron_expr = obj
        .get("cron_expr")
        .and_then(Value::as_str)
        .unwrap_or("0 9 * * *")
        .to_string();
    let mode = obj
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("auto")
        .to_string();
    let enabled = obj
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let last_run = obj.get("last_run").and_then(Value::as_str).map(String::from);
    let last_status = obj
        .get("last_status")
        .and_then(Value::as_str)
        .map(String::from);
    let last_conversation_id = obj
        .get("last_conversation_id")
        .and_then(Value::as_u64)
        .map(|v| v as usize);
    let last_triggered_minute = obj
        .get("last_triggered_minute")
        .and_then(Value::as_str)
        .map(String::from);

    Ok(ScheduledTask {
        id,
        name,
        project_id,
        prompt,
        cron_expr,
        mode,
        enabled,
        last_run,
        last_status,
        last_conversation_id,
        last_triggered_minute,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn validates_cron_expressions_and_rejects_invalid() {
        assert!(validate_cron("*/15 * * * *").is_ok());
        assert!(validate_cron("0 9 * * 1-5").is_ok());
        assert!(validate_cron("30 14 1,15 * 0,7").is_ok());

        assert!(validate_cron("* * *").is_err());
        assert!(validate_cron("60 * * * *").is_err());
        assert!(validate_cron("*/0 * * * *").is_err());
        assert!(validate_cron("0 10-5 * * *").is_err());
    }

    #[test]
    fn calculates_next_run_across_weekdays() {
        // 2026-12-26 é sábado -> próxima execução de "0 9 * * 1-5" deve ser segunda 2026-12-28 09:00.
        let sat = NaiveDate::from_ymd_opt(2026, 12, 26)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let next = next_run_naive("0 9 * * 1-5", sat).expect("next run");
        assert_eq!(
            next,
            NaiveDate::from_ymd_opt(2026, 12, 28)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap()
        );
    }

    #[test]
    fn prevents_duplicate_trigger_in_same_minute() {
        let now = Local::now();
        let mut task = ScheduledTask {
            id: 1,
            name: "Resumo".into(),
            project_id: 1,
            prompt: "Verifique o git status".into(),
            cron_expr: "* * * * *".into(),
            mode: "auto".into(),
            enabled: true,
            last_run: None,
            last_status: None,
            last_conversation_id: None,
            last_triggered_minute: None,
        };
        assert!(is_due(&task, now));
        task.last_triggered_minute = Some(minute_key(now));
        assert!(!is_due(&task, now));
    }

    #[test]
    fn supports_offset_step_dom_dow_or_and_leap_day() {
        // 5/15 -> 5, 20, 35, 50
        let start = NaiveDate::from_ymd_opt(2026, 12, 26)
            .unwrap()
            .and_hms_opt(10, 6, 0)
            .unwrap();
        assert_eq!(
            next_run_naive("5/15 * * * *", start).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 26)
                .unwrap()
                .and_hms_opt(10, 20, 0)
                .unwrap()
        );
        assert!(validate_cron("60/15 * * * *").is_err());

        // POSIX/Vixie OR semantics when BOTH DOM and DOW are restricted:
        // "0 9 13 * 5" matches Friday 2026-12-25 even though DOM is 25, not 13.
        let thu = NaiveDate::from_ymd_opt(2026, 12, 24)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        assert_eq!(
            next_run_naive("0 9 13 * 5", thu).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 25)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap()
        );
        // And also matches the 13th when it is not Friday (2027-01-13 is Wednesday).
        let jan12 = NaiveDate::from_ymd_opt(2027, 1, 12)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        assert_eq!(
            next_run_naive("0 9 13 * 5", jan12).unwrap(),
            NaiveDate::from_ymd_opt(2027, 1, 13)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap()
        );

        // Leap day across >1 year horizon: after 2026-12-26 -> 2028-02-29 00:00.
        let next_leap = next_run_naive("0 0 29 2 *", start).expect("next leap day");
        assert_eq!(
            next_leap,
            NaiveDate::from_ymd_opt(2028, 2, 29)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
        );
    }

    #[test]
    fn storage_roundtrip_preserves_fields() {
        let task = ScheduledTask {
            id: 7,
            name: "Auditoria".into(),
            project_id: 3,
            prompt: "Rode testes".into(),
            cron_expr: "0 9 * * 1-5".into(),
            mode: "plan".into(),
            enabled: false,
            last_run: Some("28/12 09:00".into()),
            last_status: Some("Disparado".into()),
            last_conversation_id: Some(42),
            last_triggered_minute: Some("2026-12-28 09:00".into()),
        };
        let j = task_to_storage_json(&task);
        let parsed = task_from_storage_json(&j, 0).expect("parse task");
        assert_eq!(parsed, task);
    }
}
