//! Команды, которые вызывает UI. Каждая команда — тонкая обёртка над ядром:
//! здесь нет SQL и бизнес-правил.
//!
//! Команды с базой помечены `#[tauri::command(async)]`: Tauri выполняет их в
//! фоновом пуле, а не в главном потоке окна, и долгие действия (Excel, копия,
//! импорт выписки, папка сохранности) не подвешивают окно. Порядок доступа к
//! базе задаёт `AppState::db`. Синхронными остаются команды окна быстрого ввода.

use std::collections::BTreeMap;

use std::path::Path;

use budget_core::account_groups;
use budget_core::accounts::{self, Account, AccountInput, Totals};
use budget_core::assets::{self, Asset, AssetInput};
use budget_core::auto_import::{self, ScanResult};
use budget_core::backups::{self, BackupInfo};
use budget_core::bank_analytics::{self, clarification};
use budget_core::budget_alerts;
use budget_core::budget_groups;
use budget_core::budgets::{self, Budget, FillMode, Period};
use budget_core::bulk::{self, BulkResult};
use budget_core::calendar::{self, Month};
use budget_core::categories::{self, Category, CategoryInput};
use budget_core::cbr;
use budget_core::checks::{self, Check};
use budget_core::csv_import::{self, Preview};
use budget_core::currencies::{self, Currency, ExchangeRate};
use budget_core::debts::{self, DebtCard, DebtDetail, DebtInput, PaymentInput};
use budget_core::demo;
use budget_core::events::{self, Event, EventInput};
use budget_core::explain::{self, BalanceExplain, PeriodExplain};
use budget_core::export;
use budget_core::forecast::{self, Flow, Forecast, ForecastAccount, Scenario, ScenarioInput};
use budget_core::goals::{self, Goal, GoalInput};
use budget_core::habits::{self, WeekSummary};
use budget_core::import_log::{self, Batch, Suggestion};
use budget_core::invest::{self, MonthProgress};
use budget_core::loan_calc::{self, Comparison, LoanInput, Schedule};
use budget_core::loan_export;
use budget_core::month_review::{self, MonthReview};
use budget_core::net_worth::{self, History as NwHistory};
use budget_core::notes::{self, Note, NoteFilter, NoteInput};
use budget_core::onboarding::{self, Setup};
use budget_core::quick::{self, Draft};
use budget_core::receipts::{self, Receipt, ReceiptInput};
use budget_core::reconciliation;
use budget_core::reconciliation::edits::{self, Destination, Selection};
use budget_core::refunds::{self, RefundInfo, RefundInput};
use budget_core::reminders::{self, Key, Occurrence, Overview, ReminderInput};
use budget_core::reports::{self, BalancesReport, CategoryReport, MonthsReport, PeriodSummary};
use budget_core::rules::{self, Rule, RuleInput};
use budget_core::search::{self, Hit};
use budget_core::split::{self, SplitInput, SplitResult};
use budget_core::storage::{self, Storage};
use budget_core::subscriptions::{self, SubscriptionsReport};
use budget_core::tags::{self, Tag, TagReport};
use budget_core::templates::{self, Template, TemplateInput};
use budget_core::transactions::{self, Defaults, Filter, Page, PayeeHint, Txn, TxnInput};
use budget_core::transactions::{Sums, TxnExtra};
use budget_core::undo::UndoState;
use budget_core::usual::{self, UsualReport};
use budget_core::views::{self, SavedView, ViewInput};
use budget_core::wealth::{self, Cushion, FxReport};
use budget_core::year::{self, YearReview};
use budget_core::{settings, time, Connection};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::AppState;
use std::sync::atomic::Ordering;

type CmdResult<T> = Result<T, String>;

#[path = "perf_trace.rs"]
mod perf_trace;

#[track_caller]
pub(crate) fn with_db<T>(
    state: &State<AppState>,
    f: impl FnOnce(&mut Storage) -> budget_core::Result<T>,
) -> CmdResult<T> {
    let Some(trace) = perf_trace::Trace::begin(std::panic::Location::caller()) else {
        let mut guard = state.lock_db();
        let db = guard.as_mut().map_err(|e| e.clone())?;
        return f(db).map_err(|e| e.to_string());
    };
    let mut guard = state.lock_db();
    let acquired = std::time::Instant::now();
    let result = match guard.as_mut() {
        Ok(db) => f(db).map_err(|e| e.to_string()),
        Err(e) => Err(e.clone()),
    };
    let finished = std::time::Instant::now();
    drop(guard);
    trace.finish(acquired, finished);
    result
}

/// Действие пользователя, которое можно отменить (Ctrl+Z): изменения записываются в журнал.
fn with_undo<T>(
    state: &State<AppState>,
    label: &str,
    f: impl FnOnce(&mut Connection) -> budget_core::Result<T>,
) -> CmdResult<T> {
    let mut guard = state.lock_db();
    let db = guard.as_mut().map_err(|e| e.clone())?;
    let mut journal = state.lock_undo();
    journal
        .record(db.conn_mut(), label, f)
        .map_err(|e| e.to_string())
}

fn save_with_reminder<T>(
    conn: &mut Connection,
    reminder: Option<&reminders::PaymentCreation>,
    save: impl FnOnce(&Connection) -> budget_core::Result<(T, Option<String>)>,
) -> budget_core::Result<T> {
    if let Some(reminder) = reminder {
        return reminders::create_payment_checked(conn, reminder, &time::today_local(), save);
    }
    let tx = conn.transaction()?;
    let (result, _) = save(&tx)?;
    tx.commit()?;
    Ok(result)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: &'static str,
    schema_version: i64,
    supported_schema_version: i64,
    db_path: String,
    pre_migration_backup: Option<String>,
    onboarding_done: bool,
    today: String,
    /// Переносная версия: обновления ставятся вручную, данные рядом с программой.
    portable: bool,
    data_dir: String,
    saves_dir: String,
    backups_dir: String,
    beside_app: bool,
    storage_warning: Option<String>,
}

#[tauri::command(async)]
pub fn app_info(state: State<AppState>) -> CmdResult<AppInfo> {
    with_db(&state, |db| {
        Ok(AppInfo {
            version: env!("CARGO_PKG_VERSION"),
            schema_version: db.schema_version()?,
            supported_schema_version: storage::LATEST_VERSION,
            db_path: db.path().display().to_string(),
            pre_migration_backup: db.pre_migration_backup().map(|p| p.display().to_string()),
            onboarding_done: onboarding::is_done(db.conn())?,
            today: time::today_local(),
            portable: state.portable,
            data_dir: state.data_dir.display().to_string(),
            saves_dir: state.data_dir.display().to_string(),
            backups_dir: state.vault_default.display().to_string(),
            beside_app: state.beside_app,
            storage_warning: state.storage_warning.clone(),
        })
    })
}

/// Физические пиксели допуска перемещения мыши для текущего монитора.
#[tauri::command]
pub fn drag_threshold(window: tauri::WebviewWindow) -> Option<[i32; 2]> {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn GetSystemMetricsForDpi(index: i32, dpi: u32) -> i32;
        }
        const SM_CXDRAG: i32 = 68;
        const SM_CYDRAG: i32 = 69;
        let dpi = (96.0 * window.scale_factor().ok()?).round() as u32;
        // SAFETY: обе метрики принимают только целые числа, указателей нет.
        let metrics = unsafe {
            [
                GetSystemMetricsForDpi(SM_CXDRAG, dpi).abs(),
                GetSystemMetricsForDpi(SM_CYDRAG, dpi).abs(),
            ]
        };
        metrics.into_iter().all(|n| n > 0).then_some(metrics)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

// --- Настройки и валюты ---

#[tauri::command(async)]
pub fn get_settings(state: State<AppState>) -> CmdResult<BTreeMap<String, String>> {
    with_db(&state, |db| settings::all(db.conn()))
}

#[tauri::command(async)]
pub fn set_setting(state: State<AppState>, key: String, value: String) -> CmdResult<()> {
    with_db(&state, |db| settings::set(db.conn(), &key, &value))
}

#[tauri::command(async)]
pub fn list_currencies(state: State<AppState>, all: Option<bool>) -> CmdResult<Vec<Currency>> {
    with_db(&state, |db| {
        currencies::list_for_picker(db.conn(), all.unwrap_or(false))
    })
}

#[tauri::command(async)]
pub fn list_rates(state: State<AppState>) -> CmdResult<Vec<ExchangeRate>> {
    with_db(&state, |db| currencies::list_rates(db.conn()))
}

#[tauri::command(async)]
pub fn set_rate(
    state: State<AppState>,
    date: String,
    from: String,
    to: String,
    rate: String,
) -> CmdResult<()> {
    with_undo(&state, "Курс валюты", |c| {
        currencies::set_rate(c, &date, &from, &to, &rate)
    })
}

#[tauri::command(async)]
pub fn delete_rate(
    state: State<AppState>,
    date: String,
    from: String,
    to: String,
) -> CmdResult<()> {
    with_undo(&state, "Удаление курса", |c| {
        currencies::delete_rate(c, &date, &from, &to)
    })
}

#[tauri::command(async)]
pub fn rate_on(
    state: State<AppState>,
    from: String,
    to: String,
    date: String,
) -> CmdResult<Option<String>> {
    with_db(&state, |db| {
        currencies::rate_on(db.conn(), &from, &to, &date)
    })
}

/// Загрузить официальные курсы ЦБ РФ на дату и записать их к основной валюте.
/// Сеть — до блокировки базы, чтобы окно не подвисало, пока ждём ответа.
#[tauri::command]
pub async fn load_cbr_rates(
    state: State<'_, AppState>,
    date: String,
) -> CmdResult<cbr::ImportResult> {
    let generation = state.budget_generation.load(Ordering::SeqCst);
    let daily = download_cbr(&date).await?;
    with_db(&state, |db| {
        require_budget(&state, generation)?;
        let result = state
            .lock_undo()
            .record(db.conn_mut(), "Курсы ЦБ РФ", |c| {
                cbr::import(c, &daily)
            })?;
        // Отметка вне отмены, но в том же бюджете.
        cbr::mark_checked(db.conn())?;
        Ok(result)
    })
}

/// Вызывать только под блокировкой базы, включая запись результата.
fn require_budget(state: &AppState, generation: u64) -> budget_core::Result<()> {
    if generation != state.budget_generation.load(Ordering::SeqCst) {
        return Err(budget_core::Error::Validation(
            "За время ожидания изменился бюджет. Повторите действие в нужном бюджете.".into(),
        ));
    }
    Ok(())
}

/// Действующие курсы по валютам и время последней проверки ЦБ (Настройки).
#[tauri::command(async)]
pub fn rates_overview(state: State<AppState>, date: String) -> CmdResult<cbr::RatesOverview> {
    with_db(&state, |db| cbr::overview(db.conn(), &date))
}

/// Курсы ЦБ раз в день сами: при запуске и пока программа открыта.
/// `None` — выключено в Настройках или сегодня уже загружено. Без отмены (Ctrl+Z):
/// это не действие пользователя.
#[tauri::command]
pub async fn auto_cbr_rates(
    state: State<'_, AppState>,
    date: String,
) -> CmdResult<Option<cbr::ImportResult>> {
    let generation =
        with_db(&state, |db| {
            Ok(cbr::auto_due(db.conn(), &date)?
                .then(|| state.budget_generation.load(Ordering::SeqCst)))
        })?;
    let Some(generation) = generation else {
        return Ok(None);
    };
    let daily = download_cbr(&date).await?;
    with_db(&state, |db| {
        if require_budget(&state, generation).is_err() || !cbr::auto_due(db.conn(), &date)? {
            return Ok(None);
        }
        cbr::auto_import(db.conn(), &date, &daily).map(Some)
    })
}

async fn download_cbr(date: &str) -> CmdResult<cbr::Daily> {
    let base = std::env::var("PTREASURY_CBR_URL")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| cbr::DAILY_URL.to_string());
    let url = cbr::daily_url(&base, date).map_err(|e| e.to_string())?;
    let bytes = fetch_cbr(&url).await?;
    cbr::parse_daily(&bytes).map_err(|e| e.to_string())
}

async fn fetch_cbr(url: &str) -> CmdResult<Vec<u8>> {
    let offline =
        |_| "Нет связи с сайтом ЦБ РФ. Проверьте интернет и попробуйте ещё раз.".to_string();
    // Шифрование как у модуля обновлений: ring, если поставщик ещё не выбран.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent(concat!("Kazna/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client.get(url).send().await.map_err(offline)?;
    if !response.status().is_success() {
        return Err(format!(
            "Сайт ЦБ РФ ответил ошибкой {}. Попробуйте позже.",
            response.status().as_u16()
        ));
    }
    Ok(response.bytes().await.map_err(offline)?.to_vec())
}

// --- Первый запуск ---

#[tauri::command(async)]
pub fn finish_onboarding(state: State<AppState>, setup: Setup) -> CmdResult<()> {
    with_db(&state, |db| onboarding::finish(db.conn_mut(), &setup))
}

/// «Посмотреть на примере»: заполнить пустую базу пробными данными.
#[tauri::command(async)]
pub fn seed_demo(state: State<AppState>) -> CmdResult<()> {
    with_db(&state, |db| demo::seed(db.conn_mut(), &time::today_local()))
}

/// Удалить пример и вернуться к мастеру первого запуска. Отменить нельзя:
/// журнал отмены очищается, чтобы Ctrl+Z не вернул пример по частям.
#[tauri::command(async)]
pub fn clear_demo(app: AppHandle, state: State<AppState>) -> CmdResult<()> {
    crate::quick_window::during_replacement(&app, &state, || {
        let mut guard = state.lock_db();
        state.replace_data(&mut guard, |slot| {
            let db = slot.as_mut().map_err(|e| e.clone())?;
            demo::clear(db.conn_mut()).map_err(|e| e.to_string())
        })
    })
}

// --- Счета ---

#[tauri::command(async)]
pub fn list_accounts(state: State<AppState>, include_archived: bool) -> CmdResult<Vec<Account>> {
    with_db(&state, |db| accounts::list(db.conn(), include_archived))
}

#[tauri::command(async)]
pub fn create_account(
    state: State<AppState>,
    input: AccountInput,
    options: Option<accounts::AccountOptions>,
) -> CmdResult<String> {
    with_undo(&state, "Новый счёт", |c| {
        accounts::save_form(c, None, &input, options.as_ref())
    })
}

