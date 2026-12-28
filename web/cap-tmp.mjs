import {chromium} from '@playwright/test'
const out=process.argv[2]
const b=await chromium.launch({channel:'chrome'})
const shots=[['peter','#peter'],['calendar','#calendar'],['ledger','#ledger'],['jobs','#jobs'],['tokens','#tokens'],['games','#games'],['settings','#more']]
for(const [dev,vp,mobile] of [['desktop',{width:1440,height:900},false],['mobile',{width:390,height:844},true]]){
 const ctx=await b.newContext({viewport:vp,deviceScaleFactor:mobile?2:1,hasTouch:mobile,isMobile:mobile,colorScheme:'dark'})
 const p=await ctx.newPage()
 await p.addInitScript(()=>{localStorage.setItem('peter.theme','dark')})
 for(const [n,h] of shots){
  await p.goto('http://127.0.0.1:5173/'+h); await p.waitForTimeout(2500)
  await p.screenshot({path:`${out}/${dev}-${n}.png`})
 }
 // chat
 await p.goto('http://127.0.0.1:5173/#peter'); await p.waitForTimeout(1500)
 if(mobile){await p.getByRole('button',{name:'메뉴 열기'}).click();await p.waitForTimeout(500);await p.screenshot({path:`${out}/mobile-drawer.png`});
   const btn=p.getByRole('navigation').locator('.m-drawer-item').nth(2); await btn.click()}
 else {await p.locator('.side-project').first().click()}
 await p.waitForTimeout(2500); await p.screenshot({path:`${out}/${dev}-chat.png`})
 await ctx.close()
}
await b.close()
