// Запуск настоящего окна приложения через tauri-driver (WebDriver) для сквозных тестов.
// Каждый вызов start() открывает приложение с чистой папкой данных.
import { createHash } from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { Key, remote } from "webdriverio";

const ROOT = resolve(import.meta.dirname, "..");
/** В Windows нет pkill/pgrep/xdotool: процессы ищем по командной строке через PowerShell. */
export const WIN = process.platform === "win32";
export const APP_BIN = process.env.PTREASURY_BIN ?? join(ROOT, WIN ? "target/debug/budget-app.exe" : "target/debug/budget-app");
/** Имя файла программы для копии рядом с переносной версией (в Windows с .exe). */
export const APP_FILE = basename(APP_BIN);

/** PID процессов (Windows), в командной строке которых есть `pattern`. */
function winPids(pattern) {
  const ps = "$p=$env:KAZNA_E2E_PATTERN; Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID -and $_.CommandLine -and $_.CommandLine.Replace([string][char]34, '').Contains($p) } | ForEach-Object { $_.ProcessId }";
  const r = spawnSync("powershell", ["-NoProfile", "-NonInteractive", "-Command", ps], {
    encoding: "utf8",
    env: { ...process.env, KAZNA_E2E_PATTERN: pattern },
  });
  return r.stdout.split(/\r?\n/).map((x) => x.trim()).filter(Boolean);
}

/** Программы прогона в Windows: всё, что может пережить сессию и помешать следующей. */
const WIN_IMAGES = ["tauri-driver.exe", "msedgedriver.exe", APP_FILE, "msedgewebview2.exe"];

/** Есть ли ещё процесс с таким именем файла (tasklist отвечает «INFO: No tasks…», если нет). */
function winRunning(image) {
  const r = spawnSync("tasklist", ["/FI", `IMAGENAME eq ${image}`, "/NH", "/FO", "CSV"], { encoding: "utf8" });
  return r.stdout.toLowerCase().includes(`"${image.toLowerCase()}"`);
}

/** Закрыть всё от прошлого запуска и дождаться, пока процессы исчезнут: живой
 *  tauri-driver держит порт 4444 (новая сессия попала бы в него), а WebView2 —
 *  свою папку, и тогда msedgedriver отвечает «DevToolsActivePort file doesn't exist». */
