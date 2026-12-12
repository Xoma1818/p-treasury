import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { execFileSync, spawn } from 'node:child_process';
import { readFileSync, mkdirSync, writeFileSync, existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, isAbsolute, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';

const [phase, exeName, evidenceName] = process.argv.slice(2);
assert(['before','after','detect-only'].includes(phase));
assert.equal(process.platform, 'win32');
assert(isAbsolute(exeName) && isAbsolute(evidenceName), 'Нужны абсолютные пути EXE и доказательств');
const detectOnly = phase === 'detect-only';
const old = phase === 'before' || detectOnly;

const exe = resolve(exeName), evidence = resolve(evidenceName);
const scratch = resolve(process.env.KAZNA_QA_SCRATCH || dirname(evidence));
if (!detectOnly) {
  assert.equal(process.env.GITHUB_ACTIONS, 'true');
  assert.equal(process.env.RUNNER_ENVIRONMENT, 'github-hosted');
  assert.ok(process.env.RUNNER_TEMP && scratch.toLowerCase().startsWith(resolve(process.env.RUNNER_TEMP).toLowerCase()+'\\'));
  assert.ok(!process.env.PTREASURY_DATA_DIR && !process.env.PTREASURY_UPDATE_URL, 'Штатные пути базы и публичного канала');
} else {
  assert.ok(process.env.PTREASURY_DATA_DIR && resolve(process.env.PTREASURY_DATA_DIR).startsWith(scratch));
  assert.ok(!process.env.PTREASURY_UPDATE_URL);
}
const dbPath = resolve(detectOnly ? process.env.PTREASURY_DATA_DIR : join(dirname(exe),'saves'),'budget.db');
const source = old && !detectOnly ? join(process.env.APPDATA,'app.kazna.desktop','budget.db') : dbPath;
assert.ok(existsSync(source), 'Учебный бюджет должен быть подготовлен');
mkdirSync(evidence, {recursive:true});
const helpers=await import(pathToFileURL(resolve('e2e/app.mjs')).href);
const { remote }=await import(pathToFileURL(createRequire(resolve('package.json')).resolve('webdriverio')).href);
const normalise=v=>resolve(v).toLowerCase();
const reportName=join(evidence,phase+'.json');
const report={phase,exe,sha256:createHash('sha256').update(readFileSync(exe)).digest('hex'),dbPath,events:[]};
function event(action,more={}){const mark={at:new Date().toISOString(),action,...more};report.events.push(mark);console.log(JSON.stringify(mark));writeFileSync(reportName,JSON.stringify(report,null,2));}
function appProcesses(){
  const script="$p=@(Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($env:KAZNA_QA_BIN)) -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $env:KAZNA_QA_BIN } | ForEach-Object { [PSCustomObject]@{ pid=$_.Id; hwnd=$_.MainWindowHandle.ToInt64() } }); ConvertTo-Json -InputObject $p -Compress";
  return JSON.parse(execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-Command',script],{encoding:'utf8',windowsHide:true,env:{...process.env,KAZNA_QA_BIN:exe}}).trim()||'[]');
}
const port=old?4452:phase==='after'?4453:phase==='features'?4454:4455;
const env={...process.env};
if(detectOnly) env.WEBVIEW2_USER_DATA_FOLDER=join(scratch,'webview');
const driver=spawn('msedgedriver.exe',['--port='+port],{env,windowsHide:true,stdio:'ignore'});
driver.on('error',e=>{report.driverError=e.message});
let browser, clicked=false;
try{
  const expiry=Date.now()+12000;
  let ready=false;
  do{
    try{const res=await fetch('http://127.0.0.1:'+port+'/status',{signal:AbortSignal.timeout(1000)});ready=res.ok;}
    catch{}
    if(!ready) await sleep(300);
  }while(!ready && Date.now()<expiry);
  assert(ready,'EdgeDriver не готов: '+(report.driverError||''));
  assert.deepEqual(appProcesses(),[], 'Перед запуском установленное приложение уже открыто');
  browser=await remote({hostname:'127.0.0.1',port,path:'/',logLevel:'error',connectionRetryCount:0,connectionRetryTimeout:45000,
    capabilities:{browserName:'webview2','wdio:enforceWebDriverClassic':true,'ms:edgeOptions':{binary:exe,detach:phase==='before',args:detectOnly?['--data-dir='+process.env.PTREASURY_DATA_DIR]:[]}}});
  async function cmd(name,args={}){
    const reply=await browser.executeAsync((name,args,done)=>window.__TAURI_INTERNALS__.invoke(name,args).then(value=>done({value}),e=>done({error:String(e)})),name,args);
    assert.equal(reply.error,undefined,name+': '+reply.error);return reply.value;
  }
  await browser.$('main h1').waitForDisplayed({timeout:25000});
  const [info,accounts,journal,settings]=await Promise.all([cmd('app_info'),cmd('list_accounts',{includeArchived:true}),cmd('list_transactions',{filter:{}}),cmd('get_settings')]);
  assert.equal(info.version,old?'0.51.0':'0.52.0');
  assert.equal(info.schemaVersion,old ? 39 : 41); assert.equal(normalise(info.dbPath),normalise(dbPath));
  assert.equal(info.portable,false); assert.equal(journal.total,7); assert.equal(settings.update_check,'0');
  const balances=Object.fromEntries(accounts.map(a=>[a.name,[a.currencyCode,a.balance]]));
  assert.deepEqual(balances,{'Учебная карта Рубин':['RUB',1973456],'Учебные наличные':['RUB',43211],'Учебный доллар':['USD',5775]});
  const period=await cmd('period_summary',{from:'2026-11-10',to:'2026-12-09'});
  assert.deepEqual([period.income,period.expense],[123456,47039]);
  const live=appProcesses(); assert.equal(live.length,1);
  Object.assign(report,{version:info.version,oldPid:old?live[0].pid:undefined,pid:live[0].pid,balances,journal:journal.items.sort((a,b)=>a.id.localeCompare(b.id)),settings,period:[period.income,period.expense]});
  if(!detectOnly) {
    assert.equal(info.besideApp,true);
    assert.equal(info.storageWarning??null,null);
    assert.equal(normalise(info.savesDir),normalise(join(dirname(exe),'saves')));
    assert.equal(normalise(info.backupsDir),normalise(join(dirname(exe),'backups')));
    assert.equal(Object.keys(settings).length,old ? 52 : 53);
    assert.equal(existsSync(dbPath),true);
  }
  if(!old) {
    const prior=JSON.parse(readFileSync(join(evidence,'before.json'),'utf8'));
    for (const key of ['balances','journal','period','dbPath']) assert.deepEqual(report[key],prior[key],key);
    const {bank_transfer_settings,...existing}=settings;
    assert.deepEqual(existing,prior.settings,'Все прежние настройки');
    assert.deepEqual(JSON.parse(bank_transfer_settings),{toOwnBank:true,toMarketplace:true,toPeople:true,fromOwnBank:true,fromPeople:true});
    event('Сохранились 52 настройки, добавлена одна настройка пяти групп переводов');
  }
  await helpers.openSection(browser,'Счета');
  for(const [name,amount] of Object.entries({'Учебная карта Рубин':'19 734,56','Учебные наличные':'432,11','Учебный доллар':'57,75'})){
    await helpers.waitText(browser,'[data-testid="account-row"][data-name="'+name+'"] td.num',helpers.money(amount));
  }
  await browser.saveScreenshot(join(evidence,phase+'-accounts.png'));
  event('Семь операций, три остатка и итоги бюджетного месяца проверены');
  if(!old){
    const roots={saves:join(dirname(exe),'saves'),backups:join(dirname(exe),'backups')};
    assert.equal(info.besideApp,true); assert.equal(info.storageWarning??null,null);
    for(const [name,path] of Object.entries(roots)) assert.equal(normalise(info[name+'Dir']),normalise(path));
    await helpers.openSettings(browser,'data');
    for(const [selector,path] of [['saves-dir',roots.saves],['vault-dir',roots.backups]]){
      const element=await browser.$('[data-testid="'+selector+'"]'); await element.waitForExist({timeout:15000});
      await browser.waitUntil(async()=>normalise(await element.getText())===normalise(path),{timeout:10000,timeoutMsg:selector});
    }
    await browser.$('[data-testid="saves-dir"]').scrollIntoView({block:'center'});
    await browser.saveScreenshot(join(evidence,'after-storage.png'));
    await helpers.click(browser,'Перенести данные с другого компьютера');
    await helpers.waitText(browser,'[data-testid="found-list"]',/Учебная копия/,20000);
    const detected=await cmd('vault_scan',{dirs:null});
    const previous=detected.find(file=>normalise(file.path).startsWith(normalise(join(roots.backups,'archive'))+'\\') && file.path.endsWith('Учебная копия.ptreasury'));
    const pre=detected.find(file=>normalise(file.path).startsWith(normalise(join(roots.backups,'system'))+'\\') && file.path.includes('before-app-update-'));
    assert.ok(previous && pre,'Должны найтись предыдущая и предустановочная копии в новом хранилище');
    for (const f of [previous,pre]) {assert.equal(f.accounts,3);assert.equal(f.transactions,7);}
    await browser.saveScreenshot(join(evidence,'after-found-copies.png'));
    await browser.keys('Escape');
    await browser.$('[data-testid="found-list"]').waitForExist({reverse:true,timeout:6000});
    report.storage={...roots,workingBudget:info.dbPath,archive:previous.path,safety:pre.path};
    event('В настройках видны обе папки, поиск предлагает прежнюю и предустановочную копии',report.storage);
  }
  await helpers.openSettings(browser,'about');
  const versionText=await helpers.waitText(browser,'.updates-installed',old?/0\.51\.0/:/0\.52\.0/,10000);
  await browser.saveScreenshot(join(evidence,phase+'-settings.png'));
  event('Настройки → О программе',{versionText});
  if(old) {
    const check=browser.$('//*[@data-testid="updates-card"]//button[normalize-space()="Проверить обновления"]');
    await check.waitForClickable({timeout:10000});await check.click();
    event('Нажата «Проверить обновления»');
    const offer=await helpers.waitText(browser,'[role="dialog"] [data-testid="update-version"]',/0\.52\.0[\s\S]*0\.51\.0/,60000);
    report.offeredVersion='0.52.0';
    event('Приложение предложило обновление',{offer});
    await browser.saveScreenshot(join(evidence,phase+'-offer.png'));
    if(!detectOnly) {
      await browser.$('//*[@role="dialog"]//button[normalize-space()="Позже"]').click();
      await browser.$('[role="dialog"] [data-testid="update-version"]').waitForExist({reverse:true, timeout:10000});
      assert((await cmd('app_info')).version === '0.51.0' && appProcesses()[0]?.pid === report.oldPid);
      event('«Позже» закрыло предложение, продолжает работать исходное окно');
      await check.click();
      await helpers.waitText(browser,'[role="dialog"] [data-testid="update-version"]',/0\.52\.0[\s\S]*0\.51\.0/,60000);
      event('Повторная проверка предложила ту же 0.52.0');
      const snapshot=join(scratch,'before.sqlite');
      execFileSync('python',[process.env.KAZNA_QA_FIXTURE || resolve('qa/inapp-0510-0520/fixture.py'),'snapshot',dbPath,snapshot],{stdio:'inherit',windowsHide:true});
      report.beforeSnapshot=snapshot;
      const action=browser.$('//*[@role="dialog"]//button[normalize-space()="Обновить"]');
      await action.waitForClickable({timeout:10000});
      event('Отправляется нажатие «Обновить»');
      await action.click();clicked=true;report.clicked=true;
      event('WebDriver подтвердил нажатие «Обновить»');
      // Не отправлять DELETE сессии и не завершать дерево с NSIS.
      const expiry=Date.now()+160000;
      let current=appProcesses();
      while(current.some(process=>process.pid===report.oldPid)&&Date.now()<expiry){
        try { const text=await browser.execute(()=>document.querySelector('[role="dialog"] [role="alert"]')?.textContent?.trim()); if(text){report.installError=text;break;} } catch {}
        await sleep(700);
        current=appProcesses();
      }
      assert(!report.installError,report.installError);
      assert(!current.some(process=>process.pid===report.oldPid),'Старая Kazna осталась открытой после нажатия «Обновить»');
      event('Старый процесс завершился',{oldPid:report.oldPid});
      // Оставляем родительский EdgeDriver живым, пока NSIS устанавливает и запускает Kazna.
      const windowDeadline=Date.now()+90000;
      while(!current.some(process=>process.pid!==report.oldPid&&process.hwnd!==0)&&Date.now()<windowDeadline){
        await sleep(500);
        current=appProcesses();
      }
      const fresh=current.find(process=>process.pid!==report.oldPid&&process.hwnd!==0);
      report.relaunchObservation={driverPid:driver.pid,windows:current,newWindow:fresh??null};
      // Этап restart независимо проверит версию, хеш и базу в автоматически открытом окне.
      event(fresh?'Обнаружено новое окно при работающем EdgeDriver':'За 90 секунд новое окно не появилось',report.relaunchObservation);
    }
  } else {
    await browser.$('//*[@data-testid="updates-card"]//button[normalize-space()="Проверить обновления"]').click();
    const upToDate=await helpers.waitText(browser,'[data-testid="updates-card"]',/Установлена последняя версия\./,60000);
    event('Обновлённая Kazna подтвердила последнюю версию публичного канала',{upToDate});
    await browser.saveScreenshot(join(evidence,'after-latest.png'));
    execFileSync('python',[process.env.KAZNA_QA_FIXTURE,'snapshot',dbPath,join(scratch,'after.sqlite')],{stdio:'inherit',windowsHide:true});
    await helpers.openSection(browser,'Операции');
    const field = name=>browser.$('[data-testid="'+name+'"]');
    await field('txn-bank-mode').waitForClickable({timeout:15000});
    if (await field('txn-bank-mode').getAttribute('aria-checked')==='false') await field('txn-bank-mode').click();
    await field('txn-bank-settings').waitForClickable({timeout:15000});
    await field('txn-bank-settings').click();
    await field('bank-transfer-toPeople').waitForDisplayed({timeout:15000});
    for (const group of ['toOwnBank','toMarketplace','toPeople','fromOwnBank','fromPeople']) {
      assert.equal(await field('bank-transfer-'+group).getAttribute('aria-checked'),'true',group);
    }
    await browser.saveScreenshot(join(evidence,'after-transfer-settings.png'));
    await field('bank-transfer-fromOwnBank').click();
    assert.equal(await field('bank-transfer-fromOwnBank').getAttribute('aria-checked'),'false');
    await browser.keys('Escape');
    await field('bank-transfer-apply').waitForExist({reverse:true,timeout:6000});
    assert.equal((await cmd('get_settings')).bank_transfer_settings,settings.bank_transfer_settings);
    event('В Операциях включены все пять групп. Отмена не изменила настройку');
    await helpers.openSettings(browser,'data');
    const toggle=await browser.$('input[name=vaultOn]');
    assert.equal(await toggle.isSelected(),false);
    await toggle.click();
    const save=await browser.$('//*[@data-testid="backup-card"]//button[normalize-space()="Сохранить сейчас"]');
    await save.waitForEnabled(); await save.click();
    const freshCopy=join(dirname(exe),'backups','Мой бюджет.ptreasury');
    await browser.waitUntil(async()=>existsSync(freshCopy) && (await save.getAttribute('aria-busy'))!=='true',{timeout:30000});
    const saved=await cmd('vault_inspect',{path:freshCopy}); assert.equal(saved.transactions,7); assert.equal(saved.accounts,3);
    assert.deepEqual(await cmd('list_accounts',{includeArchived:true}),accounts);
    await save.scrollIntoView({block:'center'}); await browser.saveScreenshot(join(evidence,'after-new-backup.png'));
    report.freshBackup=saved; event('Нажата «Сохранить сейчас», новая полная копия появилась в backups',saved);
  }
} catch(e){
  report.error=String(e.stack||e);
  try {if(browser&&!clicked) await browser.saveScreenshot(join(evidence,phase+'-error.png'));} catch{}
  if(browser&&!clicked) try{report.screen=(await browser.$('body').getText()).slice(-2500);}catch{}
  event('Ошибка проверки');
  throw e;
} finally {
  if(browser&&!clicked) try{await browser.deleteSession()}catch{}
  // Первую службу оставляем до очистки одноразовой ВМ. После проверки нового окна
  // сценарий использует отдельный порт; следующий этап сам закроет обнаруженную Kazna.
  if(clicked) driver.unref();
  else if(driver.exitCode===null&&driver.pid) driver.kill();
}
