import assert from 'node:assert/strict';
import {join} from 'node:path';
import {readFileSync} from 'node:fs';

export async function exercise({phase,browser,cmd,helpers,evidence,report,event}) {
  const old=JSON.parse(readFileSync(join(evidence,'before.json'),'utf8'));
  const baseline=JSON.parse(readFileSync(join(evidence,'after.json'),'utf8'));
  const uid=n=>'019a0000-0000-7000-8000-'+String(n).padStart(12,'0');
  const {month}=await cmd('month_of',{date:'2026-11-13'});
  const totals=async(label,expense,excludedIds)=>{
    const [j,p,b,a,tx,accountTotal]=await Promise.all([cmd('sum_filtered',{filter:{}}),
      cmd('period_summary',{from:'2026-11-10',to:'2026-12-09'}),cmd('get_budget',{month}),
      cmd('list_accounts',{includeArchived:true}),cmd('list_transactions',{filter:{}}),cmd('totals',{date:'2026-11-18'})]);
    assert.deepEqual([j.count,tx.total,j.income,p.income,j.expense,p.expense,b.actualExpense,accountTotal.total],
      [7,7,123456,123456,expense,expense,expense,2536417]);
    const balances=Object.fromEntries(a.map(a=>[a.name,[a.currencyCode,a.balance]]));
    assert.deepEqual(balances,old.balances);
    const txs=tx.items.sort((a,b)=>a.id.localeCompare(b.id));
    assert.deepEqual(txs.filter(x=>x.spendingExcludedEffective).map(x=>x.id),excludedIds.map(uid));
    for(const [i,t] of txs.entries()) {
      const {spendingExcluded,spendingExcludedEffective,updatedAt,...core}=t;
      const {spendingExcluded:_e,spendingExcludedEffective:_ee,updatedAt:_updated,...before}=baseline.journal[i];
      assert.deepEqual(core,before);
    }
    event(label,{expense,income:j.income,count:tx.total,balances,budgetExpense:b.actualExpense,periodExpense:p.expense,excluded:excludedIds,month,rawTotalRubMinor:accountTotal.total});
  };
  const journal=async()=>{
    await helpers.openSection(browser,'Операции');
    await browser.$("button=Всё время").click();
  };
  const spend=()=>browser.$('//*[@data-testid="txn-row" and contains(., "Учебная мастерская")]//button[@aria-label="Учёт траты"]');
  const category=()=>browser.$('[data-testid="category-item"][data-name="Учебные покупки"]').$('button=Учёт расходов');
  const apply=async()=>{
    const button=browser.$('[data-testid="spending-rule-apply"]');await button.waitForClickable({timeout:8000});
    await button.click();await browser.$('[role="dialog"]').waitForExist({reverse:true});
  };
  const waitExpense=async(amount)=>helpers.waitText(browser,'[data-testid="sel-sum"]',helpers.money('расходы '+amount+' ₽'),10000);
  const flags=async(on)=>{
    const c=await cmd('list_categories',{includeArchived:true});
    const parent=c.find(c=>c.id===uid(11)), child=c.find(c=>c.id===uid(12));
    assert.deepEqual([parent.spendingExcluded,parent.spendingExcludedEffective,child.spendingExcluded,child.spendingExcludedEffective],
      [on,on,false,on]);
  };
  if(phase==='exclusions'){
    await totals('После перехода 32 → 33 все старые операции участвуют в расчёте',47039,[]);
    await flags(false);
    await journal();await spend().click();await apply();await waitExpense('270,39');
    await totals('Исключена покупка 234,56 ₽, возврат 34,56 ₽ следует за ней',27039,[102,103]);
    await browser.saveScreenshot(join(evidence,'excluded-purchase.png'));
    await spend().click();await apply();await waitExpense('470,39');await totals('Покупка и возврат возвращены в расходы',47039,[]);
    await helpers.openSection(browser,'Категории');await category().click();await apply();
    await flags(true);await totals('Родительская категория исключила дочернюю покупку и возврат, а также прямой расход 67,89 ₽',20250,[102,103,106]);
    await journal();await waitExpense('202,50');
    const toggle=browser.$('[data-testid="filters-toggle"]');
    if(await toggle.getAttribute('aria-expanded')!=='true') await toggle.click();
    await browser.$('[name="filterType"]').selectByAttribute('value','withoutTransfers');
    await helpers.waitText(browser,'[data-testid="sel-sum"]',/Найдено 5/);await waitExpense('202,50');
    assert.equal((await browser.$$('[data-testid="txn-row"]')).length,5);
    await new Promise(r=>setTimeout(r,350));
    await browser.saveScreenshot(join(evidence,'excluded-category-no-transfers.png'));
    event('Фильтр «Без переводов» показывает пять из семи записей, два внутренних перевода убраны, итог 202,50 ₽');
  }else{
    const prior=JSON.parse(readFileSync(join(evidence,'exclusions.json'),'utf8'));
    assert.notEqual(prior.pid,report.pid,'Открыт новый процесс после полного закрытия');
    await flags(true);await totals('После полного перезапуска правило категории сохранилось',20250,[102,103,106]);
    await helpers.openSection(browser,'Категории');await category().click();await apply();
    await flags(false);await totals('Пользователь вернул категорию в расходы, восстановлены все семь операций',47039,[]);
    await journal();await waitExpense('470,39');await new Promise(r=>setTimeout(r,350));
    await browser.saveScreenshot(join(evidence,'restored-journal.png'));
  }
  event('Проверка завершена',{passed:true});
}