async function winCleanup() {
  // Only the driver spawned by this test owns the application/WebView children.
  // Never terminate processes by image name: other applications use WebView2.
  if (driver?.pid && driver.exitCode === null && driver.signalCode === null) {
    spawnSync("taskkill", ["/PID", String(driver.pid), "/T", "/F"]);
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}
/** Windows: запускается ли программа сама по себе (без WebDriver). Проверяется один раз;
 *  если она сразу закрывается, сессия всё равно не создастся — тесты падают сразу, а не по таймауту. */
const winProbes = new Map();
function winProbeApp(bin, env) {
  const key = resolve(bin).toLowerCase();
  if (winProbes.has(key)) return winProbes.get(key);
  // node --test запускает каждый файл в своём процессе. В рамках одного
  // последовательного прогона достаточно одного пробного запуска каждого EXE.
  const marker = env.KAZNA_E2E_PROBE_DIR &&
    join(env.KAZNA_E2E_PROBE_DIR, createHash("sha256").update(key).digest("hex") + ".ok");
  if (marker && existsSync(marker)) return null;
  const dir = mkdtempSync(join(tmpdir(), "p-treasury-probe-"));
  const r = spawnSync(bin, [`--data-dir=${dir}`], { encoding: "utf8", timeout: 15000, env });
  let winProbe = null;
  if (r.error?.code === "ETIMEDOUT") {
    console.error("# проверка запуска: программа работает 15 с — запускается нормально");
    if (marker) writeFileSync(marker, "", { flag: "wx" });
  } else {
    winProbe = `программа закрылась сама: код ${r.status}, сигнал ${r.signal}, ошибка ${r.error?.message ?? "нет"}; stdout: ${(r.stdout || "").slice(-2000)}; stderr: ${(r.stderr || "").slice(-4000)}`;
    console.error(`# проверка запуска: ${winProbe}`);
  }
  winProbes.set(key, winProbe);
  return winProbe;
}

/**
 * Windows: открывает ли WebView2 программы порт отладки по переменной
 * WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS — так его открывает msedgedriver. Если нет,
 * DevToolsActivePort не появляется и сессия не создаётся. Один раз за прогон.
 */
let winDevtools;
async function winProbeDevtools(bin, env) {
  if (winDevtools !== undefined) return winDevtools;
  const dir = mkdtempSync(join(tmpdir(), "p-treasury-devtools-"));
  const udf = mkdtempSync(join(tmpdir(), "p-treasury-wv2-"));
  const port = 9333;
  const child = spawn(bin, [`--data-dir=${dir}`, "--remote-debugging-port=0", "--test-type=webdriver"], {
    env: { ...env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`, WEBVIEW2_USER_DATA_FOLDER: udf },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let out = "";
  child.stdout.on("data", (d) => (out += d));
  child.stderr.on("data", (d) => (out += d));
  let exit = null;
  child.on("exit", (code) => (exit = code));
  let version = null;
  for (let i = 0; i < 40 && exit === null && !version; i++) {
    await new Promise((r) => setTimeout(r, 500));
    try {
      const r = await fetch(`http://127.0.0.1:${port}/json/version`);
      if (r.ok) version = (await r.json()).Browser ?? "есть";
    } catch {
      // порт ещё не открыт
    }
  }
  const list = (d) => {
    try {
      return readdirSync(d, { recursive: true }).filter((f) => /DevToolsActivePort|EBWebView$/.test(f)).join(", ") || "нет";
    } catch (e) {
      return e.message;
    }
  };
  winDevtools = `порт отладки ${version ? `открыт (${version})` : "не открылся за 20 с"}; программа ${exit === null ? "работает" : `закрылась, код ${exit}`}; DevToolsActivePort в папке WEBVIEW2_USER_DATA_FOLDER: ${list(udf)}; в папке данных: ${list(dir)}; в LOCALAPPDATA: ${list(join(process.env.LOCALAPPDATA ?? dir, "app.kazna.desktop"))}; вывод: ${out.slice(-1500)}`;
  console.error(`# проверка WebView2: ${winDevtools}`);
  if (exit === null) spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"]);
  return winDevtools;
}

/**
 * Windows: после первой неудачной сессии start() падает сразу, не тратя минуты
 * на таймауты, — и в других файлах тестов того же прогона (метка у общего родителя).
 */
function winFailureMark(bin) {
  const key = createHash("sha256").update(resolve(bin).toLowerCase()).digest("hex").slice(0, 16);
  return join(tmpdir(), `kazna-e2e-session-failed-${process.ppid}-${key}.txt`);
}

let driver;
const windowsSessions = new WeakMap();
let currentDir;
/** По этому образцу добивается процесс приложения после прогона. */
let killPattern;

export async function start(dataDir = mkdtempSync(join(tmpdir(), "p-treasury-e2e-")), { env = {}, bin = APP_BIN, args, homeDefaults = false, verboseDriver = true } = {}) {
  currentDir = dataDir;
  killPattern = args ? bin : `--data-dir=${dataDir}`;
  // Переменные окружения доходят до приложения через tauri-driver.
  // Курсы ЦБ грузятся сами раз в день: в тестах сайт ЦБ подменён закрытым портом,
  // чтобы настоящие курсы не меняли суммы (cbr.test.mjs ставит свой сервер).
  const cbr = { PTREASURY_CBR_URL: "http://127.0.0.1:9/scripts/XML_daily.asp", NO_PROXY: "127.0.0.1,localhost" };
  const wv2 = {};
  // Windows: msedgedriver напрямую (как его вызывает tauri-driver), с подробным журналом —
  // если сессия не создаётся, его хвост объясняет почему.
  const edgeLog = WIN && verboseDriver ? join(mkdtempSync(join(tmpdir(), "p-treasury-edgelog-")), "msedgedriver.log") : null;
  const appArgs = args ?? [`--data-dir=${dataDir}`];
  // WebKit хранит личное меню вне SQLite. У каждой учебной базы свой профиль,
  // который сохраняется при перезапуске той же базы.
  const webkitProfile = WIN ? {} : { XDG_DATA_HOME: join(dataDir, "xdg-data") };
  const open = async () => {
    if (WIN) await winCleanup();
    const childEnv = { ...process.env, ...cbr, ...wv2, ...webkitProfile, ...env };
    driver = WIN
      ? spawn("msedgedriver", ["--port=4444", ...(edgeLog ? ["--verbose", `--log-path=${edgeLog}`] : [])], { stdio: ["ignore", "ignore", "inherit"], env: childEnv })
      : spawn("tauri-driver", [], { stdio: ["ignore", "ignore", "inherit"], env: childEnv });
    await new Promise((r) => setTimeout(r, 1500));
    return remote({
      hostname: "127.0.0.1",
      port: 4444,
      logLevel: "error",
      capabilities: WIN
        ? // Классический WebDriver, как с tauri-driver в Linux: через BiDi скрипт
          // видел window.__TAURI_INTERNALS__ без invoke.
          { browserName: "webview2", "wdio:enforceWebDriverClassic": true, "ms:edgeOptions": { binary: bin, args: appArgs } }
        : // `args: []` — запуск без своей папки данных (переносная версия).
          { "tauri:options": { application: bin, args: appArgs } },
    });
  };
  const edgeTail = () => {
    if (!edgeLog) return "подробный журнал отключён для длительного замера";
    try {
      return readFileSync(edgeLog, "utf8").split(/\r?\n/).slice(-80).join("\n");
    } catch (e) {
      return `журнала нет: ${e.message}`;
    }
  };
  const failureMark = winFailureMark(bin);
  if (WIN && existsSync(failureMark)) {
    throw new Error(`сессия WebDriver для ${bin} не создаётся: ${readFileSync(failureMark, "utf8")}`);
  }
  if (WIN) {
    await winCleanup();
    const dead = winProbeApp(bin, { ...process.env, ...cbr, ...wv2, ...env });
    await winCleanup();
    if (dead) throw new Error(dead);
  }
  let browser;
  try {
    browser = await open();
  } catch (e) {
    if (!WIN) throw e;
    // Первый запуск WebView2 на чистой машине бывает дольше таймаута msedgedriver: одна повторная попытка.
    console.error(`# сессия не создана (${e.message}); процессы: ${WIN_IMAGES.filter(winRunning).join(", ") || "нет"}; журнал msedgedriver:\n${edgeTail()}`);
    await winCleanup();
    await winProbeDevtools(bin, { ...process.env, ...cbr, ...wv2, ...env });
    await winCleanup();
    try {
      writeFileSync(failureMark, e.message);
    } catch {
      // метка не обязательна
    }
    throw e;
  }
  // С 0.21 на Главной по умолчанию пять карточек. Старые сценарии проверяют все
  // карточки, поэтому включаем их (как у пользователя, который их включил);
  // `homeDefaults: true` оставляет Главную как после установки.
  if (WIN) windowsSessions.set(browser, { driver, bin: resolve(bin) });
  if (!homeDefaults) await showAllHomeCards(browser);
  return { browser, dataDir };
}

function nativeWindowCommand(browser, args = []) {
  const owner = windowsSessions.get(browser);
  if (!owner?.driver.pid || owner.driver.exitCode !== null || owner.driver.signalCode !== null) {
    throw new Error("Нет работающего драйвера, который запустил это окно Kazna.");
  }
  const result = spawnSync("powershell.exe", [
    "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "RemoteSigned", "-File", join(ROOT, "e2e/windows-window.ps1"),
    "-DriverId", String(owner.driver.pid), "-AppPath", owner.bin, ...args,
  ], { encoding: "utf8", timeout: 20000, windowsHide: true });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error((result.stderr || result.stdout).trim());
  return JSON.parse(result.stdout);
}

export async function getAppWindowSize(browser) {
  return WIN ? nativeWindowCommand(browser) : browser.getWindowSize();
}

export async function resizeAppWindow(browser, width, height) {
  if (!WIN) return browser.setWindowSize(width, height);
  return nativeWindowCommand(browser, ["-Width", String(width), "-Height", String(height)]);
}

export function minimizeTestWindow(browser, minimized) {
  return nativeWindowCommand(browser, ["-WindowState", minimized ? "Minimize" : "Restore"]);
}

export function testWindowMemory(browser) {
  return nativeWindowCommand(browser, ["-MeasureMemory"]);
}

/** Показать все карточки Главной (раскладка до 0.21: всё видно) и перезагрузить окно. */
export async function showAllHomeCards(browser) {
  await browser.waitUntil(() => browser.execute(() => document.readyState === "complete" && typeof window.__TAURI_INTERNALS__?.invoke === "function"), { timeout: 15000 });
  const ok = await browser.executeAsync((done) => {
    window.__TAURI_INTERNALS__
      .invoke("set_setting", { key: "home_layout", value: JSON.stringify({ order: [], hidden: [] }) })
      .then(() => done(true), () => done(false));
  });
  // База могла не открыться (сценарии ошибок): тогда тест сам увидит своё.
  if (ok) await browser.refresh();
}

export async function stop(browser) {
  try {
    await browser?.deleteSession();
  } finally {
    if (WIN) {
      // kill() в Windows не трогает дочерние процессы: msedgedriver и приложение
      // пережили бы прогон, а с 0.26 следующий запуск отдавался бы старой копии
      // (одна копия программы) — «session not created: DevToolsActivePort».

      await winCleanup();
      return;
    }
    driver?.kill();
    // Приложение сворачивается в трей при закрытии окна: добиваем процесс этого прогона.
    if (killPattern) spawnSync("pkill", ["-f", "--", killPattern]);
    // WebKitWebDriver иногда переживает сессию и держит порт: следующий запуск попал бы в старый процесс.
    spawnSync("pkill", ["-x", "WebKitWebDriver"]);
    await new Promise((r) => setTimeout(r, 300));
  }
}

/** PID приложения этого прогона (или null, если оно завершилось). */
export function appPid(dataDir = currentDir) {
  if (WIN) return winPids(`--data-dir=${dataDir}`)[0] ?? null;
  const r = spawnSync("pgrep", ["-f", "--", `--data-dir=${dataDir}`], { encoding: "utf8" });
  return r.stdout.trim().split("\n").filter(Boolean)[0] ?? null;
}

/** Закрыть окно кнопкой «×», как пользователь (WebDriver вместо этого убивает процесс). */
export function closeLikeUser(browser) {
  if (WIN) return nativeWindowCommand(browser, ["-CloseMain"]);
  const pid = appPid();
  if (!pid) throw new Error("приложение не запущено");
  const wins = spawnSync("xdotool", ["search", "--pid", pid], { encoding: "utf8" }).stdout.trim().split("\n").filter(Boolean);
  const r = spawnSync("python3", [join(ROOT, "e2e/wm_close.py"), ...wins], { encoding: "utf8" });
  if (r.status !== 0) throw new Error(`не удалось закрыть окно: ${r.stderr}`);
}

/** WebView2 может показать popover до события toggle и размещения меню под кнопкой. */
export async function clickMoreChoice(browser, item) {
  const trigger = await browser.$('[data-testid="nav-more"]');
  if (!(await item.isDisplayed())) await trigger.click();
  await browser.waitUntil(() => browser.execute((button, target) => {
    const menu = target.closest('[role="menu"]');
    return button.getAttribute("aria-expanded") === "true" && menu?.matches(":popover-open")
      && !!menu.style.top && !!menu.style.left;
  }, trigger, item), { timeout: 5000, interval: 50, timeoutMsg: "Меню «Ещё» не открылось под кнопкой" });
  await item.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
  await item.waitForStable({ timeout: 5000, interval: 50 });
  await item.waitForClickable({ timeout: 5000 });
  await item.click();
  await browser.waitUntil(async () => (await trigger.getAttribute("aria-expanded")) === "false",
    { timeout: 5000, interval: 50, timeoutMsg: "После выбора пункта меню «Ещё» осталось открытым" });
}

/** Старые версии показывали все разделы на панели. В новых часть находится в «Ещё». */
export async function clickSection(browser, title) {
  const item = await browser.$(`//nav//button[@aria-label="${title}" or normalize-space()="${title}"]`);
  if ((await item.getAttribute("role")) === "menuitem") return clickMoreChoice(browser, item);
  await item.click();
}

/** Нажать пункт меню по названию и дождаться раздела. */
export async function openSection(browser, title) {
  // Если предыдущий тест упал с открытым диалогом, закрываем его, чтобы не ронять следующие.
  if (await browser.$('[role="dialog"]').isExisting()) {
    await browser.keys("Escape");
    // Форма с введённым спрашивает «Закрыть без сохранения?» — закрываем.
    const ask = await browser.$('//*[@data-testid="unsaved-ask"]//button[normalize-space()="Закрыть"]');
    if (await ask.isExisting()) await ask.click();
  }
  await clickSection(browser, title);
  await browser.$(`//main//h1[normalize-space()="${title}"]`).waitForDisplayed({ timeout: 5000 });
}

/** Триггер нужен лишь в версиях с раскрывающимся меню темы. */
export async function selectTheme(browser, mode) {
  const trigger = await browser.$('button[data-testid="theme-switch"]');
  if (await trigger.isExisting() && (await trigger.getAttribute("aria-expanded")) !== "true") {
    await trigger.click();
  }
  const option = await browser.$(`[data-testid="theme-${mode}"]`);
  await option.waitForDisplayed();
  await option.click();
}

/** Открыть пользовательский вид по его имени в списке панели. */
export async function openSavedView(browser, name) {
  // После обновления страницы сначала ждём навигацию. До монтирования React
  // отсутствие «Ещё» нельзя считать признаком прежней версии.
  await browser.$('[data-testid="nav-more"], [data-testid="nav-views"]').waitForExist({ timeout: 10000 });
  const more = await browser.$('[data-testid="nav-more"]');
  if (await more.isExisting()) {
    await clickMoreChoice(browser, await browser.$('[data-testid="open-nav-views"]'));
    const dialog = await browser.$('[role="dialog"] [data-testid="nav-views"]');
    await dialog.waitForDisplayed();
    await dialog.$(`button=${name}`).click();
    return;
  }
  const views = await browser.$('[data-testid="nav-views"]');
  const trigger = await views.$('button[aria-haspopup="menu"]');
  await trigger.waitForDisplayed();
  await trigger.click();
  const menu = await views.$('[role="menu"]');
  await menu.waitForDisplayed();
  const item = await menu.$(`button=${name}`);
  await item.click();
}

/** Открыть рабочую тему настроек тем же путём, что и пользователь. */
export async function openSettings(browser, topic) {
  await openSection(browser, "Настройки");
  const tab = await browser.$(`[data-testid="settings-tab-${topic}"]`);
  await tab.waitForDisplayed({ timeout: 5000 });
  await clickControl(browser, tab, "Настройки · " + topic);
  await browser.waitUntil(async () => (await tab.getAttribute("aria-selected")) === "true");
}

export async function addHomeCard(browser, block) {
  await clickControl(browser, await browser.$('[data-testid="home-catalog-open"]'), "Добавить карточку");
  await clickControl(browser, await browser.$(`[role="dialog"] [data-add-block="${block}"]`), "Карточка " + block);
  await browser.$('[role="dialog"]').waitForExist({ reverse: true, timeout: 5000 });
}

export async function saveHomeEditor(browser) {
  await clickControl(browser, await browser.$('[data-testid="home-save"]'), "Сохранить Главную");
  await browser.$('[data-testid="home-customize"]').waitForDisplayed({ timeout: 5000 });
}

/** Поле по атрибуту name (в открытом диалоге, если он есть). */
export async function field(browser, name) {
  // Вложенная форма может содержать одноимённое поле. Ищем в верхнем диалоге
  // или на странице, если диалогов нет. Один поиск не удерживает старый диалог.
  return browser.$(`(//*[@role="dialog"])[last()]//*[@name="${name}"] | //*[@name="${name}" and not(//*[@role="dialog"])]`);
}

export async function fill(browser, name, value) {
  const el = await field(browser, name);
  await el.waitForDisplayed({ timeout: 5000 });
  const previous = await el.getValue();
  const replaceDigits = previous !== "" && /^[0-9]+$/.test(value);
  if (previous !== "") {
    await el.click();
    // При замене числа выделение и набор идут одной серией клавиш.
    // В WebKit отдельный elementSendKeys после Ctrl+A мог терять цифру.
    const keys = browser.action("key").down(Key.Ctrl).down("a").up("a").up(Key.Ctrl);
    if (value === "") keys.down(Key.Backspace).up(Key.Backspace);
    if (replaceDigits) {
      for (const digit of value) keys.down(digit).up(digit);
    }
    await keys.perform();
  }
  if (value !== "" && !replaceDigits) await el.addValue(value);
  const got = await el.getValue();
  if (got !== value) throw new Error(`Поле ${name}: было «${previous}», ожидалось «${value}», в поле «${got}»`);
}

export async function choose(browser, name, visibleText) {
  const el = await field(browser, name);
  await el.waitForDisplayed({ timeout: 5000 });
  await el.selectByVisibleText(visibleText);
}

/** После закрытия окна настроек поле может попасть под закреплённое меню. */
export async function selectValue(browser, el, value) {
  await el.waitForExist({ timeout: 5000 });
  await browser.execute(b => b.scrollIntoView({ block: "center", behavior: "instant" }), el);
  await el.waitForClickable({ timeout: 5000 }).catch(async e => {
    throw new Error(`Выбор недоступен: ${e.message}; ${await why(browser, el)}`);
  });
  await el.selectByAttribute("value", value);
}

/** Почему элемент не виден WebDriver: есть ли он, где он, что сверху, у кого из предков прозрачность. */
async function why(browser, el) {
  return browser
    .execute((b) => {
      if (!b) return "нет элемента";
      const r = b.getBoundingClientRect();
      const top = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
      const faded = [];
      for (let n = b; n && n.nodeType === 1; n = n.parentElement) {
        const cs = getComputedStyle(n);
        if (cs.opacity !== "1" || cs.visibility !== "visible" || cs.display === "none")
          faded.push(`${n.tagName}.${n.className}: op=${cs.opacity} vis=${cs.visibility} disp=${cs.display} anim=${cs.animationName}`);
      }
      return `rect=${Math.round(r.x)},${Math.round(r.y)},${Math.round(r.width)}x${Math.round(r.height)} win=${innerWidth}x${innerHeight}; text=«${(b.textContent || "").slice(0, 80)}»; сверху=${top?.outerHTML.slice(0, 160)}; предки=${faded.join(" | ")}`;
    }, el)
    .catch((e) => `диагностика не удалась: ${e.message}`);
}

/** Выбрать пункт по полной подписи без краевых отступов (они бывают у подкатегорий). */
export async function chooseLike(browser, name, text) {
  const el = await field(browser, name);
  await el.waitForDisplayed({ timeout: 5000 });
  const value = await browser.execute(
    (n, t) => {
      const sel = document.querySelector(`[role="dialog"] select[name="${n}"]`) ?? document.querySelector(`select[name="${n}"]`);
      return [...sel.options].find((o) => o.text.trim() === t)?.value ?? null;
    },
    name,
    text,
  );
  if (value === null) throw new Error(`В списке ${name} нет пункта «${text}»`);
  await el.selectByAttribute("value", value);
}

export async function click(browser, text, scope = "") {
  // С 0.30 часть кнопок лежит в меню: «+ Доход» и «Перевод» — в «+ Расход ▾» на Главной,
  // редкие отчёты — в «Ещё ▾». Если кнопки не видно, открываем подходящее меню.
  const menus = { "+ Доход": "add-menu-toggle", "Перевод": "add-menu-toggle" };
  for (const t of ["Курсовая разница", "Подписки", "Итоги года", "По тегу", "Чистые активы"]) menus[t] = "more-tabs-toggle";
  if (menus[text] && !(await browser.$(`${scope}//button[normalize-space()="${text}"]`).isExisting())) {
    const toggle = await browser.$(`[data-testid="${menus[text]}"]`);
    if ((await toggle.isExisting()) && (await toggle.getAttribute("aria-expanded")) !== "true") {
      await clickControl(browser, toggle, `Меню для «${text}»`);
    }
  }
  const el = await browser.$(`${scope}//button[normalize-space()="${text}"]`);
  await clickControl(browser, el, text);
}

/** Прокрутить к контролу и нажать его мышью, сохранив диагностику перекрытий. */
export async function clickControl(browser, el, label) {
  // Элемент ниже края окна WebKit не считает доступным, а внизу экрана его может закрыть
  // плашка «Отменить»: сначала ставим её в середину окна, потом ждём доступности.
  await el.waitForExist({ timeout: 5000 });
  await browser.execute((b) => {
    b.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
    // Внизу короткого экрана прокрутить некуда: плашку «Отменить» над кнопкой закрываем.
    const r = b.getBoundingClientRect();
    const top = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2);
    const bar = top?.closest('[data-testid="undo-bar"]');
    if (bar && !bar.contains(b)) bar.querySelector('button[aria-label="Закрыть"]')?.click();
  }, el);
  // Мышь к кнопке, как у пользователя: кнопки строки видны под мышкой, а прокрутка
  // выше могла увести строку из-под неё.
  await el.moveTo().catch(() => {});
  await el.waitForClickable({ timeout: 5000 }).catch(async (e) => {
    throw new Error(`«${label}» недоступно: ${e.message}; ${await why(browser, el)}`);
  });
  await el.click().catch(async (e) => {
    // Что оказалось поверх кнопки: так проще понять «click intercepted».
    const top = await browser
      .execute((b) => {
        const r = b.getBoundingClientRect();
        return document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)?.outerHTML.slice(0, 160);
      }, el)
      .catch(() => "");
    throw new Error(`«${label}»: ${e.message}${top ? `; сверху: ${top}` : ""}`);
  });
}

