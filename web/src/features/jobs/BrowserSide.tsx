import { useState, type CSSProperties } from 'react'
import { patchJson, postJson } from '../../shared/api/http'
import { Icon } from '../../shared/ui/icons'
import { SideGrip } from '../../shared/ui/SideGrip'
import { useSideWidth } from '../../shared/ui/sideWidth'
import { CdpBrowserPane } from '../workspace/TabBody'
import { siteLabel, type Application, type Filled, type Site } from './model'

interface Props {
  site: Site
  /** 지원 화면을 연 공고. 없으면 로그인하려고 연 것이다. */
  item: Application | null
  syncing: boolean
  onSync: () => void
  run: (job: () => Promise<unknown>, done?: string) => Promise<boolean>
  onClose: () => void
}

/** 내장 브라우저. 로그인이 필요할 때와 지원 화면을 채울 때만 보인다. */
export function BrowserSide({ site, item, syncing, onSync, run, onClose }: Props) {
  const [result, setResult] = useState<Filled | null>(null)
  const resize = useSideWidth('peter.jobs.browser.width', { initial: 760, max: 1600 })
  const fill = () =>
    run(async () => {
      if (item) setResult(await postJson<Filled>(`/api/jobs/applications/${item.id}/fill`))
    })
  return (
    <aside className="lt jb-side jb-browser" aria-label={item ? `${item.company} 지원 화면` : `${siteLabel(site)} 로그인`} style={{ '--lt-w': `${resize.width}px` } as CSSProperties}>
      <SideGrip side={resize} label="브라우저" />
      <div className="lt-head">
        <b>{item ? `${item.company} 지원` : `${siteLabel(site)} 로그인`}</b>
        <button type="button" aria-label="닫기" title="닫기" onClick={onClose}>
          <Icon name="close" size={18} />
        </button>
      </div>
      <div className="jb-guide">
        {item ? (
          <>
            <p>아래에서 지원 버튼을 눌러 지원서를 연 뒤, 빈 칸을 채우세요. 동의 체크와 제출은 직접 합니다.</p>
            <div>
              <button type="button" className="jb-primary" onClick={() => void fill()}>
                빈 칸 채우기
              </button>
              <button type="button" onClick={() => void run(() => patchJson(`/api/jobs/applications/${item.id}`, { status: 'applied' }), '지원함으로 바꿨습니다').then((ok) => ok && onClose())}>
                제출했어요
              </button>
            </div>
            {result && <p role="status">{describe(result)}</p>}
          </>
        ) : (
          <>
            <p>직접 로그인하세요. Peter는 비밀번호를 저장하지 않고 이 로그인 상태만 다시 씁니다.</p>
            <div>
              <button type="button" className="jb-primary" disabled={syncing} onClick={onSync}>
                {syncing ? '읽는 중…' : '로그인했어요, 동기화'}
              </button>
            </div>
          </>
        )}
      </div>
      <CdpBrowserPane />
    </aside>
  )
}

function describe(result: Filled): string {
  const parts = [result.filled.length > 0 ? `${result.filled.join(', ')} 채움` : '채울 빈 칸이 없습니다']
  if (result.left.length > 0) parts.push(`직접 쓸 칸: ${result.left.join(', ')}`)
  if (result.checks > 0) parts.push(`확인할 체크박스 ${result.checks}개`)
  return parts.join(' · ')
}
