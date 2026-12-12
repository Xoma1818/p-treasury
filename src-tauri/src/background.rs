//! Фоновая часть: планировщик напоминаний, системные уведомления и значок в трее.
//! Уведомления приходят, пока приложение запущено (в том числе свёрнуто в трей).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use budget_core::reminders::{self, Key, Occurrence, Paid};
use budget_core::{auto_import, budget_alerts, habits, money, settings, subscriptions, time};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_notification::NotificationExt;

use crate::AppState;

/// Как часто проверять напоминания.
const TICK: Duration = Duration::from_secs(20);
/// Больше стольких уведомлений сразу не показываем: вместо них одно общее.
const MAX_SEPARATE: usize = 3;

#[test]
fn rejected_reminders_remain_pending_and_private_messages_have_no_amounts() {
    let rows = [1, 2, 3];
    assert_eq!(
        deliver(&rows, |entry| *entry != 2, || unreachable!()),
        vec![1, 3]
    );
    let group = [1, 2, 3, 4];
    assert!(deliver(&group, |_| unreachable!(), || false).is_empty());
    assert_eq!(deliver(&group, |_| unreachable!(), || true), group);
    assert!(!message(true, "Платёж 100 ₽".into()).contains("100"));
    assert_eq!(message(false, "Платёж 100 ₽".into()), "Платёж 100 ₽");
}

/// Папку автоимпорта проверяем раз в столько тиков (≈ 5 минут).
const IMPORT_EVERY: u32 = 15;
static TICKS: AtomicU32 = AtomicU32::new(0);

pub(crate) const MAIN_TRAY_ID: &str = "main";

pub fn start_scheduler(app: AppHandle) {
    std::thread::spawn(move || loop {
        // Ошибка одного тика не должна отключать копирование до перезапуска.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tick(&app))).is_err() {
            eprintln!(
                "Не удалось завершить фоновую проверку. Повторим при следующем запуске таймера."
            );
        }
        std::thread::sleep(TICK);
    });
}

fn text(o: &Occurrence) -> String {
    match o.amount {
        Some(a) => format!(
            "{}: {} {}",
            o.title,
            money::format_amount(a, o.minor_units, true),
            o.currency_symbol
        ),
        None => o.title.clone(),
    }
}

fn tick(app: &AppHandle) {
    weekly(app);
    budget_limits(app);
    // Тяжёлые дела — со второго тика (≈ 20 с после запуска), когда окно уже
    // загрузило первый экран, и дальше раз в IMPORT_EVERY тиков.
    if TICKS.fetch_add(1, Ordering::Relaxed) % IMPORT_EVERY == 1 {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| scan_folder(app))).is_err() {
            eprintln!("Ошибка автоматического импорта. Проверьте выписку вручную.");
        }
        upcoming_payments(app);
        // Папка сохранности раз в день (первый раз — через 20 с после запуска).
        crate::vault::sync(&app.state::<AppState>(), true);
    }
    notices(app);
    let state = app.state::<AppState>();
    let count = {
        let guard = state.lock_db();
        let Ok(db) = guard.as_ref() else { return };
        let Ok(due) = reminders::due_unnotified(db.conn(), time::now_local()) else {
            return;
        };
        if due.is_empty() {
            return;
        }
        let masked = private(db.conn());
        let sent = deliver(
            &due,
            |o| show(app, message(masked, text(o)), (!masked).then_some(o)),
            || {
                show(
                    app,
                    message(
                        masked,
                        format!("Напоминаний: {}. {} и другие", due.len(), text(&due[0])),
                    ),
                    None,
                )
            },
        );
        let keys: Vec<_> = sent.iter().map(|o| o.key.clone()).collect();
        if reminders::mark_notified(db.conn(), &keys, &time::now_utc()).is_err() {
            return;
        }
        due.len()
    };
    let _ = app.emit("reminders-due", count);
}

fn private(conn: &budget_core::Connection) -> bool {
    settings::get(conn, "hide_amounts")
        .ok()
        .flatten()
        .as_deref()
        != Some("0")
}

fn message(masked: bool, body: String) -> String {
    if masked {
        "Откройте Kazna, чтобы посмотреть уведомление.".into()
    } else {
        body
    }
}

// Подтверждаем только принятые плагином уведомления. Отказавшие остаются
// в очереди до следующего тика, успешно отправленные не дублируем.
fn deliver<T: Clone>(
    items: &[T],
    one: impl Fn(&T) -> bool,
    summary: impl FnOnce() -> bool,
) -> Vec<T> {
    if items.len() <= MAX_SEPARATE {
        items.iter().filter(|o| one(o)).cloned().collect()
    } else if summary() {
        items.to_vec()
    } else {
        Vec::new()
    }
}

/// Набор кнопок уведомления о платеже.
const PAY_ACTIONS: &str = "pt-payment";