/** Нажать «Сохранить» в диалоге и дождаться, что он закрылся (или вернуть текст ошибки). */
export async function save(browser, button = "Сохранить") {
  await click(browser, button, '//*[@role="dialog"]');
  // Каждый раз ищем заново: сохранённая ссылка на закрывшийся диалог устаревает.
  const open = () => browser.$('[role="dialog"]').isExisting();
  await browser
    .waitUntil(async () => !(await open()) || (await browser.$('[role="alert"]').isExisting()), { timeout: 5000 })
    .catch(() => {});
  if (await open()) {
    const alert = await browser.$('[role="alert"]');
    const why = (await alert.isExisting()) ? await alert.getText() : `нет ошибки; в окне: ${(await browser.$('[role="dialog"]').getText()).slice(0, 400)}`;
    throw new Error(`Диалог не закрылся: ${why}`);
  }
}

export async function mainText(browser) {
  return browser.$("main").getText();
}

/** Раскрыть «Историю курсов» в Настройках (с 0.32 она свёрнута под действующими курсами). */
export async function rateHistory(browser) {
  const toggle = await browser.$('[data-testid="rates-history-toggle"]');
  await toggle.waitForExist({ timeout: 5000 });
  if ((await toggle.getAttribute("aria-expanded")) !== "true") await toggle.click();
  await (await browser.$('[data-testid="rates"]')).waitForExist({ timeout: 5000 });
}