#[tauri::command(async)]
pub fn update_account(
    state: State<AppState>,
    id: String,
    input: AccountInput,
    options: Option<accounts::AccountOptions>,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение счёта", |c| {
        edits::opening_change(c, &id, &input, confirmed_revision.as_deref())?;
        accounts::save_form(c, Some(&id), &input, options.as_ref()).map(|_| ())
    })
}

#[tauri::command(async)]
pub fn archive_account(state: State<AppState>, id: String, archived: bool) -> CmdResult<()> {
    with_undo(&state, "Закрытие счёта", |c| {
        accounts::set_archived(c, &id, archived)
    })
}

#[tauri::command(async)]
pub fn set_account_includes(
    state: State<AppState>,
    id: String,
    in_total: bool,
    in_budget: bool,
    in_forecast: bool,
) -> CmdResult<()> {
    with_undo(&state, "Куда входит счёт", |c| {
        accounts::set_includes(c, &id, in_total, in_budget, in_forecast)
    })
}

#[tauri::command(async)]
pub fn set_account_look(
    state: State<AppState>,
    id: String,
    icon: Option<String>,
    color: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Вид счёта", |c| {
        accounts::set_look(c, &id, icon.as_deref(), color.as_deref())
    })
}

#[tauri::command(async)]
pub fn set_account_group(
    state: State<AppState>,
    id: String,
    group_id: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Группа счёта", |c| {
        accounts::set_group(c, &id, group_id.as_deref())
    })
}

#[tauri::command(async)]
pub fn move_account(
    state: State<AppState>,
    id: String,
    group_id: Option<String>,
    before_id: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Перемещение счёта", |c| {
        accounts::move_account(c, &id, group_id.as_deref(), before_id.as_deref())
    })
}

#[tauri::command(async)]
pub fn reorder_accounts(state: State<AppState>, ids: Vec<String>) -> CmdResult<()> {
    with_undo(&state, "Порядок счетов", |c| {
        accounts::reorder(c, &ids)
    })
}

#[tauri::command(async)]
pub fn list_account_groups(
    state: State<AppState>,
    today: String,
) -> CmdResult<Vec<account_groups::AccountGroup>> {
    with_db(&state, |db| account_groups::list(db.conn(), &today))
}

#[tauri::command(async)]
pub fn create_account_group(state: State<AppState>, name: String) -> CmdResult<String> {
    with_undo(&state, "Новая группа счетов", |c| {
        account_groups::create(c, &name)
    })
}

#[tauri::command(async)]
pub fn rename_account_group(state: State<AppState>, id: String, name: String) -> CmdResult<()> {
    with_undo(&state, "Группа счетов", |c| {
        account_groups::rename(c, &id, &name)
    })
}

