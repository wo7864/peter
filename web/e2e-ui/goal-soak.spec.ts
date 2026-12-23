import {test,expect} from './fixtures'
import {NOW} from './mock'
test('keep draft for 20 real polls',async({page,backend},info)=>{
 test.setTimeout(680000)
 const goal={id:1,title:'계속 작성',category:'공부',next:'책 읽기',due:null,created_at:NOW,finished_at:null,deferred_on:null,steps:0,target:10,history:[]}
 const initial={date:'2026-12-14',revision:1,focus:1,pinned:false,undo:null,goals:[goal]}
 backend.goals=initial
 await page.goto('/#peter/goals')
 await page.getByText('수정',{exact:true}).click()
 const field=page.getByRole('textbox',{name:'다음 행동',exact:true})
 await field.fill('집중해서 20쪽 읽기')
 const save=page.getByRole('button',{name:'저장',exact:true})
 const errors=[]
 page.on('pageerror',e=>errors.push(e.message))
 for(let i=1;i<=20;i++){
   if(i===3||i===10||i===18) backend.goals={...initial,revision:i,goals:[{...goal,target:10+i}]}
   if(i===15) backend.goals={...backend.goals,date:'2026-12-15'}
   if(i>=18) backend.goals.date='2026-12-15'
   await page.waitForResponse(r=>r.url().endsWith('/api/brief/goals')&&r.request().method()==='GET',{timeout:45000})
   await expect(field).toHaveValue('집중해서 20쪽 읽기')
   if([3,10,15,18].includes(i)){
     await expect(save).toBeDisabled()
     await page.getByRole('button',{name:/최신 목록으로 계속|확인했어요/}).click()
     await expect(page.getByLabel('목표 횟수 (선택)')).toHaveValue(String(backend.goals.goals[0].target))
   }
   await expect(save).toBeEnabled()
   expect(backend.goalCalls.length).toEqual(0)
   if(i%4===0)console.log(info.project.name, i, 'polls verified')
 }
 backend.goalReplies=[{...backend.goals,revision:19,goals:[{...goal,target:28,next:'집중해서 20쪽 읽기'}]}]
 await save.click()
 await expect(page.getByRole('dialog')).toHaveCount(0)
 expect(backend.goalCalls).toHaveLength(1)
 expect(backend.goalCalls[0]).toMatchObject({revision:18,date:'2026-12-15',change:{next:'집중해서 20쪽 읽기',target:28}})
 expect(errors).toEqual([])
})
