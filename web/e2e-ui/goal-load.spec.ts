import {test,expect} from './fixtures'
import {NOW} from './mock'
test('100 goals with 3000 steps', async({page,backend},info)=>{
 const goal={id:1,title:'걷기',category:'운동',next:'B'.repeat(160),due:'2026-12-13',created_at:NOW,finished_at:null,deferred_on:null,steps:30,target:50,history:Array.from({length:30},(_,i)=>({text:'가'.repeat(160),at:NOW-1000*i}))}
 backend.goals={date:'2026-12-14',revision:4100,focus:1,pinned:false,undo:1,goals:Array.from({length:100},(_,i)=>({...goal,id:i+1,title:'걷기 '+i,finished_at:i>50?NOW:null}))}
 await page.goto('/#peter/goals')
 await page.getByRole('button',{name:'목표 검색'}).click()
 const samples=[]
 for(let i=0;i<3;i++){
  const start=Date.now()
  await page.getByRole('searchbox').fill('걷기 99')
  await expect(page.getByRole('article')).toHaveCount(1)
  await page.getByRole('searchbox').fill('')
  await expect(page.getByText('다른 목표 50개')).toBeVisible()
  samples.push(Date.now()-start)
 }
 const count=await page.locator('.pg-history li').count()
 console.log(info.project.name,'hidden history rows',count,'filter/clear ms',samples)
 const card=page.getByRole('article',{name:'걷기 0',exact:true})
 await card.getByText('행동 기록 30건').click()
 await expect(card.getByRole('listitem')).toHaveCount(30)
})