#[tauri::command(async)]
pub fn delete_account_group(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление группы счетов", |c| {
        account_groups::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn reorder_account_groups(state: State<AppState>, ids: Vec<String>) -> CmdResult<()> {
    with_undo(&state, "Порядок групп", |c| {
        account_groups::reorder(c, &ids)
    })
}

#[tauri::command(async)]
pub fn adjust_balance(
    state: State<AppState>,
    id: String,
    actual_balance: i64,
    date: String,
    note: Option<String>,
) -> CmdResult<Option<String>> {
    with_undo(&state, "Сверка баланса", |c| {
        accounts::adjust_balance(c, &id, actual_balance, &date, note.as_deref())
    })
}

#[tauri::command(async)]
pub fn statement_preview(
    state: State<AppState>,
    input: reconciliation::StatementInput,
) -> CmdResult<Vec<reconciliation::StatementRow>> {
    with_db(&state, |db| {
        reconciliation::statement_preview(db.conn_mut(), input)
    })
}

#[tauri::command(async)]
pub fn complete_statement(
    state: State<AppState>,
    input: reconciliation::StatementInput,
) -> CmdResult<()> {
    with_undo(&state, "Сверка счетов", |c| {
        reconciliation::complete_statement(c, input)
    })
}

#[tauri::command(async)]
pub fn compare_bank_screen(
    state: State<AppState>,
    input: bank_analytics::control::Input,
) -> CmdResult<bank_analytics::control::ResultView> {
    with_db(&state, |db| {
        bank_analytics::control::compare(db.conn(), input)
    })
}

#[tauri::command(async)]
pub fn preview_bank_refunds(
    state: State<AppState>,
    input: bank_analytics::control::Input,
    selected: Vec<String>,
) -> CmdResult<bank_analytics::control::Preview> {
    with_db(&state, |db| {
        bank_analytics::control::preview(db.conn(), input, selected)
    })
}

#[tauri::command(async)]
pub fn confirm_bank_refunds(
    state: State<AppState>,
    input: bank_analytics::control::Input,
    selected: Vec<String>,
    revision: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(
        &state,
        "Возвраты в банковской сверке",
        |c| {
            bank_analytics::control::confirm(
                c,
                input,
                selected,
                &revision,
                confirmed_revision.as_deref(),
            )
        },
    )
}

#[tauri::command(async)]
pub fn observe_free_money(
    state: State<AppState>,
    expected: budget_core::free_view::Expected,
) -> CmdResult<Option<budget_core::free_view::Comparison>> {
    with_db(&state, |db| {
        budget_core::free_view::observe(db.conn_mut(), &time::today_local(), &expected)
    })
}

#[tauri::command(async)]
pub fn daily_outlook(
    state: State<AppState>,
    excluded: Option<Vec<String>>,
) -> CmdResult<budget_core::guidance::Outlook> {
    with_db(&state, |db| {
        let today = time::today_local();
        match excluded {
            Some(ids) => budget_core::guidance::outlook_excluding(db.conn(), &today, &ids),
            None => budget_core::guidance::outlook(db.conn(), &today),
        }
    })
}

#[tauri::command(async)]
pub fn weekly_digest(state: State<AppState>) -> CmdResult<budget_core::guidance::Digest> {
    with_db(&state, |db| {
        budget_core::guidance::digest(db.conn(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn account_coverage(state: State<AppState>) -> CmdResult<Vec<budget_core::guidance::Coverage>> {
    with_db(&state, |db| {
        budget_core::guidance::coverage(db.conn(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn compare_totals(
    state: State<AppState>,
    input: bank_analytics::ComparisonInput,
) -> CmdResult<bank_analytics::Comparison> {
    with_db(&state, |db| bank_analytics::compare(db.conn_mut(), input))
}

#[tauri::command(async)]
pub fn unclear_transfers(
    state: State<AppState>,
    scope: clarification::Scope,
) -> CmdResult<Vec<clarification::Candidate>> {
    with_db(&state, |db| clarification::list(db.conn_mut(), scope))
}

#[tauri::command(async)]
pub fn similar_transfers(
    state: State<AppState>,
    id: String,
    revision: String,
) -> CmdResult<Vec<clarification::Candidate>> {
    with_db(&state, |db| {
        clarification::similar(db.conn_mut(), &id, &revision)
    })
}

#[tauri::command(async)]
pub fn save_transfer_choice(
    state: State<AppState>,
    input: clarification::ChoiceInput,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Уточнение переводов", |c| {
        edits::confirm(
            c,
            "save_transfer_choice",
            Selection::Rows(
                &std::iter::once(input.id.clone())
                    .chain(input.selection.iter().map(|r| r.id.clone()))
                    .collect::<Vec<_>>(),
            ),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        clarification::save_choice(c, input)
    })
}

#[tauri::command(async)]
pub fn list_transfer_rules(state: State<AppState>) -> CmdResult<Vec<clarification::TransferRule>> {
    with_db(&state, |db| clarification::list_rules(db.conn()))
}

#[tauri::command(async)]
pub fn change_transfer_rule(
    state: State<AppState>,
    id: String,
    revision: String,
    own: Option<bool>,
) -> CmdResult<()> {
    with_undo(
        &state,
        "Изменение правила переводов",
        |c| clarification::change_rule(c, &id, &revision, own),
    )
}

#[tauri::command(async)]
pub fn clarify_transfer(
    state: State<AppState>,
    id: String,
    revision: String,
    own: Option<bool>,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Уточнение перевода", |c| {
        edits::confirm(
            c,
            "clarify_transfer",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        clarification::apply(c, &id, &revision, own)
    })
}

#[tauri::command(async)]
pub fn reconciliation_preview(
    state: State<AppState>,
    id: String,
    date: String,
) -> CmdResult<reconciliation::Preview> {
    with_db(&state, |db| {
        reconciliation::preview(db.conn_mut(), &id, &date)
    })
}

#[tauri::command(async)]
pub fn list_reconciliations(
    state: State<AppState>,
) -> CmdResult<Vec<reconciliation::Reconciliation>> {
    with_db(&state, |db| reconciliation::list(db.conn_mut()))
}

#[tauri::command(async)]
pub fn complete_reconciliation(
    state: State<AppState>,
    id: String,
    date: String,
    actual_balance: i64,
    revision: String,
) -> CmdResult<()> {
    with_undo(&state, "Сверка счёта", |c| {
        reconciliation::complete(c, &id, &date, actual_balance, &revision)
    })
}

#[tauri::command(async)]
pub fn adjust_balance_checked(
    state: State<AppState>,
    id: String,
    date: String,
    actual_balance: i64,
    revision: String,
) -> CmdResult<Option<String>> {
    with_undo(&state, "Корректировка баланса", |c| {
        reconciliation::adjust_checked(c, &id, &date, actual_balance, &revision)
    })
}

#[tauri::command(async)]
pub fn totals(state: State<AppState>, date: String) -> CmdResult<Totals> {
    with_db(&state, |db| accounts::totals(db.conn(), &date))
}

// --- Категории ---

#[tauri::command(async)]
pub fn list_categories(state: State<AppState>, include_archived: bool) -> CmdResult<Vec<Category>> {
    with_db(&state, |db| categories::list(db.conn(), include_archived))
}

#[tauri::command(async)]
pub fn create_category(
    state: State<AppState>,
    input: CategoryInput,
    icon: Option<String>,
    color: Option<String>,
) -> CmdResult<String> {
    with_undo(&state, "Новая категория", |c| {
        let id = categories::create(c, &input)?;
        if icon.is_some() || color.is_some() {
            categories::set_look(c, &id, icon.as_deref(), color.as_deref())?;
        }
        Ok(id)
    })
}

#[tauri::command(async)]
pub fn update_category(
    state: State<AppState>,
    id: String,
    name: String,
    parent_id: Option<String>,
    icon: Option<String>,
    color: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение категории", |c| {
        categories::update(c, &id, &name, parent_id.as_deref())?;
        categories::set_look(c, &id, icon.as_deref(), color.as_deref())
    })
}

/// Категории с прежними названиями набора по умолчанию (до 0.28) и их новые имена.
#[tauri::command(async)]
pub fn category_rename_preview(state: State<AppState>) -> CmdResult<Vec<categories::RenameItem>> {
    with_db(&state, |db| categories::rename_preview(db.conn()))
}

/// Переименовать выбранные категории по новому списку; одним шагом отмены (Ctrl+Z).
#[tauri::command(async)]
pub fn category_rename_apply(state: State<AppState>, ids: Vec<String>) -> CmdResult<usize> {
    with_undo(
        &state,
        "Переименование категорий",
        |c| categories::rename_apply(c, &ids),
    )
}

#[tauri::command(async)]
pub fn set_category_spending_excluded(
    state: State<AppState>,
    id: String,
    excluded: bool,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(
        &state,
        "Учёт категории в расходах",
        |c| {
            edits::confirm(
                c,
                "set_category_spending_excluded",
                Selection::Category(&id),
                Destination::default(),
                confirmed_revision.as_deref(),
            )?;
            categories::set_spending_excluded(c, &id, excluded)
        },
    )
}

#[tauri::command(async)]
pub fn archive_category(state: State<AppState>, id: String, archived: bool) -> CmdResult<()> {
    with_undo(&state, "Архивация категории", |c| {
        categories::set_archived(c, &id, archived)
    })
}

#[tauri::command(async)]
pub fn delete_category(
    state: State<AppState>,
    id: String,
    move_to: Option<String>,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Удаление категории", |c| {
        edits::confirm(
            c,
            "delete_category",
            Selection::Category(&id),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        categories::delete(c, &id, move_to.as_deref())
    })
}

#[tauri::command(async)]
pub fn merge_categories(
    state: State<AppState>,
    from: String,
    into: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Объединение категорий", |c| {
        edits::confirm(
            c,
            "merge_categories",
            Selection::Category(&from),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        categories::merge(c, &from, &into)
    })
}

// --- Операции ---

#[tauri::command(async)]
pub fn list_transactions(state: State<AppState>, filter: Filter) -> CmdResult<Page> {
    with_db(&state, |db| transactions::list(db.conn(), &filter))
}

#[tauri::command(async)]
pub fn get_transaction(state: State<AppState>, id: String) -> CmdResult<Txn> {
    with_db(&state, |db| transactions::get(db.conn(), &id))
}

#[tauri::command(async)]
pub fn create_transaction(
    state: State<AppState>,
    input: TxnInput,
    event_id: Option<String>,
) -> CmdResult<String> {
    with_undo(&state, "Новая операция", |c| {
        let id = transactions::create(c, &input)?;
        if let Some(e) = event_id.as_deref() {
            events::assign(c, Some(e), std::slice::from_ref(&id))?;
        }
        Ok(id)
    })
}

#[tauri::command(async)]
pub fn move_transaction(
    state: State<AppState>,
    id: String,
    date: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Перенос операции", |c| {
        edits::confirm(
            c,
            "move_transaction",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination {
                date: Some(&date),
                ..Default::default()
            },
            confirmed_revision.as_deref(),
        )?;

        transactions::move_to(c, &id, &date)
    })
}

#[tauri::command(async)]
pub fn split_expense(
    state: State<AppState>,
    input: SplitInput,
    reminder: Option<reminders::PaymentCreation>,
) -> CmdResult<SplitResult> {
    with_undo(&state, "Общая трата", |c| {
        save_with_reminder(c, reminder.as_ref(), |tx| {
            let result = split::create_in(tx, &input)?;
            let expense_id = result.expense_id.clone();
            Ok((result, expense_id))
        })
    })
}

#[tauri::command(async)]
pub fn update_transaction(
    state: State<AppState>,
    id: String,
    input: TxnInput,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение операции", |c| {
        edits::confirm(
            c,
            "update_transaction",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination {
                date: Some(&input.date),
                account: Some(&input.account_id),
                to: input.to_account_id.as_deref(),
            },
            confirmed_revision.as_deref(),
        )?;

        transactions::update(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn set_bank_operation_included(
    state: State<AppState>,
    id: String,
    account_id: Option<String>,
    included: Option<bool>,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    let label = match included {
        Some(true) => "Операция учитывается в аналитике",
        Some(false) => "Операция исключена из аналитики",
        None => "Возвращены исходные правила учёта",
    };
    with_undo(&state, label, |c| {
        edits::confirm(
            c,
            "set_bank_operation_included",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        budget_core::bank_inclusion::set(c, &id, account_id.as_deref(), included)
    })
}

#[tauri::command(async)]
pub fn set_unpaired_own_transfer(
    state: State<AppState>,
    id: String,
    own: bool,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(
        &state,
        "Изменение вида перевода",
        |c| {
            edits::confirm(
                c,
                "set_unpaired_own_transfer",
                Selection::Rows(std::slice::from_ref(&id)),
                Destination::default(),
                confirmed_revision.as_deref(),
            )?;
            transactions::set_unpaired_own_transfer(c, &id, own)
        },
    )
}

#[tauri::command(async)]
pub fn set_transaction_spending_excluded(
    state: State<AppState>,
    id: String,
    excluded: bool,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Учёт покупки в расходах", |c| {
        edits::confirm(
            c,
            "set_transaction_spending_excluded",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        transactions::set_spending_excluded(c, &id, excluded)
    })
}

#[tauri::command(async)]
pub fn delete_transaction(
    state: State<AppState>,
    id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Удаление операции", |c| {
        edits::confirm(
            c,
            "delete_transaction",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        transactions::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn payee_hints(
    state: State<AppState>,
    kind: String,
    query: String,
) -> CmdResult<Vec<PayeeHint>> {
    with_db(&state, |db| {
        transactions::payee_hints(db.conn(), &kind, &query, 8)
    })
}

#[tauri::command(async)]
pub fn transaction_defaults(state: State<AppState>, kind: String) -> CmdResult<Defaults> {
    with_db(&state, |db| transactions::defaults(db.conn(), &kind))
}

// --- Отчёты ---

#[tauri::command(async)]
pub fn period_summary(
    state: State<AppState>,
    from: String,
    to: String,
) -> CmdResult<PeriodSummary> {
    with_db(&state, |db| reports::period_summary(db.conn(), &from, &to))
}

// --- Бюджеты ---

#[tauri::command(async)]
pub fn get_budget(state: State<AppState>, month: String) -> CmdResult<Budget> {
    with_db(&state, |db| {
        budgets::get(db.conn(), &month, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn month_of(state: State<AppState>, date: String) -> CmdResult<Period> {
    with_db(&state, |db| budgets::month_of(db.conn(), &date))
}

#[tauri::command(async)]
pub fn create_budget(
    state: State<AppState>,
    month: String,
    copy_previous: bool,
) -> CmdResult<String> {
    with_undo(&state, "Создание бюджета", |c| {
        budgets::create(c, &month, copy_previous)
    })
}

#[tauri::command(async)]
pub fn set_budget_limit(
    state: State<AppState>,
    budget_id: String,
    category_id: String,
    limit: Option<i64>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение лимита", |c| match limit {
        // Сумма на месяц: вид лимита тоже становится «в месяц».
        Some(v) => budgets::set_limit_kind(c, &budget_id, &category_id, "month", v),
        None => budgets::set_limit(c, &budget_id, &category_id, None),
    })
}

/// Р9: лимит в неделю или долей дохода.
#[tauri::command(async)]
pub fn set_budget_limit_kind(
    state: State<AppState>,
    budget_id: String,
    category_id: String,
    kind: String,
    value: i64,
) -> CmdResult<()> {
    with_undo(&state, "Изменение лимита", |c| {
        budgets::set_limit_kind(c, &budget_id, &category_id, &kind, value)
    })
}

#[tauri::command(async)]
pub fn cover_budget_overspend(
    state: State<AppState>,
    input: budgets::CoverRequest,
) -> CmdResult<()> {
    with_undo(&state, "Покрытие перерасхода", |c| {
        budgets::cover_overspend(c, &input, &time::today_local())
    })
}

/// Р11: скопировать лимиты на N месяцев вперёд.
#[tauri::command(async)]
pub fn copy_budget_forward(
    state: State<AppState>,
    month: String,
    months: u32,
    overwrite: bool,
) -> CmdResult<budgets::CopyResult> {
    with_undo(&state, "Копирование бюджета", |c| {
        budgets::copy_forward(c, &month, months, overwrite)
    })
}

/// Р11: годовой вид бюджета.
#[tauri::command(async)]
pub fn budget_year(state: State<AppState>, year: i32) -> CmdResult<budgets::YearBudget> {
    with_db(&state, |db| {
        budgets::year(db.conn(), year, &time::today_local())
    })
}

/// Р10: группы бюджета.
#[tauri::command(async)]
pub fn list_budget_groups(state: State<AppState>) -> CmdResult<Vec<budget_groups::BudgetGroup>> {
    with_db(&state, |db| budget_groups::list(db.conn()))
}

#[tauri::command(async)]
pub fn create_budget_group(
    state: State<AppState>,
    name: String,
    share_bp: Option<i64>,
) -> CmdResult<String> {
    with_undo(&state, "Новая группа бюджета", |c| {
        budget_groups::create(c, &name, share_bp)
    })
}

#[tauri::command(async)]
pub fn update_budget_group(
    state: State<AppState>,
    id: String,
    name: String,
    share_bp: Option<i64>,
) -> CmdResult<()> {
    with_undo(&state, "Группа бюджета", |c| {
        budget_groups::update(c, &id, &name, share_bp)
    })
}

#[tauri::command(async)]
pub fn delete_budget_group(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(
        &state,
        "Удаление группы бюджета",
        |c| budget_groups::delete(c, &id),
    )
}

#[tauri::command(async)]
pub fn set_category_budget_group(
    state: State<AppState>,
    category_id: String,
    group_id: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Группа категории", |c| {
        budget_groups::set_category(c, &category_id, group_id.as_deref())
    })
}

#[tauri::command(async)]
pub fn apply_budget_template(state: State<AppState>) -> CmdResult<Vec<String>> {
    with_undo(&state, "Шаблон 50/30/20", |c| {
        budget_groups::apply_template(c)
    })
}

/// Р2: период Главной (месяц, неделя, от зарплаты) на сегодня.
#[tauri::command(async)]
pub fn home_range(
    state: State<AppState>,
    today: String,
    week_sunday: bool,
) -> CmdResult<budget_core::home_figures::Range> {
    with_db(&state, |db| {
        budget_core::home_figures::home_range(db.conn(), &today, week_sunday)
    })
}

/// Р1: значения «Своих цифр» Главной.
#[tauri::command(async)]
pub fn figure_values(
    state: State<AppState>,
    today: String,
    week_sunday: bool,
) -> CmdResult<Vec<budget_core::home_figures::FigureValue>> {
    with_db(&state, |db| {
        budget_core::home_figures::values(db.conn(), &today, week_sunday)
    })
}

/// Р1, Р14: сохранить список «Своих цифр» целиком.
#[tauri::command(async)]
pub fn save_figures(
    state: State<AppState>,
    figures: Vec<budget_core::home_figures::Figure>,
) -> CmdResult<()> {
    with_db(&state, |db| {
        budget_core::home_figures::save(db.conn(), &figures)
    })
}

/// Р8: переносить ли остаток строки на следующий месяц.
#[tauri::command(async)]
pub fn set_budget_rollover(
    state: State<AppState>,
    budget_id: String,
    category_id: String,
    on: bool,
) -> CmdResult<()> {
    with_undo(&state, "Перенос остатка", |c| {
        budgets::set_rollover(c, &budget_id, &category_id, on)
    })
}

#[tauri::command(async)]
pub fn set_budget_note(
    state: State<AppState>,
    budget_id: String,
    note: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Заметка к бюджету", |c| {
        budgets::set_note(c, &budget_id, note.as_deref())
    })
}

/// Заполнить лимиты по истории; возвращает число заданных лимитов.
#[tauri::command(async)]
pub fn fill_budget(
    state: State<AppState>,
    budget_id: String,
    mode: FillMode,
    category_id: Option<String>,
) -> CmdResult<usize> {
    with_undo(&state, "Бюджет по истории", |c| {
        budgets::fill(c, &budget_id, mode, category_id.as_deref())
    })
}

#[tauri::command(async)]
pub fn delete_budget(state: State<AppState>, budget_id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление бюджета", |c| {
        budgets::delete(c, &budget_id)
    })
}

/// «Взгляд вперёд»: прогноз на 12 месяцев, со сценарием — и его линия.
#[tauri::command(async)]
pub fn forecast(
    state: State<AppState>,
    scenario_id: Option<String>,
    months: Option<usize>,
) -> CmdResult<Forecast> {
    with_db(&state, |db| {
        let today = time::today_local();
        // 0.29: прогноз месяца запоминается для «Итогов месяца» (прогноз против факта).
        if let Err(e) = month_review::remember_forecast(db.conn(), &today) {
            eprintln!("прогноз месяца не запомнен: {e}");
        }
        forecast::forecast_for(
            db.conn(),
            &today,
            scenario_id.as_deref(),
            months.unwrap_or(forecast::HORIZON),
        )
    })
}

#[tauri::command(async)]
pub fn list_scenarios(state: State<AppState>) -> CmdResult<Vec<Scenario>> {
    with_db(&state, |db| forecast::list(db.conn()))
}

#[tauri::command(async)]
pub fn create_scenario(state: State<AppState>, input: ScenarioInput) -> CmdResult<String> {
    with_undo(&state, "Новый сценарий", |c| {
        forecast::create(c, &input)
    })
}

#[tauri::command(async)]
pub fn update_scenario(state: State<AppState>, id: String, input: ScenarioInput) -> CmdResult<()> {
    with_undo(&state, "Изменение сценария", |c| {
        forecast::update(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_scenario(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление сценария", |c| {
        forecast::delete(c, &id)
    })
}

/// Счета, которые входят в прогноз (по умолчанию все быстрые «в общем балансе»).
#[tauri::command(async)]
pub fn forecast_accounts(state: State<AppState>) -> CmdResult<Vec<ForecastAccount>> {
    with_db(&state, |db| forecast::accounts(db.conn()))
}

#[tauri::command(async)]
pub fn set_forecast_excluded(state: State<AppState>, ids: Vec<String>) -> CmdResult<()> {
    with_db(&state, |db| {
        forecast::set_excluded_accounts(db.conn(), &ids)
    })
}

/// Поток денег за месяц или год (`kind` = `month` | `year`).
#[tauri::command(async)]
pub fn money_flow(state: State<AppState>, kind: String, month: String) -> CmdResult<Flow> {
    with_db(&state, |db| forecast::flow(db.conn(), &kind, &month))
}

#[tauri::command(async)]
pub fn cushion(state: State<AppState>) -> CmdResult<Cushion> {
    with_db(&state, |db| {
        wealth::cushion(db.conn(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn report_fx(state: State<AppState>, from: String, to: String) -> CmdResult<FxReport> {
    with_db(&state, |db| wealth::fx_gain(db.conn(), &from, &to))
}

#[tauri::command(async)]
pub fn list_views(state: State<AppState>, kind: Option<String>) -> CmdResult<Vec<SavedView>> {
    with_db(&state, |db| views::list(db.conn(), kind.as_deref()))
}

#[tauri::command(async)]
pub fn create_view(state: State<AppState>, input: ViewInput) -> CmdResult<String> {
    with_undo(&state, "Сохранение вида", |c| {
        views::create(c, &input)
    })
}

#[tauri::command(async)]
pub fn delete_view(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление вида", |c| {
        views::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn quick_parse(
    window: tauri::Window,
    state: State<AppState>,
    text: String,
) -> CmdResult<Draft> {
    with_db(&state, |db| {
        crate::quick_window::check_budget(&state, window.label())?;
        quick::parse(db.conn(), &text, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn remember_rule(
    state: State<AppState>,
    merchant: String,
    category_id: String,
    payee: Option<String>,
) -> CmdResult<String> {
    with_undo(&state, "Правило для категории", |c| {
        quick::remember(c, &merchant, &category_id, payee.as_deref())
    })
}

#[tauri::command(async)]
pub fn save_quick_transaction(
    window: tauri::Window,
    state: State<AppState>,
    input: TxnInput,
    extra: TxnExtra,
    merchant: Option<String>,
) -> CmdResult<String> {
    with_undo(&state, "Новая операция", |c| {
        crate::quick_window::check_budget(&state, window.label())?;
        quick::save(c, &input, &extra, merchant.as_deref())
    })
}

#[tauri::command(async)]
pub fn list_rules(state: State<AppState>) -> CmdResult<Vec<Rule>> {
    with_db(&state, |db| rules::list(db.conn()))
}

#[tauri::command(async)]
pub fn create_rule(state: State<AppState>, input: RuleInput) -> CmdResult<String> {
    with_undo(&state, "Правило для категории", |c| {
        rules::create(c, &input)
    })
}

#[tauri::command(async)]
pub fn delete_rule(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление правила", |c| {
        rules::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn rule_history_preview(
    state: State<AppState>,
    id: String,
) -> CmdResult<rules::HistoryPreview> {
    with_db(&state, |db| rules::history_preview(db.conn_mut(), &id))
}

#[tauri::command(async)]
pub fn apply_rule_history(
    state: State<AppState>,
    id: String,
    selection: Vec<rules::HistorySelection>,
    confirmed_revision: Option<String>,
) -> CmdResult<usize> {
    with_undo(
        &state,
        "Применение правила к операциям",
        |c| {
            edits::confirm(
                c,
                "apply_rule_history",
                Selection::Rows(&selection.iter().map(|r| r.id.clone()).collect::<Vec<_>>()),
                Destination::default(),
                confirmed_revision.as_deref(),
            )?;
            rules::apply_history(c, &id, &selection)
        },
    )
}

// async: окно, созданное из синхронной команды, в Windows подвешивает программу.
#[tauri::command(async)]
pub fn open_quick(app: AppHandle) -> CmdResult<()> {
    crate::quick_window::open(&app).map_err(|e| e.to_string())
}

/// Операция записана в окне быстрого ввода: окно прячется, главное обновляет данные.
#[tauri::command]
pub fn hide_quick(app: AppHandle, window: tauri::Window, saved: bool) {
    crate::quick_window::hide(&app, window.label());
    if saved {
        let _ = app.emit("data-changed", ());
    }
}

#[tauri::command]
pub fn set_quick_hotkey(app: AppHandle, state: State<AppState>, hotkey: String) -> CmdResult<()> {
    if !settings::QUICK_HOTKEYS.contains(&hotkey.as_str()) {
        return Err(format!("сочетание «{hotkey}» не поддерживается"));
    }
    let old = crate::quick_window::saved_hotkey(&app);
    if let Err(e) = crate::quick_window::register(&app, &hotkey) {
        // Не получилось: прежнее сочетание продолжает работать.
        let _ = crate::quick_window::register(&app, &old);
        return Err(e);
    }
    with_db(&state, |db| {
        settings::set(db.conn(), "quick_hotkey", &hotkey)
    })
}

#[tauri::command(async)]
pub fn list_assets(state: State<AppState>) -> CmdResult<Vec<Asset>> {
    with_db(&state, |db| assets::list(db.conn()))
}

#[tauri::command(async)]
pub fn create_asset(state: State<AppState>, input: AssetInput) -> CmdResult<String> {
    with_undo(&state, "Новое имущество", |c| {
        assets::create(c, &input)
    })
}

#[tauri::command(async)]
pub fn update_asset(state: State<AppState>, id: String, input: AssetInput) -> CmdResult<()> {
    with_undo(&state, "Изменение имущества", |c| {
        assets::update(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_asset(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление имущества", |c| {
        assets::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn invest_overview(state: State<AppState>) -> CmdResult<invest::Overview> {
    with_db(&state, |db| {
        invest::overview(db.conn(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn invest_month(state: State<AppState>, month: String) -> CmdResult<MonthProgress> {
    with_db(&state, |db| invest::month_progress(db.conn(), &month))
}

#[tauri::command(async)]
pub fn set_invest_value(
    state: State<AppState>,
    account_id: String,
    date: String,
    value: i64,
) -> CmdResult<()> {
    with_undo(&state, "Стоимость инвестиций", |c| {
        invest::set_value(c, &account_id, &date, value)
    })
}

#[tauri::command(async)]
pub fn delete_invest_value(
    state: State<AppState>,
    account_id: String,
    date: String,
) -> CmdResult<()> {
    with_undo(&state, "Удаление оценки", |c| {
        invest::delete_value(c, &account_id, &date)
    })
}

/// План на инвестиции: общий на каждый месяц или, с `month`, только на этот месяц.
#[tauri::command(async)]
pub fn set_invest_plan(
    state: State<AppState>,
    mode: String,
    value: i64,
    month: Option<String>,
    currency_code: Option<String>,
) -> CmdResult<()> {
    match month {
        Some(m) => with_undo(&state, "План инвестиций", |c| {
            invest::set_month_plan(c, &m, &mode, value, currency_code.as_deref())
        }),
        None => with_db(&state, |db| {
            state
                .lock_undo()
                .set_invest_plan(db.conn(), &mode, value, currency_code.as_deref())
        }),
    }
}

#[tauri::command(async)]
pub fn confirm_invest_plan_currency(
    state: State<AppState>,
    month: Option<String>,
    expected_value: i64,
    currency_code: String,
) -> CmdResult<()> {
    with_db(&state, |db| {
        state.lock_undo().confirm_invest_plan_currency(
            db.conn(),
            month.as_deref(),
            expected_value,
            &currency_code,
        )
    })
}

#[tauri::command(async)]
pub fn clear_invest_month_plan(state: State<AppState>, month: String) -> CmdResult<()> {
    with_undo(&state, "План инвестиций", |c| {
        invest::clear_month_plan(c, &month)
    })
}

#[tauri::command(async)]
pub fn list_events(state: State<AppState>) -> CmdResult<Vec<Event>> {
    with_db(&state, |db| events::list(db.conn(), &time::today_local()))
}

#[tauri::command(async)]
pub fn create_event(state: State<AppState>, input: EventInput) -> CmdResult<String> {
    with_undo(&state, "Новое событие", |c| {
        events::create(c, &input)
    })
}

#[tauri::command(async)]
pub fn update_event(state: State<AppState>, id: String, input: EventInput) -> CmdResult<()> {
    with_undo(&state, "Изменение события", |c| {
        events::update(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_event(
    state: State<AppState>,
    id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Удаление события", |c| {
        edits::confirm(
            c,
            "delete_event",
            Selection::Event(&id),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        events::delete(c, &id)
    })
}

/// Отнести операции к событию; без `event_id` — снять отметку.
#[tauri::command(async)]
pub fn assign_event(
    state: State<AppState>,
    event_id: Option<String>,
    txn_ids: Vec<String>,
    confirmed_revision: Option<String>,
) -> CmdResult<usize> {
    with_undo(&state, "Операции события", |c| {
        edits::confirm(
            c,
            "assign_event",
            Selection::Rows(&txn_ids),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        events::assign(c, event_id.as_deref(), &txn_ids)
    })
}

#[tauri::command(async)]
pub fn event_candidates(state: State<AppState>, id: String) -> CmdResult<Vec<String>> {
    with_db(&state, |db| events::candidates(db.conn(), &id))
}

#[tauri::command(async)]
pub fn events_on(state: State<AppState>, date: String) -> CmdResult<Vec<(String, String)>> {
    with_db(&state, |db| events::on_date(db.conn(), &date))
}

#[tauri::command(async)]
pub fn last_week(state: State<AppState>) -> CmdResult<WeekSummary> {
    with_db(&state, |db| {
        habits::last_week(db.conn(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn no_spend_streak(state: State<AppState>) -> CmdResult<u32> {
    with_db(&state, |db| habits::streak(db.conn(), &time::today_local()))
}

// --- Файлы бюджета ---

#[tauri::command(async)]
pub fn list_files(state: State<AppState>) -> CmdResult<Vec<crate::files::FileRow>> {
    let current = with_db(&state, |db| Ok(db.path().to_path_buf()))?;
    Ok(crate::files::list(&state.data_dir, &current))
}

#[tauri::command(async)]
pub fn create_file(app: AppHandle, state: State<AppState>, name: String) -> CmdResult<String> {
    crate::quick_window::during_replacement(&app, &state, || crate::files::create(&state, &name))
}

#[tauri::command(async)]
pub fn open_file(app: AppHandle, state: State<AppState>, path: String) -> CmdResult<()> {
    crate::quick_window::during_replacement(&app, &state, || {
        crate::files::open_existing(&state, Path::new(&path))
    })
}

#[tauri::command(async)]
pub fn switch_file(app: AppHandle, state: State<AppState>, path: String) -> CmdResult<()> {
    if !Path::new(&path).exists() {
        return Err("файла нет на месте: проверьте флешку или папку".into());
    }
    crate::quick_window::during_replacement(&app, &state, || {
        crate::files::switch(&state, Path::new(&path))
    })
}

#[tauri::command(async)]
pub fn rename_file(state: State<AppState>, path: String, name: String) -> CmdResult<()> {
    crate::files::rename(&state, &path, &name)
}

#[tauri::command(async)]
pub fn forget_file(state: State<AppState>, path: String) -> CmdResult<()> {
    crate::files::forget(&state, &path)
}

#[tauri::command(async)]
pub fn report_period(state: State<AppState>, kind: String, month: String) -> CmdResult<Period> {
    with_db(&state, |db| reports::period_of(db.conn(), &kind, &month))
}

#[tauri::command(async)]
pub fn report_by_category(
    state: State<AppState>,
    kind: String,
    from: String,
    to: String,
    filter: Option<reports::ReportFilter>,
) -> CmdResult<CategoryReport> {
    with_db(&state, |db| {
        reports::by_category_in(db.conn(), &kind, &from, &to, &filter.unwrap_or_default())
    })
}

/// Два периода для сравнения: `a` — с чем сравниваем, `b` — что сравниваем.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparePeriods {
    pub a_from: String,
    pub a_to: String,
    pub b_from: String,
    pub b_to: String,
}

#[tauri::command(async)]
pub fn compare_periods(
    state: State<AppState>,
    kind: String,
    by: String,
    periods: ComparePeriods,
) -> CmdResult<budget_core::compare::Comparison> {
    let p = periods;
    with_db(&state, |db| {
        budget_core::compare::compare(
            db.conn(),
            &kind,
            &by,
            &p.a_from,
            &p.a_to,
            &p.b_from,
            &p.b_to,
        )
    })
}

#[tauri::command(async)]
pub fn export_comparison(
    state: State<AppState>,
    kind: String,
    by: String,
    periods: ComparePeriods,
    path: String,
) -> CmdResult<()> {
    let p = periods;
    with_db(&state, |db| {
        let sheet = export::comparison_sheet(
            db.conn(),
            &kind,
            &by,
            &p.a_from,
            &p.a_to,
            &p.b_from,
            &p.b_to,
        )?;
        export::write_one(Path::new(&path), &sheet)
    })
}

#[tauri::command(async)]
pub fn report_by_month(
    state: State<AppState>,
    from_month: String,
    to_month: String,
    filter: Option<reports::ReportFilter>,
) -> CmdResult<MonthsReport> {
    with_db(&state, |db| {
        reports::by_month_in(
            db.conn(),
            &from_month,
            &to_month,
            &filter.unwrap_or_default(),
        )
    })
}

#[tauri::command(async)]
pub fn report_balances(state: State<AppState>, date: String) -> CmdResult<BalancesReport> {
    with_db(&state, |db| reports::balances_on(db.conn(), &date))
}

// --- Долги и калькулятор ---

#[tauri::command(async)]
pub fn calc_loan(input: LoanInput) -> CmdResult<Schedule> {
    loan_calc::calculate(&input).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn compare_loans(input: LoanInput) -> CmdResult<Comparison> {
    loan_calc::compare(&input).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn list_debts(state: State<AppState>) -> CmdResult<Vec<DebtCard>> {
    with_db(&state, |db| debts::list(db.conn(), &time::today_local()))
}

/// Р17: стратегия досрочного погашения взятых долгов.
#[tauri::command(async)]
pub fn debt_payoff(
    state: State<AppState>,
    extra: i64,
    strategy: String,
) -> CmdResult<budget_core::payoff::Payoff> {
    with_db(&state, |db| {
        budget_core::payoff::for_debts(db.conn(), &time::today_local(), extra, &strategy)
    })
}

#[tauri::command(async)]
pub fn get_debt(state: State<AppState>, id: String) -> CmdResult<DebtDetail> {
    with_db(&state, |db| {
        debts::get(db.conn(), &id, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn debt_summary(state: State<AppState>) -> CmdResult<debts::Summary> {
    with_db(&state, |db| {
        debts::summary(db.conn(), &time::today_local(), 5)
    })
}

#[tauri::command(async)]
pub fn create_debt(state: State<AppState>, input: DebtInput) -> CmdResult<String> {
    with_undo(&state, "Новый долг", |c| debts::create(c, &input))
}

#[tauri::command(async)]
pub fn update_debt_info(
    state: State<AppState>,
    id: String,
    counterparty: String,
    note: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение долга", |c| {
        debts::update_info(c, &id, &counterparty, note)
    })
}

#[tauri::command(async)]
pub fn delete_debt(
    state: State<AppState>,
    id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Удаление долга", |c| {
        edits::confirm(
            c,
            "delete_debt",
            Selection::Debt(&id),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        debts::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn pay_debt(state: State<AppState>, id: String, input: PaymentInput) -> CmdResult<String> {
    with_undo(&state, "Платёж по долгу", |c| {
        debts::pay(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_debt_payment(
    state: State<AppState>,
    payment_id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Удаление платежа", |c| {
        edits::confirm(
            c,
            "delete_debt_payment",
            Selection::Payment(&payment_id),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        debts::delete_payment(c, &payment_id)
    })
}

// --- Займы 0.16: условия, ставка, каникулы, досрочки, история, выгрузка ---

#[tauri::command(async)]
pub fn plan_loan(input: loan_calc::CalcInput) -> CmdResult<loan_calc::CalcResult> {
    loan_calc::plan(&input).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn update_debt_terms(
    state: State<AppState>,
    id: String,
    input: debts::TermsInput,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(
        &state,
        "Изменение условий займа",
        |c| {
            edits::confirm(
                c,
                "update_debt_terms",
                Selection::Issue(&id),
                Destination {
                    date: Some(&input.issue_date),
                    ..Default::default()
                },
                confirmed_revision.as_deref(),
            )?;
            debts::update_terms(c, &id, &input)
        },
    )
}

#[tauri::command(async)]
pub fn add_debt_rate_change(
    state: State<AppState>,
    id: String,
    input: loan_calc::RateChangeInput,
) -> CmdResult<String> {
    with_undo(&state, "Изменение ставки", |c| {
        debts::add_rate_change(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_debt_rate_change(state: State<AppState>, rate_change_id: String) -> CmdResult<()> {
    with_undo(
        &state,
        "Отмена изменения ставки",
        |c| debts::delete_rate_change(c, &rate_change_id),
    )
}

#[tauri::command(async)]
pub fn add_debt_holiday(
    state: State<AppState>,
    id: String,
    input: loan_calc::HolidayInput,
) -> CmdResult<String> {
    with_undo(&state, "Кредитные каникулы", |c| {
        debts::add_holiday(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_debt_holiday(state: State<AppState>, holiday_id: String) -> CmdResult<()> {
    with_undo(&state, "Отмена каникул", |c| {
        debts::delete_holiday(c, &holiday_id)
    })
}

#[tauri::command(async)]
pub fn set_debt_row_amount(
    state: State<AppState>,
    id: String,
    input: loan_calc::RowAmountInput,
) -> CmdResult<String> {
    with_undo(&state, "Своя сумма платежа", |c| {
        debts::set_row_amount(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_debt_row_amount(state: State<AppState>, row_amount_id: String) -> CmdResult<()> {
    with_undo(&state, "Платёж снова по графику", |c| {
        debts::delete_row_amount(c, &row_amount_id)
    })
}

#[tauri::command(async)]
pub fn set_debt_planned_early(
    state: State<AppState>,
    id: String,
    list: Vec<loan_calc::PlannedEarlyInput>,
) -> CmdResult<()> {
    with_undo(&state, "Плановые досрочки", |c| {
        debts::set_planned_early(c, &id, &list)
    })
}

#[tauri::command(async)]
pub fn quote_debt_payment(
    state: State<AppState>,
    id: String,
    input: debts::QuoteInput,
) -> CmdResult<debts::Quote> {
    with_db(&state, |db| debts::quote_payment(db.conn(), &id, &input))
}

#[tauri::command(async)]
pub fn debt_forecast(state: State<AppState>, id: String) -> CmdResult<debts::Forecast> {
    with_db(&state, |db| {
        debts::forecast(db.conn(), &id, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn debt_versions(state: State<AppState>, id: String) -> CmdResult<debts::Versions> {
    with_db(&state, |db| debts::versions(db.conn(), &id))
}

#[tauri::command(async)]
pub fn debt_schedule_doc(
    state: State<AppState>,
    id: String,
    with_forecast: bool,
) -> CmdResult<loan_export::ScheduleDoc> {
    with_db(&state, |db| {
        debts::schedule_doc(db.conn(), &id, &time::today_local(), with_forecast)
    })
}

#[tauri::command(async)]
pub fn calc_schedule_doc(
    state: State<AppState>,
    input: loan_calc::CalcInput,
    currency_code: Option<String>,
) -> CmdResult<loan_export::ScheduleDoc> {
    with_db(&state, |db| {
        loan_export::calc_schedule_doc(
            db.conn(),
            &input,
            currency_code.as_deref().unwrap_or("RUB"),
            &time::today_local(),
        )
    })
}

#[tauri::command(async)]
pub fn export_schedule_xlsx(path: String, doc: loan_export::ScheduleDoc) -> CmdResult<()> {
    loan_export::export_schedule_xlsx(Path::new(&path), &doc).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn preview_debt_terms(
    state: State<AppState>,
    id: String,
    input: debts::TermsInput,
) -> CmdResult<debts::TermsPreview> {
    with_db(&state, |db| debts::preview_terms(db.conn(), &id, &input))
}

#[tauri::command(async)]
pub fn preview_debt_change(
    state: State<AppState>,
    id: String,
    input: debts::ChangeInput,
) -> CmdResult<debts::LoanCompare> {
    with_db(&state, |db| {
        debts::preview_change(db.conn(), &id, &input, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn export_schedule_pdf(path: String, doc: loan_export::ScheduleDoc) -> CmdResult<()> {
    loan_export::export_schedule_pdf(Path::new(&path), &doc).map_err(|e| e.to_string())
}

// --- Шаблоны операций ---

#[tauri::command(async)]
pub fn list_templates(state: State<AppState>) -> CmdResult<Vec<Template>> {
    with_db(&state, |db| templates::list(db.conn()))
}

#[tauri::command(async)]
pub fn create_template(state: State<AppState>, input: TemplateInput) -> CmdResult<String> {
    with_undo(&state, "Новый шаблон", |c| {
        templates::create(c, &input)
    })
}

#[tauri::command(async)]
pub fn delete_template(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление шаблона", |c| {
        templates::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn apply_template(state: State<AppState>, id: String, date: String) -> CmdResult<String> {
    with_db(&state, |db| {
        templates::apply_with_undo(db.conn_mut(), &mut state.lock_undo(), &id, &date)
    })
}

#[tauri::command(async)]
pub fn template_used(state: State<AppState>, id: String) -> CmdResult<()> {
    with_db(&state, |db| templates::used(db.conn(), &id))
}

// --- Отмена и повтор ---

#[tauri::command(async)]
pub fn undo_state(state: State<AppState>) -> CmdResult<UndoState> {
    Ok(state.lock_undo().state())
}

/// Отменить последнее действие; возвращает его название (или ничего, если отменять нечего).
#[tauri::command(async)]
pub fn undo(state: State<AppState>, expected_id: Option<u64>) -> CmdResult<Option<String>> {
    with_db(&state, |db| {
        let mut j = state.lock_undo();
        j.undo_if_current(db.conn(), expected_id)
    })
}

#[tauri::command(async)]
pub fn redo(state: State<AppState>, expected_id: Option<u64>) -> CmdResult<Option<String>> {
    with_db(&state, |db| {
        let mut j = state.lock_undo();
        j.redo_if_current(db.conn(), expected_id)
    })
}

// --- Календарь, напоминания, заметки ---

#[tauri::command(async)]
pub fn calendar_month(state: State<AppState>, month: String) -> CmdResult<Month> {
    with_db(&state, |db| {
        calendar::month(db.conn(), &month, &time::today_local())
    })
}

/// Р7: траты по дням года (вид «Год»).
#[tauri::command(async)]
pub fn calendar_year(state: State<AppState>, year: i32) -> CmdResult<calendar::YearHeat> {
    with_db(&state, |db| calendar::year_heat(db.conn(), year))
}

/// Р6: остаток на конец каждого прошедшего дня (слой «Остаток»).
#[tauri::command(async)]
pub fn calendar_balances(
    state: State<AppState>,
    from: String,
    to: String,
) -> CmdResult<Vec<calendar::DayBalance>> {
    let parse = |s: &str| {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .map_err(|_| format!("некорректная дата: {s}"))
    };
    let (from, to) = (parse(&from)?, parse(&to)?);
    with_db(&state, |db| {
        calendar::balances(db.conn(), from, to, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn calendar_range(state: State<AppState>, from: String, to: String) -> CmdResult<Month> {
    let parse = |s: &str| {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .map_err(|_| format!("некорректная дата: {s}"))
    };
    let (from, to) = (parse(&from)?, parse(&to)?);
    with_db(&state, |db| {
        calendar::range(db.conn(), from, to, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn reminders_overview(state: State<AppState>) -> CmdResult<Overview> {
    with_db(&state, |db| {
        reminders::overview(db.conn(), time::now_local())
    })
}

/// Наступившие и не выполненные: окно «Пропущенные напоминания» при запуске.
#[tauri::command(async)]
pub fn missed_reminders(state: State<AppState>) -> CmdResult<Vec<Occurrence>> {
    with_db(&state, |db| {
        Ok(reminders::overview(db.conn(), time::now_local())?.overdue)
    })
}

#[tauri::command(async)]
pub fn create_reminder(state: State<AppState>, input: ReminderInput) -> CmdResult<String> {
    with_undo(&state, "Новое напоминание", |c| {
        reminders::create(c, &input)
    })
}

#[tauri::command(async)]
pub fn get_repeat_plan(
    state: State<AppState>,
    source_id: String,
) -> CmdResult<Option<reminders::Reminder>> {
    with_db(&state, |db| {
        reminders::get_repeat_plan(db.conn(), &source_id, time::now_local())
    })
}

#[tauri::command(async)]
pub fn create_repeat_plan(
    state: State<AppState>,
    source_id: String,
    input: ReminderInput,
) -> CmdResult<String> {
    with_undo(&state, "Планирование повтора", |c| {
        reminders::create_repeat_plan(c, &source_id, &input, time::now_local().date())
    })
}

#[tauri::command(async)]
pub fn update_reminder(state: State<AppState>, id: String, input: ReminderInput) -> CmdResult<()> {
    with_undo(&state, "Изменение напоминания", |c| {
        reminders::update(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn set_reminder_active(state: State<AppState>, id: String, active: bool) -> CmdResult<()> {
    with_undo(&state, "Включение напоминания", |c| {
        reminders::set_active(c, &id, active)
    })
}

#[tauri::command(async)]
pub fn delete_reminder(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление напоминания", |c| {
        reminders::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn complete_reminder(
    state: State<AppState>,
    key: Key,
    transaction_id: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Напоминание выполнено", |c| {
        reminders::complete(c, &key, transaction_id.as_deref())
    })
}

#[tauri::command(async)]
pub fn snooze_reminder(state: State<AppState>, key: Key, until: String) -> CmdResult<()> {
    with_undo(&state, "Отложенное напоминание", |c| {
        reminders::snooze(c, &key, &until)
    })
}

#[tauri::command(async)]
pub fn dismiss_reminder(state: State<AppState>, key: Key) -> CmdResult<()> {
    with_undo(&state, "Пропуск напоминания", |c| {
        reminders::dismiss(c, &key)
    })
}

#[tauri::command(async)]
pub fn reopen_reminder(state: State<AppState>, key: Key) -> CmdResult<()> {
    with_undo(&state, "Возврат напоминания", |c| {
        reminders::reopen(c, &key)
    })
}

#[tauri::command(async)]
pub fn get_reminder(state: State<AppState>, id: String) -> CmdResult<reminders::Reminder> {
    with_db(&state, |db| {
        reminders::get(db.conn(), &id, time::now_local())
    })
}

/// Один платёж серии: своя сумма и (или) перенос.
#[tauri::command(async)]
pub fn edit_reminder_occurrence(
    state: State<AppState>,
    key: Key,
    amount: Option<i64>,
    moved_to: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение платежа", |c| {
        reminders::edit_occurrence(c, &key, amount, moved_to.as_deref())
    })
}

/// «Этот и все следующие»: с платежа `key` серия идёт по `input`.
#[tauri::command(async)]
pub fn split_reminder(state: State<AppState>, key: Key, input: ReminderInput) -> CmdResult<String> {
    with_undo(
        &state,
        "Изменение следующих платежей",
        |c| reminders::split_from(c, &key, &input),
    )
}

#[tauri::command(async)]
pub fn pay_reminder(state: State<AppState>, key: Key) -> CmdResult<reminders::Paid> {
    with_undo(&state, "Оплачено", |c| {
        reminders::pay(c, &key, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn reminder_payment_candidate(
    state: State<AppState>,
    key: Key,
) -> CmdResult<Option<reminders::PaymentCandidate>> {
    with_db(&state, |db| {
        reminders::payment_candidate(db.conn_mut(), &key, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn reminder_payment_review(
    state: State<AppState>,
    key: Key,
) -> CmdResult<reminders::PaymentReview> {
    with_db(&state, |db| {
        reminders::payment_review(db.conn_mut(), &key, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn attach_reminder_payment(
    state: State<AppState>,
    key: Key,
    transaction_id: String,
    revision: String,
) -> CmdResult<()> {
    with_undo(&state, "Связь с операцией", |c| {
        reminders::attach_payment(c, &key, &transaction_id, &revision, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn list_notes(state: State<AppState>, filter: NoteFilter) -> CmdResult<Vec<Note>> {
    with_db(&state, |db| notes::list(db.conn(), &filter))
}

#[tauri::command(async)]
pub fn create_note(state: State<AppState>, input: NoteInput) -> CmdResult<String> {
    with_undo(&state, "Новая заметка", |c| {
        notes::create(c, &input)
    })
}

#[tauri::command(async)]
pub fn update_note(state: State<AppState>, id: String, input: NoteInput) -> CmdResult<()> {
    with_undo(&state, "Изменение заметки", |c| {
        notes::update(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_note(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление заметки", |c| {
        notes::delete(c, &id)
    })
}

// --- Данные: выгрузка, импорт, резервные копии, обновления ---

#[tauri::command(async)]
pub fn export_summary(
    state: State<AppState>,
    from: String,
    to: String,
    path: String,
) -> CmdResult<()> {
    with_db(&state, |db| {
        let sheets = export::summary_workbook(db.conn(), &from, &to, &time::today_local())?;
        export::write_book(Path::new(&path), &sheets)
    })
}

#[tauri::command(async)]
pub fn export_transactions(state: State<AppState>, filter: Filter, path: String) -> CmdResult<()> {
    with_db(&state, |db| {
        let path = Path::new(&path);
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ofx"))
        {
            return budget_core::ofx::write_transactions(
                db.conn(),
                &filter,
                path,
                &time::today_local(),
            );
        }
        let sheet = export::transactions_sheet(db.conn(), &filter)?;
        export::write_one(path, &sheet)
    })
}

#[tauri::command(async)]
pub fn export_report(
    state: State<AppState>,
    report: String,
    from: String,
    to: String,
    path: String,
    filter: Option<reports::ReportFilter>,
) -> CmdResult<()> {
    with_db(&state, |db| {
        let sheet =
            export::report_sheet_in(db.conn(), &report, &from, &to, &filter.unwrap_or_default())?;
        export::write_one(Path::new(&path), &sheet)
    })
}

/// Разбор и проверка используют один временный снимок, а не повторное чтение пути.
fn statement_snapshot(source: &Path) -> CmdResult<(tempfile::TempDir, std::path::PathBuf, String)> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};

    let name = source
        .file_name()
        .ok_or("не удалось определить имя файла")?;
    let copy = || -> std::io::Result<_> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join(name);
        let mut input = std::fs::File::open(source)?;
        let mut output = std::fs::File::create(&path)?;
        let mut hash = Sha256::new();
        let mut buf = [0; 16384];
        loop {
            let amount = input.read(&mut buf)?;
            if amount == 0 {
                break;
            }
            hash.update(&buf[..amount]);
            output.write_all(&buf[..amount])?;
        }
        Ok((dir, path, format!("{:x}", hash.finalize())))
    };
    copy().map_err(|e| format!("не удалось прочитать снимок выписки: {e}"))
}

fn verified_statement(
    source: &Path,
    expected: &str,
) -> CmdResult<(tempfile::TempDir, std::path::PathBuf)> {
    let (dir, snapshot, digest) = statement_snapshot(source)?;
    if digest != expected {
        return Err(
            "файл изменился после предпросмотра. Выберите его снова и проверьте данные".into(),
        );
    }
    Ok((dir, snapshot))
}

fn csv_preview_digest(
    raw: &str,
    source: &Path,
    account: &str,
    mapping: &csv_import::profiles::CsvMapping,
) -> CmdResult<String> {
    use sha2::{Digest, Sha256};
    let name = source.file_name().ok_or("не удалось определить имя CSV")?;
    let mapping = serde_json::to_vec(&(name.to_string_lossy(), account, mapping))
        .map_err(|_| "не удалось проверить настройки CSV".to_string())?;
    let mut hash = Sha256::new();
    hash.update(raw);
    hash.update(mapping);
    Ok(format!("{:x}", hash.finalize()))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementPreview {
    #[serde(flatten)]
    preview: Preview,
    file_digest: String,
}

#[tauri::command(async)]
pub fn import_preview(
    state: State<AppState>,
    path: String,
    account_id: Option<String>,
    self_account_id: Option<String>,
    csv_mapping: Option<csv_import::profiles::CsvMapping>,
    transfer_overrides: Option<csv_import::TransferOverrides>,
    restore_archived_accounts: Option<bool>,
) -> CmdResult<StatementPreview> {
    let restore = restore_archived_accounts.unwrap_or_default();
    let transfer_overrides = transfer_overrides.unwrap_or_default();
    let (_dir, snapshot, file_digest) = statement_snapshot(Path::new(&path))?;
    if let Some(mapping) = csv_mapping {
        if restore {
            return Err("восстановление счетов относится к выписке Т-Банка".into());
        }
        if !transfer_overrides.is_empty() {
            return Err("выбор своих переводов относится к банковской выписке".into());
        }
        let account = account_id.as_deref().ok_or("выберите счёт для CSV")?;
        let preview = with_db(&state, |db| {
            csv_import::profiles::preview(db.conn(), &snapshot, account, &mapping)
        })?;
        return Ok(StatementPreview {
            preview,
            file_digest: csv_preview_digest(&file_digest, &snapshot, account, &mapping)?,
        });
    }
    let preview = with_db(&state, |db| {
        csv_import::preview_with_recovery(
            db.conn(),
            &snapshot,
            account_id.as_deref(),
            self_account_id.as_deref(),
            &transfer_overrides,
            restore,
        )
    })?;
    let file_digest = match &preview.bank_plan_digest {
        Some(plan) => format!("{file_digest}:{plan}"),
        None => file_digest,
    };
    Ok(StatementPreview {
        preview,
        file_digest,
    })
}

/// Предварительный расчёт не проходит через историю отмены и не захватывает
/// рабочий бюджет на время разбора файла. Снимок файла удаляется при выходе.
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn import_impact(
    state: State<AppState>,
    path: String,
    file_digest: String,
    account_id: Option<String>,
    self_account_id: Option<String>,
    csv_mapping: Option<csv_import::profiles::CsvMapping>,
    bank_decisions: csv_import::BankImportDecisions,
    transfer_overrides: csv_import::TransferOverrides,
    restore_archived_accounts: bool,
    review_line: Option<usize>,
) -> CmdResult<csv_import::impact::Impact> {
    let (_dir, snapshot, raw) = statement_snapshot(Path::new(&path))?;
    let (digest, expected_plan) = match file_digest.split_once(':') {
        Some((digest, plan)) => (digest, Some(plan)),
        None => (file_digest.as_str(), None),
    };
    let actual = if let Some(mapping) = &csv_mapping {
        if expected_plan.is_some() || restore_archived_accounts || !transfer_overrides.is_empty() {
            return Err("Проверьте параметры CSV заново".into());
        }
        let account = account_id.as_deref().ok_or("выберите счёт для CSV")?;
        csv_preview_digest(&raw, &snapshot, account, mapping)?
    } else {
        raw
    };
    if actual != digest {
        return Err("Файл или настройки импорта изменились. Проверьте выписку снова".into());
    }
    let simulation = with_db(&state, |db| csv_import::impact::Simulation::capture(db))?;
    simulation
        .estimate(
            &snapshot,
            account_id.as_deref(),
            self_account_id.as_deref(),
            csv_mapping.as_ref(),
            csv_import::BankReview {
                restore_archived_accounts,
                expected_plan,
                decisions: &bank_decisions,
                overrides: &transfer_overrides,
            },
            review_line,
        )
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn import_csv(
    state: State<AppState>,
    path: String,
    file_digest: String,
    skip_errors: bool,
    account_id: Option<String>,
    self_account_id: Option<String>,
    csv_mapping: Option<csv_import::profiles::CsvImportOptions>,
    bank_decisions: Option<csv_import::BankImportDecisions>,
    transfer_overrides: Option<csv_import::TransferOverrides>,
    restore_archived_accounts: Option<bool>,
    confirmed_revision: Option<String>,
) -> CmdResult<import_log::Saved> {
    let restore = restore_archived_accounts.unwrap_or_default();
    let transfer_overrides = transfer_overrides.unwrap_or_default();
    if let Some(options) = csv_mapping {
        if restore {
            return Err("восстановление счетов относится к выписке Т-Банка".into());
        }
        if !transfer_overrides.is_empty() {
            return Err("выбор своих переводов относится к банковской выписке".into());
        }
        let account = account_id.as_deref().ok_or("выберите счёт для CSV")?;
        let (_dir, snapshot, raw) = statement_snapshot(Path::new(&path))?;
        if csv_preview_digest(&raw, &snapshot, account, &options.mapping)? != file_digest {
            return Err("файл или настройки CSV изменились. Проверьте строки заново".into());
        }
        return with_undo(&state, "Импорт операций", |conn| {
            csv_import::profiles::import(conn, &snapshot, skip_errors, account, &options)
        });
    }
    let (raw_digest, bank_plan) = match file_digest.split_once(':') {
        Some((raw, plan)) => (raw, Some(plan)),
        None => (file_digest.as_str(), None),
    };
    let (_dir, snapshot) = verified_statement(Path::new(&path), raw_digest)?;
    let bank_decisions = bank_decisions.unwrap_or_default();
    with_undo(&state, "Импорт операций", |c| {
        csv_import::import_confirmed(
            c,
            &snapshot,
            skip_errors,
            account_id.as_deref(),
            self_account_id.as_deref(),
            csv_import::BankReview {
                restore_archived_accounts: restore,
                expected_plan: bank_plan,
                decisions: &bank_decisions,
                overrides: &transfer_overrides,
            },
            confirmed_revision.as_deref(),
        )
    })
}

#[tauri::command(async)]
pub fn inspect_csv_profile(
    path: String,
    delimiter: Option<csv_import::profiles::Delimiter>,
    encoding: Option<csv_import::profiles::CsvEncoding>,
) -> CmdResult<csv_import::profiles::CsvSample> {
    csv_import::profiles::inspect(Path::new(&path), delimiter, encoding).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn list_csv_profiles(
    state: State<AppState>,
) -> CmdResult<Vec<csv_import::profiles::CsvProfile>> {
    with_db(&state, |db| csv_import::profiles::list(db.conn()))
}

#[tauri::command(async)]
pub fn save_csv_profile(
    state: State<AppState>,
    path: String,
    id: Option<String>,
    name: String,
    account_id: String,
    mapping: csv_import::profiles::CsvMapping,
) -> CmdResult<csv_import::profiles::CsvProfile> {
    with_db(&state, |db| {
        csv_import::profiles::save(
            db.conn(),
            Path::new(&path),
            id.as_deref(),
            &name,
            &account_id,
            mapping,
        )
    })
}

#[tauri::command(async)]
pub fn delete_csv_profile(state: State<AppState>, id: String) -> CmdResult<()> {
    with_db(&state, |db| csv_import::profiles::remove(db.conn(), &id))
}

/// Сохранить готовый файл, собранный в окне (картинка «Итоги года»).
#[tauri::command(async)]
pub fn save_bytes(path: String, data: Vec<u8>) -> CmdResult<()> {
    std::fs::write(&path, data).map_err(|e| format!("не удалось сохранить файл: {e}"))
}

#[tauri::command(async)]
pub fn write_import_template(path: String) -> CmdResult<()> {
    csv_import::write_template(Path::new(&path)).map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupStatus {
    last_backup_at: Option<String>,
    autobackup_dir: String,
    autobackup_keep: String,
    reminder_due: bool,
    default_name: String,
}

#[tauri::command(async)]
pub fn backup_status(state: State<AppState>) -> CmdResult<BackupStatus> {
    with_db(&state, |db| {
        let c = db.conn();
        Ok(BackupStatus {
            last_backup_at: settings::get(c, "last_backup_at")?.filter(|v| !v.is_empty()),
            autobackup_dir: settings::get(c, "autobackup_dir")?.unwrap_or_default(),
            autobackup_keep: settings::get(c, "autobackup_keep")?.unwrap_or_else(|| "10".into()),
            reminder_due: backups::reminder_due(c, &time::today_local())?,
            default_name: backups::default_name(),
        })
    })
}

#[tauri::command(async)]
pub fn backup_now(state: State<AppState>, path: String) -> CmdResult<()> {
    with_db(&state, |db| backups::backup(db.conn(), Path::new(&path)))
}

#[tauri::command(async)]
pub fn inspect_backup(path: String) -> CmdResult<backups::Reviewed<BackupInfo>> {
    backups::review(Path::new(&path)).map_err(|e| e.to_string())
}

/// Восстановить из копии; возвращает путь к копии прежних данных.
#[tauri::command(async)]
pub fn restore_backup(
    app: AppHandle,
    state: State<AppState>,
    path: String,
    file_digest: String,
) -> CmdResult<String> {
    let opts = state.open_options();
    crate::quick_window::during_replacement(&app, &state, || {
        let mut guard = state.lock_db();
        state.replace_data(&mut guard, |slot| {
            let db = slot.as_mut().map_err(|e| e.clone())?;
            let safety = backups::restore_reviewed(db, Path::new(&path), &file_digest, &opts)
                .map_err(|e| e.to_string())?;
            Ok(safety.display().to_string())
        })
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// Адрес обновлений задан (до первой публикации его нет).
    configured: bool,
    current: String,
    /// Новая версия, если есть.
    version: Option<String>,
    notes: Option<String>,
}

/// Адрес файла с описанием последней версии: переменная окружения (для тестов)
/// или адрес, вшитый при сборке выпуска.
fn update_endpoint() -> Option<String> {
    std::env::var("PTREASURY_UPDATE_URL")
        .ok()
        .or_else(|| option_env!("PTREASURY_UPDATE_ENDPOINT").map(str::to_string))
        .filter(|u| !u.is_empty())
}

fn updater_error(error: tauri_plugin_updater::Error) -> String {
    use tauri_plugin_updater::Error as E;

    let message = match &error {
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) | E::MissingSignedVersion
        | E::SignedVersionMismatch { .. } => {
            "Подпись обновления не прошла проверку. Установка отменена."
        }
        E::Reqwest(e) if e.is_timeout() || e.is_connect() || e.is_request() || e.is_body() => {
            "Нет связи с сервером обновлений. Проверьте подключение к интернету и попробуйте ещё раз."
        }
        E::ReleaseNotFound | E::Serialization(_) => {
            "Сервер не предоставил сведения об обновлении. Попробуйте позже."
        }
        E::Reqwest(e) if e.is_decode() => {
            "Не удалось прочитать ответ сервера обновлений. Попробуйте позже."
        }
        E::Network(_) => "Сервер не предоставил файл обновления. Попробуйте позже.",
        E::PreviousAppNotRestored(path) => {
            return format!("Не удалось завершить установку. Прежняя версия сохранена в {}.", path.display());
        }
        _ => "Не удалось завершить обновление. Попробуйте позже.",
    };
    message.to_owned()
}

fn updater(
    app: &tauri::AppHandle,
) -> tauri_plugin_updater::Result<Option<tauri_plugin_updater::Updater>> {
    use tauri_plugin_updater::UpdaterExt;
    let Some(url) = update_endpoint() else {
        return Ok(None);
    };
    let url = tauri::Url::parse(&url)?;
    let u = app
        .updater_builder()
        .endpoints(vec![url])?
        .timeout(std::time::Duration::from_secs(15))
        .build()?;
    Ok(Some(u))
}

#[tauri::command]
pub async fn check_update(app: tauri::AppHandle) -> CmdResult<UpdateInfo> {
    let current = app.package_info().version.to_string();
    let Some(u) = updater(&app).map_err(updater_error)? else {
        return Ok(UpdateInfo {
            configured: false,
            current,
            version: None,
            notes: None,
        });
    };
    let update = u.check().await.map_err(updater_error)?;
    Ok(UpdateInfo {
        configured: true,
        current,
        version: update.as_ref().map(|x| x.version.clone()),
        notes: update.and_then(|x| x.body),
    })
}

fn confirm_version(expected: &str, offered: &str) -> CmdResult<()> {
    if !expected.is_empty() && expected == offered {
        return Ok(());
    }
    Err("Появилась другая версия. Проверьте обновления ещё раз перед установкой.".into())
}

/// Сначала проверить предложение и получить подписанный файл. Копия нужна перед установкой.
#[tauri::command]
pub async fn install_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    expected_version: String,
) -> CmdResult<()> {
    let generation = state.budget_generation.load(Ordering::SeqCst);
    let Some(u) = updater(&app).map_err(updater_error)? else {
        return Err("адрес обновлений не задан".into());
    };
    let Some(update) = u.check().await.map_err(updater_error)? else {
        return Err("новой версии нет".into());
    };
    confirm_version(&expected_version, &update.version)?;
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(updater_error)?;
    with_db(&state, |db| {
        require_budget(&state, generation)?;
        storage::backup_before_install(db.conn(), &state.open_options())?;
        Ok(())
    })?;
    update.install(bytes).map_err(updater_error)?;
    app.restart();
}

#[tauri::command(async)]
pub fn changelog() -> &'static str {
    include_str!("../../CHANGELOG.md")
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn pending_update_requires_the_version_the_user_saw() {
        assert!(super::confirm_version("0.55.1", "0.55.1").is_ok());
        assert!(super::confirm_version("0.55.1", "0.55.2").is_err());
        assert!(super::confirm_version("", "").is_err());
    }

    #[test]
    fn statement_import_rejects_replaced_file_and_keeps_preview_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Выписка.csv");
        std::fs::write(&source, "сумма;100").unwrap();
        let (_preview_dir, preview, digest) = super::statement_snapshot(&source).unwrap();
        assert_eq!(preview.file_name(), source.file_name());
        let (_confirmed_dir, confirmed) = super::verified_statement(&source, &digest).unwrap();

        std::fs::write(&source, "сумма;1000").unwrap();
        assert_eq!(std::fs::read_to_string(preview).unwrap(), "сумма;100");
        assert_eq!(std::fs::read_to_string(confirmed).unwrap(), "сумма;100");
        assert!(super::verified_statement(&source, &digest).is_err());
    }

    #[test]
    fn mapped_preview_binds_source_account_and_columns() {
        use budget_core::csv_import::profiles::{
            AmountColumn, CsvEncoding, CsvMapping, DateFormat, Delimiter,
        };
        let mapping = CsvMapping {
            headers: vec!["Дата".into(), "Сумма".into(), "Детали".into()],
            encoding: CsvEncoding::Utf8,
            delimiter: Delimiter::Semicolon,
            date_format: DateFormat::Standard,
            date: 0,
            amount: AmountColumn::Signed { column: 1 },
            payee: Some(2),
            note: None,
            currency: None,
        };
        let path = std::path::Path::new("source.csv");
        let digest = super::csv_preview_digest("source", path, "account", &mapping).unwrap();
        assert_eq!(
            digest,
            super::csv_preview_digest("source", path, "account", &mapping).unwrap()
        );
        assert_ne!(
            digest,
            super::csv_preview_digest("source", path, "second", &mapping).unwrap()
        );
        assert_ne!(
            digest,
            super::csv_preview_digest("updated", path, "account", &mapping).unwrap()
        );
        assert_ne!(
            digest,
            super::csv_preview_digest(
                "source",
                std::path::Path::new("other.csv"),
                "account",
                &mapping
            )
            .unwrap()
        );
        let changed = CsvMapping {
            payee: None,
            note: Some(2),
            ..mapping
        };
        assert_ne!(
            digest,
            super::csv_preview_digest("source", path, "account", &changed).unwrap()
        );
    }

    /// Сервер на один ответ вместо cbr.ru (из тестовой среды сайт ЦБ недоступен).
    fn serve_once(status: &str, body: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = s.read(&mut buf);
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(body).unwrap();
        });
        format!("http://{addr}/scripts/XML_daily.asp")
    }

    #[test]
    fn fetch_returns_body_and_explains_errors() {
        let block_on = tauri::async_runtime::block_on;
        let url = serve_once("200 OK", b"<ValCurs/>");
        assert_eq!(block_on(super::fetch_cbr(&url)).unwrap(), b"<ValCurs/>");

        let url = serve_once("503 Service Unavailable", b"");
        let err = block_on(super::fetch_cbr(&url)).unwrap_err();
        assert!(err.contains("ошибкой 503"), "{err}");

        // Порт, который никто не слушает: как будто нет интернета.
        let free = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let err = block_on(super::fetch_cbr(&format!("http://{free}/"))).unwrap_err();
        assert!(err.starts_with("Нет связи с сайтом ЦБ РФ"), "{err}");
    }

    #[test]
    fn updater_explains_interrupted_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || drop(listener.accept().unwrap()));
        let _ = rustls::crypto::ring::default_provider().install_default();
        let error = tauri::async_runtime::block_on(async {
            reqwest::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(3))
                .build()
                .unwrap()
                .get(format!("http://{address}/latest.json"))
                .send()
                .await
                .unwrap_err()
        });
        server.join().unwrap();
        assert_eq!(super::updater_error(error.into()),
            "Нет связи с сервером обновлений. Проверьте подключение к интернету и попробуйте ещё раз.");
    }

    #[test]
    fn updater_distinguishes_signature_failure_from_unavailable_release() {
        use tauri_plugin_updater::Error;

        for error in [
            Error::SignatureUtf8("invalid signature data".into()),
            Error::SignedVersionMismatch {
                signed: "1.0.0".into(),
                announced: "2.0.0".into(),
            },
        ] {
            assert_eq!(
                super::updater_error(error),
                "Подпись обновления не прошла проверку. Установка отменена."
            );
        }
        assert_eq!(
            super::updater_error(Error::ReleaseNotFound),
            "Сервер не предоставил сведения об обновлении. Попробуйте позже."
        );
    }

    #[test]
    fn updater_omits_private_details_from_unexpected_errors() {
        let error = std::io::Error::other("https://updates.example.invalid/?token=private");
        assert_eq!(
            super::updater_error(error.into()),
            "Не удалось завершить обновление. Попробуйте позже."
        );
    }
}

#[tauri::command(async)]
pub fn list_goals(state: State<AppState>) -> CmdResult<Vec<Goal>> {
    with_db(&state, |db| goals::list(db.conn(), &time::today_local()))
}

/// Р18: своё напоминание у долга (`None` — как в настройках, −1 — не напоминать).
#[tauri::command(async)]
pub fn debt_remind_days(state: State<AppState>, id: String) -> CmdResult<Option<i64>> {
    with_db(&state, |db| debts::remind_days(db.conn(), &id))
}

#[tauri::command(async)]
pub fn set_debt_remind_days(
    state: State<AppState>,
    id: String,
    days: Option<i64>,
) -> CmdResult<()> {
    with_undo(&state, "Напоминание по долгу", |c| {
        debts::set_remind_days(c, &id, days)
    })
}

/// Р25: закрепить заметку сверху.
#[tauri::command(async)]
pub fn set_note_pinned(state: State<AppState>, id: String, pinned: bool) -> CmdResult<()> {
    with_undo(
        &state,
        if pinned {
            "Закрепить заметку"
        } else {
            "Открепить заметку"
        },
        |c| notes::set_pinned(c, &id, pinned),
    )
}

/// Р25: отметить пункт списка дел в заметке.
#[tauri::command(async)]
pub fn toggle_note_check(state: State<AppState>, id: String, line: usize) -> CmdResult<()> {
    with_undo(&state, "Отметка в заметке", |c| {
        notes::toggle_check(c, &id, line)
    })
}

/// Р26: очередь целей по важности.
#[tauri::command(async)]
pub fn set_goal_priority(state: State<AppState>, ids: Vec<String>) -> CmdResult<()> {
    with_undo(&state, "Порядок целей", |c| {
        goals::set_priority(c, &ids)
    })
}

/// Р26: доля свободных денег для цели.
#[tauri::command(async)]
pub fn set_goal_share(state: State<AppState>, id: String, share_bp: Option<i64>) -> CmdResult<()> {
    with_undo(&state, "Доля цели", |c| {
        goals::set_share(c, &id, share_bp)
    })
}

/// Р26: подсказка, как разложить свободные деньги по целям. Без суммы — «Свободно до дохода».
#[tauri::command(async)]
pub fn goal_split(state: State<AppState>, total: Option<i64>) -> CmdResult<goals::Split> {
    with_db(&state, |db| {
        let today = time::today_local();
        let total = match total {
            Some(t) => t,
            None => budget_core::free_money::until_income(db.conn(), &today)?.free,
        };
        goals::split(db.conn(), &today, total)
    })
}

#[tauri::command(async)]
pub fn report_habits(
    state: State<AppState>,
    kind: String,
    from: String,
    to: String,
    fewer_visits: i64,
    small_limit: Option<i64>,
) -> CmdResult<habits::HabitsReport> {
    with_db(&state, |db| {
        habits::report(
            db.conn(),
            &kind,
            &from,
            &to,
            &time::today_local(),
            fewer_visits,
            small_limit,
        )
    })
}

#[tauri::command(async)]
pub fn balance_change(
    state: State<AppState>,
    from: String,
    to: String,
    account_ids: Option<Vec<String>>,
    view: Option<budget_core::balance_change::View>,
) -> CmdResult<budget_core::balance_change::Explanation> {
    with_db(&state, |db| {
        budget_core::balance_change::explain_view(
            db.conn(),
            &from,
            &to,
            account_ids.as_deref(),
            view,
        )
    })
}

#[tauri::command(async)]
pub fn account_forecast(
    state: State<AppState>,
    trial: Option<budget_core::free_money::TransferTrial>,
) -> CmdResult<budget_core::free_money::AccountForecast> {
    with_db(&state, |db| {
        budget_core::free_money::account_forecast(db.conn(), &time::today_local(), trial.as_ref())
    })
}

#[tauri::command(async)]
pub fn habit_goal(
    state: State<AppState>,
    category_id: Option<String>,
) -> CmdResult<Option<habits::goal::HabitGoal>> {
    with_db(&state, |db| {
        habits::goal::view(db.conn(), category_id.as_deref(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn start_habit_goal(
    state: State<AppState>,
    category_id: String,
    start: String,
    target: i64,
) -> CmdResult<()> {
    with_undo(&state, "Цель на четыре недели", |c| {
        habits::goal::start(c, &category_id, &start, target, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn finish_habit_goal(state: State<AppState>, id: String, cancel: bool) -> CmdResult<()> {
    with_undo(
        &state,
        "Завершение цели по привычке",
        |c| habits::goal::finish(c, &id, cancel, &time::today_local()),
    )
}

#[tauri::command(async)]
pub fn preview_habit_goal(
    state: State<AppState>,
    scope: habits::goal::Scope,
    replace_id: Option<String>,
) -> CmdResult<habits::goal::HabitGoal> {
    with_db(&state, |db| {
        habits::goal::preview(
            db.conn(),
            &scope,
            replace_id.as_deref(),
            &time::today_local(),
        )
    })
}

#[tauri::command(async)]
pub fn create_habit_goal(
    state: State<AppState>,
    scope: habits::goal::Scope,
    start: String,
    target: i64,
    replace_id: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Цель на четыре недели", |c| {
        habits::goal::create(
            c,
            &scope,
            &start,
            target,
            replace_id.as_deref(),
            &time::today_local(),
        )
    })
}

#[tauri::command(async)]
pub fn pause_habit_goal(
    state: State<AppState>,
    id: String,
    paused: bool,
    reason: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Пауза цели по привычке", |c| {
        habits::goal::pause(c, &id, paused, reason.as_deref(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn habit_goal_history(state: State<AppState>) -> CmdResult<Vec<habits::goal::HistoryEntry>> {
    with_db(&state, |db| habits::goal::history(db.conn()))
}

#[tauri::command(async)]
pub fn preview_purchase(
    state: State<AppState>,
    amount: Option<i64>,
    base_currency: Option<String>,
    options: Option<budget_core::free_money::PurchaseOptions>,
) -> CmdResult<budget_core::free_money::PurchasePreview> {
    with_db(&state, |db| {
        budget_core::free_money::preview_card_purchase(
            db.conn(),
            &time::today_local(),
            amount,
            base_currency.as_deref(),
            options.as_ref(),
        )
    })
}

/// «Свободно до дохода» на сегодня (0.27).
#[tauri::command(async)]
pub fn free_until_income(state: State<AppState>) -> CmdResult<budget_core::free_money::FreeMoney> {
    with_db(&state, |db| {
        budget_core::free_money::until_income(db.conn(), &time::today_local())
    })
}

/// Отложено в резервы по счетам: id счёта → сумма в валюте счёта.
#[tauri::command(async)]
pub fn account_reserves(
    state: State<AppState>,
) -> CmdResult<std::collections::HashMap<String, i64>> {
    with_db(&state, |db| {
        Ok(goals::reserves_by_account(db.conn())?.into_iter().collect())
    })
}

#[tauri::command(async)]
pub fn create_goal(
    state: State<AppState>,
    input: GoalInput,
    share_bp: Option<i64>,
    funding: Option<goals::FundingInput>,
) -> CmdResult<String> {
    // Цель, доля и режим пополнения — один шаг отмены.
    with_undo(&state, "Новая цель", |c| {
        goals::save_with_options(c, None, &input, share_bp.map(Some), funding.as_ref())
    })
}

#[tauri::command(async)]
pub fn update_goal(
    state: State<AppState>,
    id: String,
    input: GoalInput,
    share_bp: Option<i64>,
    with_share: Option<bool>,
    funding: Option<goals::FundingInput>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение цели", |c| {
        let share = (with_share == Some(true)).then_some(share_bp);
        goals::save_with_options(c, Some(id.as_str()), &input, share, funding.as_ref()).map(|_| ())
    })
}

#[tauri::command(async)]
pub fn delete_goal(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Удаление цели", |c| {
        goals::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn goal_deposit(
    state: State<AppState>,
    id: String,
    date: String,
    amount: i64,
) -> CmdResult<()> {
    with_undo(&state, "Пополнение цели", |c| {
        goals::deposit(c, &id, &date, amount)
    })
}

#[tauri::command(async)]
pub fn list_subscriptions(state: State<AppState>) -> CmdResult<SubscriptionsReport> {
    with_db(&state, |db| {
        subscriptions::list(db.conn(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn set_subscription_state(
    state: State<AppState>,
    key: String,
    currency_code: String,
    status: String,
) -> CmdResult<()> {
    with_undo(&state, "Статус подписки", |c| {
        subscriptions::set_state(c, &key, &currency_code, &status, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn hide_subscription(
    state: State<AppState>,
    key: String,
    hide: bool,
    currency_code: Option<String>,
) -> CmdResult<()> {
    with_undo(
        &state,
        if hide {
            "Скрыть подписку"
        } else {
            "Вернуть подписку"
        },
        |c| match currency_code.as_deref() {
            Some(code) => subscriptions::set_series_hidden(c, &key, code, hide),
            None => subscriptions::set_hidden(c, &key, hide),
        },
    )
}

#[tauri::command(async)]
pub fn year_review(state: State<AppState>, year: i32) -> CmdResult<YearReview> {
    with_db(&state, |db| {
        year::review(db.conn(), year, &time::today_local())
    })
}

#[tauri::command(async)]
pub fn global_search(state: State<AppState>, query: String) -> CmdResult<Vec<Hit>> {
    with_db(&state, |db| search::find(db.conn(), &query))
}

/// Папка автоимпорта: выбранная в Настройках или «Загрузки».
#[tauri::command(async)]
pub fn auto_import_dir(app: AppHandle) -> CmdResult<String> {
    crate::background::import_dir(&app)
        .map(|p| p.to_string_lossy().to_string())
        .ok_or_else(|| "не найдена папка «Загрузки»: выберите папку в Настройках".to_string())
}

/// Проверить папку сейчас (кнопка в Настройках).
#[tauri::command(async)]
pub fn auto_import_now(app: AppHandle, state: State<AppState>) -> CmdResult<ScanResult> {
    let generation = state.budget_generation.load(Ordering::SeqCst);
    let dir = auto_import_dir(app)?;
    with_db(&state, |db| {
        require_budget(&state, generation)?;
        auto_import::scan(db.conn_mut(), Path::new(&dir))
    })
}

// --- 0.16 «Быстрые победы» ---

/// Новая операция вместе с «Учитывать по месяцам» и тегами (одна отмена).
#[tauri::command(async)]
pub fn create_transaction_full(
    state: State<AppState>,
    input: TxnInput,
    event_id: Option<String>,
    extra: TxnExtra,
    reminder: Option<reminders::PaymentCreation>,
) -> CmdResult<String> {
    with_undo(&state, "Новая операция", |c| {
        save_with_reminder(c, reminder.as_ref(), |tx| {
            let id = transactions::create_with_in(tx, &input, &extra)?;
            if let Some(e) = event_id.as_deref() {
                events::assign(tx, Some(e), std::slice::from_ref(&id))?;
            }
            let linked_id = reminder.is_some().then(|| id.clone());
            Ok((id, linked_id))
        })
    })
}

#[tauri::command(async)]
pub fn update_transaction_full(
    state: State<AppState>,
    id: String,
    input: TxnInput,
    extra: TxnExtra,
    event_change: Option<transactions::EventChange>,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение операции", |c| {
        edits::confirm(
            c,
            "update_transaction_full",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination {
                date: Some(&input.date),
                account: Some(&input.account_id),
                to: input.to_account_id.as_deref(),
            },
            confirmed_revision.as_deref(),
        )?;

        transactions::update_with_event(c, &id, &input, &extra, event_change.as_ref())
    })
}

#[tauri::command(async)]
pub fn set_transaction_spread(
    state: State<AppState>,
    id: String,
    months: Option<i64>,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Учитывать по месяцам", |c| {
        edits::confirm(
            c,
            "set_transaction_spread",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        transactions::set_spread(c, &id, months)
    })
}

#[tauri::command(async)]
pub fn sum_selected(state: State<AppState>, ids: Vec<String>) -> CmdResult<Sums> {
    with_db(&state, |db| transactions::sum_ids(db.conn(), &ids))
}

#[tauri::command(async)]
pub fn bank_sums(
    state: State<AppState>,
    filter: Filter,
    include_transfers: bool,
    daily: Option<bool>,
) -> CmdResult<budget_core::bank_analytics::BankSums> {
    with_db(&state, |db| {
        bank_analytics::journal_sums(
            db.conn(),
            &filter,
            include_transfers,
            daily.unwrap_or(false),
        )
    })
}

#[tauri::command(async)]
pub fn sum_filtered(
    state: State<AppState>,
    filter: Filter,
    include_own_transfers: Option<bool>,
    daily: Option<bool>,
) -> CmdResult<Sums> {
    with_db(&state, |db| {
        transactions::journal_sums(
            db.conn(),
            &filter,
            include_own_transfers.unwrap_or(false),
            daily.unwrap_or(false),
        )
    })
}

#[tauri::command(async)]
pub fn bulk_set_category(
    state: State<AppState>,
    ids: Vec<String>,
    category_id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<BulkResult> {
    with_undo(&state, "Категория у выбранных", |c| {
        edits::confirm(
            c,
            "bulk_set_category",
            Selection::Rows(&ids),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        bulk::set_category(c, &ids, &category_id)
    })
}

#[tauri::command(async)]
pub fn bulk_set_payee(
    state: State<AppState>,
    ids: Vec<String>,
    payee: Option<String>,
    confirmed_revision: Option<String>,
) -> CmdResult<BulkResult> {
    with_undo(&state, "Получатель у выбранных", |c| {
        edits::confirm(
            c,
            "bulk_set_payee",
            Selection::Rows(&ids),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        bulk::set_payee(c, &ids, payee.as_deref())
    })
}

#[tauri::command(async)]
pub fn bulk_set_account(
    state: State<AppState>,
    ids: Vec<String>,
    account_id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<BulkResult> {
    with_undo(&state, "Счёт у выбранных", |c| {
        edits::confirm(
            c,
            "bulk_set_account",
            Selection::Rows(&ids),
            Destination {
                account: Some(&account_id),
                ..Default::default()
            },
            confirmed_revision.as_deref(),
        )?;

        bulk::set_account(c, &ids, &account_id)
    })
}

#[tauri::command(async)]
pub fn bulk_tag(
    state: State<AppState>,
    ids: Vec<String>,
    tag: String,
    add: bool,
    confirmed_revision: Option<String>,
) -> CmdResult<BulkResult> {
    let label = if add {
        "Тег выбранным"
    } else {
        "Снять тег"
    };
    with_undo(&state, label, |c| {
        edits::confirm(
            c,
            "bulk_tag",
            Selection::Rows(&ids),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;
        bulk::tag(c, &ids, &tag, add)
    })
}

#[tauri::command(async)]
pub fn bulk_receipt_extra(state: State<AppState>, ids: Vec<String>) -> CmdResult<usize> {
    with_db(&state, |db| bulk::receipt_extra(db.conn(), &ids))
}

#[tauri::command(async)]
pub fn bulk_delete(
    state: State<AppState>,
    ids: Vec<String>,
    confirmed_revision: Option<String>,
) -> CmdResult<BulkResult> {
    with_undo(&state, "Удаление выбранных", |c| {
        edits::confirm(
            c,
            "bulk_delete",
            Selection::Rows(&ids),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        bulk::delete(c, &ids)
    })
}

#[tauri::command(async)]
pub fn create_receipt(
    state: State<AppState>,
    input: ReceiptInput,
    reminder: Option<reminders::PaymentCreation>,
) -> CmdResult<String> {
    with_undo(&state, "Разбитый чек", |c| {
        save_with_reminder(c, reminder.as_ref(), |tx| {
            let (split, anchor) = receipts::create_with_anchor_in(tx, &input)?;
            Ok((split, Some(anchor)))
        })
    })
}

#[tauri::command(async)]
pub fn update_receipt(
    state: State<AppState>,
    split_id: String,
    input: ReceiptInput,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение чека", |c| {
        edits::confirm(
            c,
            "update_receipt",
            Selection::Rows(std::slice::from_ref(&split_id)),
            Destination {
                date: Some(&input.date),
                account: Some(&input.account_id),
                to: None,
            },
            confirmed_revision.as_deref(),
        )?;

        receipts::update(c, &split_id, &input)
    })
}

#[tauri::command(async)]
pub fn delete_receipt(
    state: State<AppState>,
    split_id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Удаление чека", |c| {
        edits::confirm(
            c,
            "delete_receipt",
            Selection::Rows(std::slice::from_ref(&split_id)),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        receipts::delete(c, &split_id)
    })
}

#[tauri::command(async)]
pub fn transaction_history(
    state: State<AppState>,
    id: String,
    split_id: Option<String>,
) -> CmdResult<budget_core::history::TxnHistory> {
    with_db(&state, |db| {
        budget_core::history::get(db.conn(), &id, split_id.as_deref())
    })
}

#[tauri::command(async)]
pub fn get_receipt(state: State<AppState>, split_id: String) -> CmdResult<Receipt> {
    with_db(&state, |db| receipts::get(db.conn(), &split_id))
}

#[tauri::command(async)]
pub fn list_tags(state: State<AppState>) -> CmdResult<Vec<Tag>> {
    with_db(&state, |db| tags::list(db.conn()))
}

#[tauri::command(async)]
pub fn set_transaction_tags(
    state: State<AppState>,
    id: String,
    tags: Vec<String>,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Теги операции", |c| {
        edits::confirm(
            c,
            "set_transaction_tags",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        budget_core::tags::edit_for(c, &id, &tags, None)
    })
}

#[tauri::command(async)]
pub fn rename_tag(state: State<AppState>, id: String, name: String) -> CmdResult<()> {
    with_undo(&state, "Переименование тега", |c| {
        tags::rename(c, &id, &name)
    })
}

#[tauri::command(async)]
pub fn merge_tags(
    state: State<AppState>,
    from: String,
    into: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Объединение тегов", |c| {
        edits::confirm(
            c,
            "merge_tags",
            Selection::Tag(&from),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        tags::merge(c, &from, &into)
    })
}

#[tauri::command(async)]
pub fn delete_tag(
    state: State<AppState>,
    id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Удаление тега", |c| {
        edits::confirm(
            c,
            "delete_tag",
            Selection::Tag(&id),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        tags::delete(c, &id)
    })
}

#[tauri::command(async)]
pub fn report_by_tag(
    state: State<AppState>,
    tag_id: String,
    from: String,
    to: String,
) -> CmdResult<TagReport> {
    with_db(&state, |db| tags::report(db.conn(), &tag_id, &from, &to))
}

/// Сравнение с обычным: месяц `month` (текущий — по сегодня).
#[tauri::command(async)]
pub fn spending_vs_usual(state: State<AppState>, month: String) -> CmdResult<UsualReport> {
    with_db(&state, |db| {
        usual::compare(db.conn(), &month, &time::today_local())
    })
}

/// Карточка «Проверьте» за последние 30 дней.
#[tauri::command(async)]
pub fn list_checks(state: State<AppState>) -> CmdResult<Vec<Check>> {
    with_db(&state, |db| checks::list(db.conn(), &time::today_local()))
}

/// Предупреждения бюджета, которые сейчас в силе: с причиной и периодом.
#[tauri::command(async)]
pub fn budget_warnings(state: State<AppState>) -> CmdResult<Vec<budget_alerts::Alert>> {
    with_db(&state, |db| {
        budget_alerts::active(db.conn(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn dismiss_check(state: State<AppState>, key: String) -> CmdResult<()> {
    with_undo(&state, "Всё в порядке", |c| {
        checks::dismiss(c, &key)
    })
}

/// «Удалить второй» у дубля; отменяется Ctrl+Z.
#[tauri::command(async)]
pub fn delete_duplicate(
    state: State<AppState>,
    second_id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Удаление дубля", |c| {
        edits::confirm(
            c,
            "delete_duplicate",
            Selection::Rows(std::slice::from_ref(&second_id)),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        checks::delete_second(c, &second_id)
    })
}

/// Чистые активы по месяцам: `months` последних месяцев или всё время (`None`).
#[tauri::command(async)]
pub fn net_worth_history(state: State<AppState>, months: Option<u32>) -> CmdResult<NwHistory> {
    with_db(&state, |db| {
        net_worth::history(db.conn(), &time::today_local(), months)
    })
}

// --- 0.22 «Понятные цифры» ---

/// Из чего сложился общий баланс.
#[tauri::command(async)]
pub fn explain_balance(state: State<AppState>, on: String) -> CmdResult<BalanceExplain> {
    with_db(&state, |db| explain::balance(db.conn(), &on))
}

/// Доходы или расходы периода по категориям и что не вошло.
#[tauri::command(async)]
pub fn explain_period(
    state: State<AppState>,
    from: String,
    to: String,
    kind: String,
) -> CmdResult<PeriodExplain> {
    with_db(&state, |db| explain::period(db.conn(), &from, &to, &kind))
}

#[tauri::command(async)]
pub fn import_history(state: State<AppState>) -> CmdResult<Vec<Batch>> {
    with_db(&state, |db| import_log::history(db.conn(), 100))
}

/// Отменить импорт целиком (Ctrl+Z возвращает его).
#[tauri::command(async)]
pub fn import_undo(
    state: State<AppState>,
    id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<usize> {
    with_undo(&state, "Отмена импорта", |c| {
        import_log::undo_checked(c, &id, confirmed_revision.as_deref())
    })
}

#[tauri::command(async)]
pub fn import_refund_choices(
    state: State<AppState>,
) -> CmdResult<Vec<budget_core::bank_import::late_refunds::Choice>> {
    with_db(&state, |db| {
        budget_core::bank_import::late_refunds::choices(db.conn())
    })
}

#[tauri::command(async)]
pub fn import_resolve_refund(
    state: State<AppState>,
    credit_id: String,
    purchase_id: Option<String>,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(
        &state,
        "Уточнить возврат из выписки",
        |c| {
            edits::confirm(
                c,
                "import_resolve_refund",
                Selection::Rows(std::slice::from_ref(&credit_id)),
                Destination::default(),
                confirmed_revision.as_deref(),
            )?;
            budget_core::bank_import::late_refunds::resolve(c, &credit_id, purchase_id.as_deref())
        },
    )
}

#[tauri::command(async)]
pub fn import_suggestions(state: State<AppState>) -> CmdResult<Vec<Suggestion>> {
    with_db(&state, |db| import_log::suggestions(db.conn()))
}

#[tauri::command(async)]
pub fn import_accept(
    state: State<AppState>,
    id: String,
    confirmed_revision: Option<String>,
) -> CmdResult<String> {
    with_undo(&state, "Связать с выпиской", |c| {
        edits::confirm(
            c,
            "import_accept",
            Selection::Match(&id),
            Destination::default(),
            confirmed_revision.as_deref(),
        )?;

        let tx = c.transaction()?;
        let kept = import_log::accept(&tx, &id)?;
        tx.commit()?;
        Ok(kept)
    })
}

#[tauri::command(async)]
pub fn import_reject(state: State<AppState>, id: String) -> CmdResult<()> {
    with_undo(&state, "Это разные операции", |c| {
        import_log::reject(c, &id)
    })
}

// 0.29 «Возвраты и итоги месяца».

#[tauri::command(async)]
pub fn refund_info(
    state: State<AppState>,
    of: String,
    except: Option<String>,
) -> CmdResult<RefundInfo> {
    with_db(&state, |db| {
        refunds::info(db.conn(), &of, except.as_deref())
    })
}

#[tauri::command(async)]
pub fn create_refund(state: State<AppState>, input: RefundInput) -> CmdResult<String> {
    with_undo(&state, "Возврат", |c| refunds::create(c, &input))
}

#[tauri::command(async)]
pub fn update_refund(
    state: State<AppState>,
    id: String,
    input: RefundInput,
    confirmed_revision: Option<String>,
) -> CmdResult<()> {
    with_undo(&state, "Изменение возврата", |c| {
        edits::confirm(
            c,
            "update_refund",
            Selection::Rows(std::slice::from_ref(&id)),
            Destination {
                date: Some(&input.date),
                account: input.account_id.as_deref(),
                to: None,
            },
            confirmed_revision.as_deref(),
        )?;

        refunds::update(c, &id, &input)
    })
}

#[tauri::command(async)]
pub fn month_review(
    state: State<AppState>,
    month: String,
    account_ids: Option<Vec<String>>,
) -> CmdResult<MonthReview> {
    with_db(&state, |db| {
        let today = time::today_local();
        if let Err(e) = month_review::remember_forecast(db.conn(), &today) {
            eprintln!("прогноз месяца не запомнен: {e}");
        }
        month_review::get_for_accounts(db.conn(), &month, &today, account_ids.as_deref())
    })
}

#[tauri::command(async)]
pub fn suggested_month_review(state: State<AppState>) -> CmdResult<Option<String>> {
    with_db(&state, |db| {
        month_review::suggested(db.conn(), &time::today_local())
    })
}

#[tauri::command(async)]
pub fn close_month(
    state: State<AppState>,
    month: String,
    note: Option<String>,
    account_ids: Option<Vec<String>>,
) -> CmdResult<()> {
    with_undo(&state, "Месяц завершён", |c| {
        month_review::close_for_accounts(
            c,
            &month,
            &time::today_local(),
            note.as_deref(),
            account_ids.as_deref(),
        )
    })
}

#[tauri::command(async)]
pub fn reopen_month(state: State<AppState>, month: String) -> CmdResult<()> {
    with_undo(&state, "Месяц снова открыт", |c| {
        month_review::reopen(c, &month)
    })
}
