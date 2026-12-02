import assert from 'node:assert/strict';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

export async function exercisePreview({ browser, cmd, helpers, evidence, scratch, event }) {
  const file = join(scratch, 'Учебные переводы.csv');
  const rows = [
    'Дата операции;Номер карты;Статус;Сумма платежа;Валюта платежа;Категория;Описание;Учёт в аналитике',
    '19.11.2026 12:00:00;*0001;OK;321,10;RUB;Переводы;Учебный отправитель;Нет',
    '19.11.2026 13:00:00;*0001;OK;-78,90;RUB;Переводы;Учебный получатель;Нет',
    '19.11.2026 14:00:00;*0001;OK;232,10;RUB;Пополнения;Учебное пополнение по СБП;Нет',
  ];
  writeFileSync(file, rows.join('\n'), 'utf8');
  const dialog = '//*[@role="dialog"]';
  const account = '019a0000-0000-7000-8000-000000000001';
  const other = '019a0000-0000-7000-8000-000000000002';
  const readKinds = () => browser.execute(() => [...document.querySelectorAll('[data-testid="import-row"]')].map(r =>
    ({ line: Number(r.cells[0].textContent), kind: r.cells[2].firstChild.textContent.trim(), error: r.dataset.error })));
  await helpers.openSettings(browser, 'data');
  await helpers.click(browser, 'Импорт выписки или CSV');
  await browser.execute(path => { window.__ptPick = [path]; }, file);
  await helpers.click(browser, 'Выбрать файл', dialog);
  await browser.$('[name="importAccount"]').selectByAttribute('value',account);
  const waitKinds = async expected => {
    await browser.waitUntil(async () => {
      const current = await readKinds();
      return current.length === expected.length && current.every((r,i) => r.kind === expected[i] && r.error === '0');
    }, {timeout:12000, timeoutMsg:'Не получены ожидаемые типы трёх банковских строк'});
    return readKinds();
  };
  const kinds = ['Доход','Расход','Доход'];
  const defaults = await waitKinds(kinds);
  const set = async value => {
    const selector = '[name="transfer-row-account"]';
    if (!await browser.$(selector).isExisting()) {
      await browser.$('button[aria-label="Уточнить перевод в строке '+defaults[2].line+'"]').click();
    }
    await browser.$(selector).selectByAttribute('value',value);
  };
  await set(other);
  const marked = await waitKinds(['Доход','Расход','Перевод']);
  await browser.saveScreenshot(join(evidence,'preview-one-own-transfer.png'));
  await set('as-income-expense');
  const reset = await waitKinds(kinds);
  assert.deepEqual(reset, defaults);
  await browser.$('[role="dialog"] button[aria-label="Закрыть"]').click();
  await browser.$('[role="dialog"]').waitForExist({reverse:true});
  const page = await cmd('list_transactions',{filter:{}});
  assert.equal(page.total,7);
  event('Предпросмотр вымышленной выписки: два платежа людям и ручная отметка одной строки. Файловый путь передан тестовым ответом, загрузка отменена', {defaults,marked,reset,remaining:page.total});
}