/// Уведомление; у своего напоминания — кнопки «Оплачено» и «Завтра».
fn show(app: &AppHandle, body: String, o: Option<&Occurrence>) -> bool {
    let mut b = app.notification().builder().title("Kazna").body(body);
    if let Some(o) = o.filter(|o| o.key.source == "reminder") {
        let generation = app
            .state::<AppState>()
            .budget_generation
            .load(Ordering::SeqCst);
        b = b
            .action_type_id(PAY_ACTIONS)
            .extra("key", &o.key)
            .extra("generation", generation);
    }
    // Без службы уведомлений (например, в тестах) просто ничего не показываем.
    b.show().is_ok()
}

/// Предупреждения заранее: «через 3 дня», «завтра», «не хватит денег».
fn notices(app: &AppHandle) {
    let state = app.state::<AppState>();
    let count = {
        let mut guard = state.lock_db();
        let Ok(db) = guard.as_mut() else { return };
        let Ok(list) = reminders::due_notices(db.conn(), time::now_local()) else {
            return;
        };
        if list.is_empty() {
            return;
        }
        let masked = private(db.conn());
        let sent = deliver(
            &list,
            |n| {
                show(
                    app,
                    message(masked, n.text.clone()),
                    (!masked).then_some(&n.occurrence),
                )
            },
            || {
                show(
                    app,
                    message(
                        masked,
                        format!("Скоро платежей: {}. {} и другие", list.len(), list[0].text),
                    ),
                    None,
                )
            },
        );
        if reminders::mark_notices(db.conn(), &sent, &time::now_utc()).is_err() {
            return;
        }
        list.len()
    };
    let _ = app.emit("reminders-due", count);
}

/// Кнопки в уведомлениях: «Оплачено» создаёт операцию (или открывает форму,
/// если не хватает счёта или категории), «Завтра» откладывает до 9:00
/// завтрашнего дня, щелчок по самому уведомлению открывает программу.
pub fn register_actions(app: &AppHandle) {
    let types = serde_json::json!([{
        "id": PAY_ACTIONS,
        "actions": [
            { "id": "paid", "title": "Оплачено" },
            { "id": "tomorrow", "title": "Завтра" }
        ]
    }]);
    let Ok(types) = serde_json::from_value(types) else {
        return;
    };
    let n = app.notification();
    let _ = n.register_action_types(types);
    let handle = app.clone();
    let _ = n.on_action(move |a| {
        let key: Option<Key> = a
            .notification()
            .and_then(|n| n.extra().get("key").cloned())
            .and_then(|v| serde_json::from_value(v).ok());
        let open = |key: Option<&Key>| {
            show_main(&handle);
            let _ = handle.emit("reminder-open", key);
        };
        let Some(key) = key else {
            return open(None);
        };
        let state = handle.state::<AppState>();
        let result = {
            let mut guard = state.lock_db();
            if a.notification()
                .and_then(|n| n.extra().get("generation"))
                .and_then(|n| n.as_u64())
                != Some(state.budget_generation.load(Ordering::SeqCst))
            {
                drop(guard);
                return open(None);
            }
            let Ok(db) = guard.as_mut() else { return };
            if private(db.conn()) {
                drop(guard);
                return open(None);
            }
            match a.action_id() {
                "paid" => reminders::pay(db.conn(), &key, &time::today_local()).ok(),
                "tomorrow" => {
                    let until = format!(
                        "{}T09:00",
                        time::now_local().date() + chrono::Duration::days(1)
                    );
                    reminders::snooze(db.conn(), &key, &until)
                        .ok()
                        .map(|_| Paid::Marked)
                }
                _ => Some(Paid::NeedsForm),
            }
        };
        match result {
            Some(Paid::NeedsForm) | None => open(Some(&key)),
            Some(_) => {
                let _ = handle.emit("reminders-due", 0);
                let _ = handle.emit("data-changed", ());
            }
        }
    });
}

/// Итог прошлой недели — одним уведомлением в понедельник (или при первом запуске после).
fn weekly(app: &AppHandle) {
    let state = app.state::<AppState>();
    let guard = state.lock_db();
    let Ok(db) = guard.as_ref() else { return };
    let Ok(tx) = db.conn().unchecked_transaction() else {
        return;
    };
    let Ok(summary) = habits::weekly_due(&tx, time::now_local()) else {
        return;
    };
    if summary.is_none_or(|s| show(app, message(private(&tx), habits::weekly_text(&s)), None)) {
        let _ = tx.commit();
    }
}

/// Расход перевёл категорию бюджета через 80 % или 100 % лимита — по
/// уведомлению на каждый новый порог (отметки в базе, без повторов).
fn budget_limits(app: &AppHandle) {
    let state = app.state::<AppState>();
    let today = time::now_local().date().to_string();
    let alerts = {
        let guard = state.lock_db();
        let Ok(db) = guard.as_ref() else { return };
        let masked = private(db.conn());
        match budget_alerts::deliver_pending(db.conn(), &today, |a| {
            show(app, message(masked, budget_alerts::notify_text(a)), None)
        }) {
            Ok(a) if !a.is_empty() => a,
            _ => return,
        }
    };
    let _ = app.emit("budget-alerts", alerts.len());
}