/** Дождаться, пока текст элемента станет подходящим. */
export async function waitText(browser, selector, re, timeout = 5000) {
  let last = "";
  await browser
    .waitUntil(
      async () => {
        const el = await browser.$(selector);
        last = (await el.isExisting()) ? await el.getText() : "";
        // Ниже края окна WebKit отдаёт пустой текст: прокручиваем к элементу и читаем снова.
        if (!re.test(last) && (await el.isExisting())) {
          await browser.execute((b) => b.scrollIntoView({ block: "nearest", behavior: "instant" }), el);
          last = await el.getText();
        }
        return re.test(last);
      },
      { timeout },
    )
    .catch(async () => {
      const el = await browser.$(selector);
      const info = (await el.isExisting()) ? await why(browser, el) : "нет элемента";
      throw new Error(`Текст ${selector} не совпал с ${re}: «${last}»; ${info}`);
    });
  return last;
}

/** У подписей с overflow: hidden WebKit может вернуть пустой getText.
 * Читаем отрисованный текст после проверки видимости, не меняя фокус строки. */
export async function waitVisibleLabel(browser, selector, re) {
  await browser.waitUntil(async () => {
    const text = await browser.execute(s => {
      const el = document.querySelector(s);
      if (!el) return null;
      el.scrollIntoView({ block: "center", behavior: "instant" });
      const r = el.getBoundingClientRect();
      const visible = r.width > 0 && r.height > 0 && r.bottom > 0 && r.top < innerHeight &&
        r.right > 0 && r.left < innerWidth && el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
      return visible ? el.innerText : null;
    }, selector);
    return text !== null && re.test(text);
  }, { timeout: 5000, timeoutMsg: `Не видна подпись ${selector} · ${re}` });
}

