import {test} from './fixtures'
import {NOW} from './mock'
test('preview', async ({page,backend}, info) => {
 const goal={id:1,title:'겨울에도 꾸준히 걷기',category:'운동',next:'점심 먹고 공원 한 바퀴 걷기',due:'2026-12-30',created_at:NOW,finished_at:null,deferred_on:null,steps:3,target:10,history:[{text:'저녁 산책 10분',at:NOW}]}
 backend.goals={date:'2026-12-14',revision:4,focus:1,pinned:false,undo:1,goals:[goal,{...goal,id:2,title:'이직 준비',category:'커리어',next:'포트폴리오 프로젝트 설명 다듬기',due:'2026-12-14',target:null,steps:0,history:[]},{...goal,id:3,title:'영어 회화 연습',category:'공부',next:'예문 세 개 소리 내어 읽기',deferred_on:'2026-12-14',due:null}]}
 await page.goto('/#peter/goals')
 await page.getByText(goal.next).waitFor()
 const shot=async (name:string)=>{await page.evaluate(()=>document.fonts.ready);await page.waitForTimeout(550);await page.screenshot({path:'test-results'+'/pg-'+info.project.name+'-'+name+'.png',scale:'css'})}
 await shot('list')
 await page.getByText('수정',{exact:true}).first().click()
 await shot('edit')
 await page.keyboard.press('Escape')
 await page.getByText('행동 완료',{exact:true}).first().click()
 await shot('advance')
})


