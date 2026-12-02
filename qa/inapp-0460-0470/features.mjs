import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const byTest = name => '[data-testid="' + name + '"]';
const uid = n => '019a0000-0000-7000-8000-' + String(n).padStart(12, '0');
const expectedIds = [101, 102, 103, 104, 105, 106, 107].map(uid);
const scopes = [
  { name: 'Все счета', ids: expectedIds, net: [123456, 47039], gross: [253456, 177039], own: 2 },
  { name: 'Учебная карта Рубин', account: uid(1), ids: expectedIds.slice(0, 5), net: [123456, 20000], gross: [123456, 150000], own: 2 },
  { name: 'Учебные наличные', account: uid(2), ids: [uid(105), uid(106)], net: [0, 6789], gross: [40000, 6789], own: 1 },
  { name: 'Учебный доллар', account: uid(3), ids: [uid(104), uid(107)], net: [0, 20250], gross: [90000, 20250], own: 1 },
];
const appearances = [
  { name: 'Аптеки', id: uid(11), icon: 'pill', color: 'mint' },
  { name: 'Учебные услуги', id: uid(12), icon: 'book-open', color: 'violet' },
  { name: 'Учебные книги', id: uid(13), icon: 'tag', color: null },
];

// Считываем код, размеры SVG и действительный фон уже отрисованного компонента.
async function readIcons(browser, selector, nameSelector) {
  return browser.execute((selector, nameSelector) => Array.from(document.querySelectorAll(selector), row => {
    const label = row.dataset.name || row.querySelector(nameSelector)?.textContent.trim() || '';
    const mark = row.querySelector('[data-testid="cat-mark"]');
    const svg = mark?.querySelector('svg');
    const rect = svg?.getBoundingClientRect();
    return {
      label, icon: mark?.dataset.icon || null, color: mark?.dataset.color || null,
      width: rect?.width || 0, height: rect?.height || 0,
      background: mark ? getComputedStyle(mark).backgroundColor : null,
      visible: !!(mark && mark.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })),
    };
  }), selector, nameSelector);
}

function checkIcons(rows, hidden, journal) {
  for (const spec of appearances) {
    const matches = rows.filter(row => row.label.includes(spec.name));
    assert.equal(matches.length, journal && spec.id === uid(12) ? 2 : 1, 'Число строк категории ' + spec.name);
    for (const mark of matches) {
      const icon = hidden && spec.id === uid(13) ? null : spec.icon;
      assert.equal(mark.icon, icon, spec.name);
      assert.equal(mark.color, spec.color, spec.name);
      if (icon) {
        assert(mark.width > 0 && mark.height > 0 && mark.visible, 'Невидимый значок ' + spec.name);
        assert(mark.background && !['transparent', 'rgba(0, 0, 0, 0)'].includes(mark.background), 'Прозрачный фон ' + spec.name);
      } else {
        assert.equal(mark.width, 0);
      }
    }
  }
  const background = name => rows.find(r => r.label.includes(name)).background;
  assert.notEqual(background('Аптеки'), background('Учебные услуги'), 'Автоматический мятный и ручной фиолетовый различимы');
  if (journal) {
    const transfers = rows.filter(row => row.label === 'Перевод');
    assert.equal(transfers.length, 2);
    assert(transfers.every(r => r.icon === null), 'У переводов между счетами появился значок категории');
  }
}