/** Как waitText, но по textContent: WebKit не отдаёт через getText текст обрезаемых меток календаря. */
export async function waitContent(browser, selector, re, timeout = 5000) {
  let last = "";
  await browser
    .waitUntil(
      async () => {
        last = (await browser.execute((s) => document.querySelector(s)?.textContent ?? "", selector)) || "";
        return re.test(last);
      },
      { timeout },
    )
    .catch(() => {
      throw new Error(`Текст ${selector} не совпал с ${re}: «${last}»`);
    });
  return last;
}

/** Дождаться, пока элементов станет ровно `count` (список дорисовывается после клика). */
export async function waitCount(browser, selector, count, timeout = 5000) {
  let last = 0;
  await browser
    .waitUntil(
      async () => {
        last = await browser.execute((s) => document.querySelectorAll(s).length, selector);
        return last === count;
      },
      { timeout },
    )
    .catch(() => {
      throw new Error(`Элементов ${selector}: ${last}, ждали ${count}`);
    });
}

/** Пройти мастер первого запуска: rows = [{ name, type?, currency?, balance }]. */
export async function onboard(browser, rows, { categories = true } = {}) {
  await browser.$("//h1[normalize-space()='Основная валюта']").waitForDisplayed({ timeout: 15000 });
  await click(browser, "Далее");
  // В мастере два счёта по умолчанию: подгоняем их число под rows.
  for (let i = 2; i < rows.length; i++) await click(browser, "+ Добавить счёт");
  for (let i = rows.length; i < 2; i++) await (await browser.$$('button[aria-label="Убрать счёт"]'))[rows.length].click();
  for (const [i, r] of rows.entries()) {
    await fill(browser, `account-name-${i}`, r.name);
    if (r.type) await choose(browser, `account-type-${i}`, r.type);
    if (r.currency) await choose(browser, `account-currency-${i}`, r.currency);
    await fill(browser, `account-balance-${i}`, r.balance);
  }
  await click(browser, "Далее");
  if (!categories) await (await field(browser, "defaultCategories")).click();
  await click(browser, "Начать");
  await browser.$('//main//h1[normalize-space()="Главная"]').waitForDisplayed({ timeout: 10000 });
}

