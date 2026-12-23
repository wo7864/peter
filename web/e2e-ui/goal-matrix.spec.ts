import {test,expect} from './fixtures'
import {NOW} from './mock'
for(const [width,height] of [[320,480],[360,640],[390,844],[414,450],[520,350],[540,800],[768,1024],[844,390],[1024,768],[1440,900]]) for(const theme of ['dark','light']) {
 test(theme+' '+width+'x'+height,async({page,backend})=>{
  await page.setViewportSize({width,height})
  const goal={id:1,title:'제주 올레길 걷기 '.repeat(8),category:'A'.repeat(20),next:'B'.repeat(160),due:'2026-12-13',created_at:NOW,finished_at:null,deferred_on:null,steps:10000,target:9999,history:[{text:'가'.repeat(160),at:NOW}]}
  backend.goals={date:'2026-12-14',revision:4,focus:1,pinned:false,undo:1,goals:[goal]}
  await page.goto('/#peter/goals')
  await page.getByText('행동 기록 10000건').click()
  await page.evaluate(theme=>{document.documentElement.dataset.theme=theme;document.documentElement.style.setProperty('--fs','18px','important');document.documentElement.style.setProperty('--fs-narrow','18px','important')},theme)
  await page.evaluate(()=>document.fonts.ready)
  const check=async(name:string)=>{
   const overflow=await page.locator('.pt-scroll,.pt-goals,.pg-card,.pg-undo,.pt-goal-modal,.pg-fields,.pg-summary,.pg-conflict,.pg-buttons').evaluateAll(els=>els.filter(x=>x.clientWidth&&x.scrollWidth>x.clientWidth+1).map(x=>[x.className,x.scrollWidth,x.clientWidth]))
   expect.soft(overflow,name).toEqual([])
  }
  await check('card')
  await page.getByRole('button',{name:'수정',exact:true}).click()
  const dialog=page.getByRole('dialog')
  await dialog.waitFor()
  await check('edit')
  await dialog.getByLabel('목표 횟수 (선택)').fill('10000')
  await check('error')
  await dialog.getByLabel('목표 횟수 (선택)').fill('2')
  backend.goals={...backend.goals,revision:5,goals:[{...goal,next:'C'.repeat(160)}]}
  await dialog.getByRole('button',{name:'저장'}).click()
  await dialog.getByRole('alert').waitFor()
  await check('conflict')
  if([320,540].includes(width))await page.screenshot({path:'test-results/check-'+theme+width+'.png',scale:'css'})
  await page.keyboard.press('Escape')
  await dialog.getByRole('button',{name:'입력 버리기'}).click()
  await page.getByRole('button',{name:'행동 완료',exact:true}).click()
  await dialog.getByText('어떻게 기록할까요?').waitFor()
  await check('advance')
  await dialog.getByLabel('내일 같은 행동 반복하기').check()
  await expect(dialog.getByText('완료 기록')).toBeEnabled()
 })
}