/// Накануне регулярного платежа (подписка, связь) — одно уведомление.
fn upcoming_payments(app: &AppHandle) {
    let state = app.state::<AppState>();
    let today = time::now_local().date().to_string();
    let guard = state.lock_db();
    let Ok(db) = guard.as_ref() else { return };
    let Ok(tx) = db.conn().unchecked_transaction() else {
        return;
    };
    let Ok(due) = subscriptions::due_unnotified(&tx, &today) else {
        return;
    };
    if due.is_empty()
        || show(
            app,
            message(private(&tx), subscriptions::reminder_text(&due, &today)),
            None,
        )
    {
        let _ = tx.commit();
    }
}

/// Папка автоимпорта: выбранная в Настройках или «Загрузки».
pub fn import_dir(app: &AppHandle) -> Option<PathBuf> {
    let state = app.state::<AppState>();
    let chosen = state
        .lock_db()
        .as_ref()
        .ok()
        .and_then(|db| settings::get(db.conn(), "auto_import_dir").ok().flatten())
        .filter(|d| !d.trim().is_empty());
    chosen
        .map(PathBuf::from)
        .or_else(|| app.path().download_dir().ok())
}

/// Новые CSV по шаблону в папке автоимпорта — сразу в операции, с уведомлением.
fn scan_folder(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (on, origin, generation) = {
        let guard = state.lock_db();
        let Ok(db) = guard.as_ref() else { return };
        let on = settings::get(db.conn(), "auto_import")
            .ok()
            .flatten()
            .as_deref()
            == Some("1");
        (
            on,
            db.path().to_path_buf(),
            state.budget_generation.load(Ordering::SeqCst),
        )
    };
    let Some(dir) = on.then(|| import_dir(app)).flatten() else {
        return;
    };
    let result = {
        let mut guard = state.lock_db();
        let Ok(db) = guard.as_mut() else { return };
        // Между замками могли открыть другой бюджет: в нём автоимпорт и папка свои.
        if db.path() != origin
            || generation != state.budget_generation.load(Ordering::SeqCst)
            || settings::get(db.conn(), "auto_import")
                .ok()
                .flatten()
                .as_deref()
                != Some("1")
        {
            return;
        }
        match auto_import::scan(db.conn_mut(), &dir) {
            Ok(r) if !r.files.is_empty() => r,
            _ => return,
        }
    };
    let errors = result.files.iter().filter(|f| f.error.is_some()).count();
    let mut body = format!("Импорт из папки: добавлено операций — {}", result.added);
    let linked: usize = result.files.iter().map(|f| f.linked).sum();
    let suggested: usize = result.files.iter().map(|f| f.suggested).sum();
    if linked > 0 {
        body.push_str(&format!(", связано с вашими записями — {linked}"));
    }
    if suggested > 0 {
        body.push_str(&format!(", проверьте совпадения — {suggested}"));
    }
    if errors > 0 {
        body.push_str(&format!(", файлов с ошибкой — {errors}"));
    }
    if result
        .files
        .iter()
        .any(|f| f.error.as_deref() == Some(auto_import::LEGACY_REVIEW))
    {
        body.push_str(". Проверьте прежние файлы вручную через «Загрузить выписку».");
    }
    let _ = app
        .notification()
        .builder()
        .title("Kazna")
        .body(body)
        .show();
    let _ = app.emit("auto-import", &result);
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        show_window(&w);
    }
}

pub(crate) fn show_window(w: &WebviewWindow) {
    if let Err(e) = w.unminimize() {
        eprintln!("не удалось развернуть главное окно: {e}");
    }
    if let Err(e) = w.show() {
        eprintln!("не удалось показать главное окно: {e}");
        return;
    }
    if let Err(e) = w.set_focus() {
        eprintln!("не удалось перевести фокус в главное окно: {e}");
    }
}

pub fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Открыть", true, None::<&str>)?;
    let add = MenuItem::with_id(app, "add", "Добавить операцию", true, None::<&str>)?;
    let quick = MenuItem::with_id(app, "quick", "Быстрый ввод", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Выход", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &add, &quick, &quit])?;
    let mut tray = TrayIconBuilder::with_id(MAIN_TRAY_ID)
        .tooltip("Kazna")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => show_main(app),
            "add" => {
                show_main(app);
                let _ = app.emit("tray-add-transaction", ());
            }
            "quick" => {
                crate::quick_window::request_open(app);
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Закрыть окно или свернуть в трей — по настройке «сворачивать в трей при закрытии».
pub fn hide_instead_of_close(window: &WebviewWindow) -> bool {
    if window.app_handle().tray_by_id(MAIN_TRAY_ID).is_none() {
        return false;
    }
    let state = window.state::<AppState>();
    let guard = state.lock_db();
    let Ok(db) = guard.as_ref() else { return false };
    matches!(settings::get(db.conn(), "close_to_tray"), Ok(Some(v)) if v == "1")
}