/** Регулярка для суммы вида «14 977,23 ₽»: пробелы в образце совпадают с любыми пробелами. */
export function money(text) {
  const escaped = text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(escaped.replace(/ /g, "[\\s\\u00A0]"));
}

/** Ввести дату в поле type=date так, чтобы React увидел изменение (WebKit не печатает в такие поля). */
export async function setDate(browser, name, value) {
  await browser.execute(
    (n, v) => {
      const el = document.querySelector(`[role="dialog"] [name="${n}"]`) ?? document.querySelector(`[name="${n}"]`);
      Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value").set.call(el, v);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    },
    name,
    value,
  );
}

/** Новый долг через форму расчёта (0.16): поля расчёта, затем «Записать заём» с кем и счётом.
 *  По умолчанию проценты «по месяцам» — так считались суммы в тестах до 0.16. */
export async function newDebt(browser, { counterparty, principal, rate, term, issueDate, firstPayment, account, lent = false, repayment, maturity, daily = false }) {
  await openSection(browser, "Займы и долги");
  await click(browser, "+ Новый долг");
  await browser.$('//main//h1[contains(., "Новый долг")]').waitForDisplayed({ timeout: 5000 });
  if (repayment) await choose(browser, "repayment", repayment);
  await fill(browser, "principal", principal);
  if (rate) await fill(browser, "rate", rate);
  if (term) {
    await choose(browser, "termUnit", "месяцев");
    await fill(browser, "term", term);
  }
  if (maturity) await setDate(browser, "maturity", maturity);
  if (issueDate) await setDate(browser, "issueDate", issueDate);
  if (firstPayment) await setDate(browser, "firstPayment", firstPayment);
  await click(browser, daily ? "по дням, как банк" : "по месяцам");
  await browser.$('[data-testid="loan-payment"]').waitForDisplayed({ timeout: 5000 });
  await click(browser, "Записать заём");
  if (lent) await click(browser, "Я дал в долг", '//*[@role="dialog"]');
  await fill(browser, "counterparty", counterparty);
  if (account) await choose(browser, "account", account);
}

/** Операции (0.29): счёт, категория, тип и тег — в панели «Фильтры». Открывает её, если закрыта. */
export async function openFilters(browser) {
  const toggle = await browser.$('[data-testid="filters-toggle"]');
  await toggle.waitForDisplayed({ timeout: 5000 });
  if ((await toggle.getAttribute("data-open")) !== "true") await toggle.click();
  await browser.$('[name="filterCategory"]').waitForDisplayed({ timeout: 5000 });
}

/** Форма операции (0.29): комментарий, теги, «по месяцам» и «с друзьями» — под строкой «Ещё». */
export async function openMore(browser) {
  const more = await browser.$('[role="dialog"] [data-testid="txn-more"]');
  if (await more.isExisting()) await more.click();
}
