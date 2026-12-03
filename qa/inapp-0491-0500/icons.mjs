import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, writeFileSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const [phase, port, pid, exe, evidence] = process.argv.slice(2);
const pixels = join(evidence,'icons');
mkdirSync(pixels,{recursive:true});
async function until(read,timeout=30000){
  const end=Date.now()+timeout;
  let last;
  while(Date.now()<end){
    try { const value=await read(); if(value) return value; }
    catch(e){ last=String(e.message); }
    await delay(120);
  }
  throw new Error('Timed out: '+(last||String(read).slice(0,110)));
}
const page=await until(async()=>{
  const result=await fetch('http://127.0.0.1:'+port+'/json/list',{signal:AbortSignal.timeout(900)});
  if(!result.ok) return;
  return (await result.json()).find(t=>t.type==='page' && /tauri\.localhost/.test(t.url));
});
const ws=new WebSocket(page.webSocketDebuggerUrl);ws.binaryType='arraybuffer';
await new Promise((ok,fail)=>{ws.onopen=ok;ws.onerror=fail;});
const waiting=new Map();let seq=0;
ws.onmessage=({data})=>{
  const msg=JSON.parse(data);const call=waiting.get(msg.id);if(!call) return;
  waiting.delete(msg.id);
  if(msg.error)call.fail(new Error(msg.error.message));else call.ok(msg.result);
};
function cdp(method,params={}){
  const id=++seq;
  return new Promise((ok,fail)=>{waiting.set(id,{ok,fail});ws.send(JSON.stringify({id,method,params}));});
}
async function evaluate(fn,...args){
  const expression='('+fn.toString()+')(...'+JSON.stringify(args)+')';
  const result=await cdp('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true});
  if(result.exceptionDetails)throw new Error(result.exceptionDetails.exception?.description||result.exceptionDetails.text);
  return result.result.value;
}
const snapshot=()=>evaluate(async()=>{
  const call=(name,args={})=>window.__TAURI_INTERNALS__.invoke(name,args);
  const [app,accounts,journal,period]=await Promise.all([call('app_info'),call('list_accounts',{includeArchived:true}),call('list_transactions',{filter:{}}),call('period_summary',{from:'2026-11-10',to:'2026-12-09'})]);
  return {version:app.version,portable:app.portable,accounts:Object.fromEntries(accounts.map(a=>[a.name,a.balance])),journal:journal.items.sort((a,b)=>a.id.localeCompare(b.id)),count:journal.total,income:period.income,expense:period.expense};
});
const all=[];
async function observe(palette,theme,label){
  const fills=await until(()=>evaluate((p,t)=>{
    const doc=document.documentElement;
    if(doc.dataset.palette!==p||doc.dataset.theme!==t)return;
    const paths=[...document.querySelectorAll('.app-nav .brand-logo path')];
    if(paths.length===2)return paths.map(path=>getComputedStyle(path).fill);
  },palette,theme));
  const [tile,mark]=fills.map(color=>{
    assert.match(color,/^rgb\(\d+, \d+, \d+\)$/);
    return color.match(/\d+/g).map(n=>Number(n).toString(16).padStart(2,'0')).join('');
  });
  const text=execFileSync('powershell.exe',['-NoProfile','-NonInteractive','-ExecutionPolicy','RemoteSigned','-File',
    join(import.meta.dirname,'probe.ps1'),'-DataDir',pixels,'-AppPath',exe,'-AppPid',pid,'-Variant',palette+'-'+theme,
    '-Label',label,'-TileColor',tile,'-MarkColor',mark],{encoding:'utf8',timeout:40000,windowsHide:true});
  const resolved=JSON.parse(text);all.push(resolved);
  console.log(JSON.stringify(resolved));
  writeFileSync(join(evidence,'observations-'+phase+'.json'),JSON.stringify(all,null,2));
}
async function select(name,value){
  await until(()=>evaluate((n,v)=>{
    const el=document.querySelector('select[name="'+n+'"]');
    if(!el||!el.isConnected||getComputedStyle(el).display==='none')return false;
    if(el.value!==v){
      if(![...el.options].some(o=>o.value===v))throw Error('Unknown option '+v);
      el.focus();
      el.value=v;el.dispatchEvent(new Event('change',{bubbles:true}));
    }
    return true;
  },name,value));
}
try {
  await until(()=>evaluate(()=>Boolean(document.querySelector('main h1')&&window.__TAURI_INTERNALS__?.invoke)));
  const baseline=await snapshot();
  assert.equal(baseline.version,'0.50.0');assert.equal(baseline.portable,false);assert.equal(baseline.count,7);
  assert.deepEqual(baseline.accounts,{'Учебная карта Рубин':1973456,'Учебные наличные':43211,'Учебный доллар':5775});
  assert.deepEqual([baseline.income,baseline.expense],[123456,47039]);
  const priorFile=join(evidence,'icon-budget.json');
  if(phase==='matrix')writeFileSync(priorFile,JSON.stringify(baseline,null,2));
  else assert.deepEqual(baseline,JSON.parse(readFileSync(priorFile,'utf8')));
  if(phase==='persist'){
    await observe('cobalt','dark','restart-cobalt-dark');
  }else{
    await until(()=>evaluate(()=>{
      const item=[...document.querySelectorAll('nav button')].find(b=>b.ariaLabel==='Настройки'||b.textContent.trim()==='Настройки');
      if(!item)return false;item.click();return true;
    }));
    await until(()=>evaluate(()=>{
      const tab=document.querySelector('[data-testid="settings-tab-appearance"]');
      if(!tab)return false;if(tab.getAttribute('aria-selected')!=='true')tab.click();return true;
    }));
    for(const palette of ['petrol','plum','cobalt']){
      await select('uiPalette',palette);
      for(const theme of ['light','dark']){
        await select('uiTheme',theme);
        const label=palette+'-'+theme;
        await observe(palette,theme,label);
        const screenshot=await cdp('Page.captureScreenshot',{format:'png'});
        writeFileSync(join(pixels,label+'-settings.png'),Buffer.from(screenshot.data,'base64'));
      }
    }
    assert.equal(new Set(all.map(o=>o.tile)).size,6);
  }
  assert.deepEqual(await snapshot(),baseline);
}finally{ws.close();}