export async function exercise({ phase, browser, cmd, helpers, evidence, report, event }) {
  assert(['features', 'reopen'].includes(phase));
  const reopened = phase === 'reopen';
  const before = JSON.parse(readFileSync(join(evidence, 'before.json'), 'utf8'));
  const { openSection, waitText, money, click } = helpers;
  const evidenceShot = name => browser.saveScreenshot(join(evidence, phase + '-' + name + '.png'));
  const ledger = async () => {
    const [accounts, page] = await Promise.all([
      cmd('list_accounts', { includeArchived: true }), cmd('list_transactions', { filter: {} }),
    ]);
    const balances = Object.fromEntries(accounts.map(a => [a.name, [a.currencyCode, a.balance]]));
    const journal = page.items.sort((left, right) => left.id.localeCompare(right.id));
    assert.deepEqual(balances, before.balances);
    assert.deepEqual(journal, before.journal, 'Поля и ID всех семи операций из 0.46.0');
    assert.deepEqual(journal.map(t => t.id), expectedIds);
    assert.equal(page.total, expectedIds.length);
    return { balances, ids: journal.map(t => t.id) };
  };
  const pressMode = async (testId, wanted) => {
    const button = browser.$(byTest(testId));
    await button.waitForClickable();
    if ((await button.getAttribute('aria-checked')) !== String(wanted)) await button.click();
    await browser.$(byTest(testId) + '[aria-checked="' + wanted + '"]').waitForExist();
  };
  const readAmount = async (id, cents) => {
    const value = (cents / 100).toLocaleString('ru-RU', { minimumFractionDigits: cents % 100 ? 2 : 0, maximumFractionDigits: 2 })
      .replaceAll('-', '−').replace(/\s/g, ' ');
    return waitText(browser, byTest(id), new RegExp('^\\+?' + money(value + ' ₽').source + '$'), 10000);
  };
  const journalIcons = async hidden => {
    const rows = await readIcons(browser, byTest('txn-row'), '.main');
    checkIcons(rows, hidden, true);
    event('Значки в строках журнала', { hidden, rows });
  };
  const categoryIcons = async hidden => {
    await browser.$(byTest('category-item') + '[data-name="Аптеки"] ' + byTest('cat-mark')).waitForDisplayed();
    const rows = await readIcons(browser, byTest('category-item'), '.name');
    checkIcons(rows, hidden, false);
    const categories = await cmd('list_categories', { includeArchived: true });
    const saved = appearances.map(s => {
      const { id, icon, color } = categories.find(c => c.id === s.id);
      return { id, icon, color };
    });
    assert.deepEqual(saved, [
      { id: uid(11), icon: null, color: null },
      { id: uid(12), icon: 'book-open', color: 'violet' },
      { id: uid(13), icon: hidden ? 'none' : null, color: null },
    ]);
    event('Значки в справочнике и сохранённые поля категорий', { hidden, rows, saved });
  };
  const enterJournal = async () => {
    await openSection(browser, 'Операции');
    await click(browser, 'Всё время', '//*[@data-testid="period"]');
  };
  const filterAccount = async account => {
    const filters = browser.$(byTest('filters-toggle'));
    if (await filters.getAttribute('aria-expanded') !== 'true') await filters.click();
    await browser.$('[name="filterAccount"]').selectByAttribute('value', account ?? '');
  };
  const journalMode = 'txn-include-own-transfers';
  const homeMode = 'home-include-own-transfers';
  const totalScope = scopes[0];

  await ledger();
  await openSection(browser, 'Главная');
  const settings = await cmd('get_settings');
  assert.equal(settings.home_show_transfer_turnover, reopened ? '1' : '0');
  await browser.$(byTest(homeMode) + '[aria-checked="' + reopened + '"]').waitForExist();
  const { today } = await cmd('app_info');
  const period = await cmd('month_of', { date: today });
  const hasFixture = period.start <= '2026-11-12' && period.end >= '2026-11-18';
  const net = hasFixture ? totalScope.net : [0, 0];
  const gross = hasFixture ? totalScope.gross : [0, 0];
  await readAmount('explain-income', net[0]);
  await readAmount('explain-expense', net[1]);
  await readAmount('explain-saldo', net[0] - net[1]);
  await pressMode(homeMode, true);
  await readAmount('home-flow-income', gross[0]);
  await readAmount('home-flow-expense', gross[1]);
  assert.equal((await cmd('get_settings')).home_show_transfer_turnover, '1');
  await evidenceShot('home-turnover');
  event('Главная: денежный результат, отдельные обороты и сохранённый режим', { period, net, gross, retainedFromPriorProcess: reopened });

  await openSection(browser, 'Категории');
  await categoryIcons(reopened);
  if (!reopened) {
    const item = browser.$(byTest('category-item') + '[data-name="Учебные книги"]');
    await item.$('button=Изменить').click();
    const dialog = browser.$('[role="dialog"]');
    await dialog.$(byTest('icon-pick') + ' [data-icon="none"]').click();
    await dialog.$(byTest('icon-pick') + ' [data-icon="none"][aria-pressed="true"]').waitForExist();
    assert.equal(await dialog.$(byTest('category-look-preview') + ' ' + byTest('cat-mark')).isExisting(), false);
    await dialog.$('button[type="submit"]').click();
    await dialog.waitForExist({ reverse: true });
    await item.$(byTest('cat-mark')).waitForExist({ reverse: true });
    await categoryIcons(true);
  }
  await evidenceShot('category-icons');

  await enterJournal();
  for (const scope of reopened ? [totalScope] : scopes) {
    await filterAccount(scope.account);
    let regularRows;
    for (const include of [false, true]) {
      await pressMode(journalMode, include);
      const [income, expense] = include ? scope.gross : scope.net;
      await waitText(browser, byTest('txn-count'), new RegExp('Показано ' + scope.ids.length + ' из ' + scope.ids.length + '\\b'));
      await readAmount('txn-flow-income', income);
      await readAmount('txn-flow-expense', expense);
      await readAmount('txn-flow-net', income - expense);
      const rows = await browser.execute(selector => [...document.querySelectorAll(selector)].map(r => r.innerText), byTest('txn-row'));
      assert.equal(rows.length, scope.ids.length);
      assert.equal(rows.filter(row => row.includes(' → ')).length, scope.own);
      if (!scope.account || scope.account === uid(1)) {
        assert(rows.some(row => row.includes('Перевод от учебного отправителя')));
        assert(rows.some(row => row.includes('Перевод учебному получателю')));
      }
      if (include) assert.deepEqual(rows, regularRows, 'Состав видимых строк при переключении');
      else regularRows = rows;
      const filter = scope.account ? { accountId: scope.account } : {};
      const [page, sums] = await Promise.all([cmd('list_transactions', { filter }), cmd('sum_filtered', { filter, includeOwnTransfers: include })]);
      assert.deepEqual(page.items.map(r => r.id).sort(), scope.ids);
      assert.deepEqual([sums.income, sums.expense, sums.total, sums.count], [income, expense, income - expense, scope.ids.length]);
      event('Журнал: сверка режима, видимых строк и ID', { account: scope.name, include, income, expense, net: sums.total, rows, ids: scope.ids });
      if (!scope.account && !include) await journalIcons(true);
      if ((!scope.account && !include) || (scope.account === uid(1) && include)) await evidenceShot(scope.account ? 'card-turnover' : 'journal-net');
    }
  }
  if (reopened) {
    const first = JSON.parse(readFileSync(join(evidence, 'features.json'), 'utf8'));
    assert.notEqual(first.pid, report.pid, 'Нужен новый процесс после полного закрытия');
  }
  event('Повторная сверка после работы с режимами и значками', { ...(await ledger()), passed: true });
}
