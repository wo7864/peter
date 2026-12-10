import { useState } from 'react'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import { BottomSheet } from '../../shared/ui/BottomSheet'
import { Icon } from '../../shared/ui/icons'
import { IconButton, TopBar } from '../../shared/ui/TopBar'
import { UsageBadge } from '../usage/UsageBadge'
import { useChatStore } from './store'

const SOCKET_LABEL = { connecting: '연결 중', open: '연결됨', closed: '연결 끊김' } as const

/** 휴대폰 대화 화면의 상단 바와 정보 시트에 필요한 값. */
export interface ChatHeaderProps {
  title: string
  model: string | null
  usage: AccountUsage[]
  /** 열려 있는 화면·브라우저 패널 탭 수. */
  panelCount: number
  /** 뒤로 가기 버튼 이름(예: 프로젝트 목록). */
  backLabel: string
  onBack: () => void
  /** 이 프로젝트의 스레드 목록을 연다. */
  onThreads: () => void
  onOpenPanel: (kind: 'emulator' | 'browser' | null) => void
  /** 작업 폴더가 있는 대화면 변경 사항(diff) 화면을 연다. */
  onOpenChanges?: () => void
  /** 코디네이터 대화면 대화 비우기 동작을 제공한다. */
  onClear?: () => void
  /** 프로젝트 대화면 컨텍스트(맥락 구성·메모리·검색 결과) 화면을 연다. */
  onOpenContext?: () => void
}

/** `‹ 제목 / 모델 · 연결 상태 ▣ ⋯`. ⋯은 토큰·사용량·중단·새 대화를 모은 시트를 연다. */
export function ChatHeader({
  title,
  model,
  usage,
  panelCount,
  backLabel,
  onBack,
  onThreads,
  onOpenPanel,
  onOpenChanges,
  onClear,
  onOpenContext,
  onCancel,
}: ChatHeaderProps & { onCancel: () => void }) {
  const socket = useChatStore((state) => state.socket)
  const running = useChatStore((state) => state.running)
  const tokens = useChatStore((state) => state.usage)
  const [info, setInfo] = useState(false)

  return (
    <>
      <TopBar
        title={title}
        back={{ label: backLabel, onBack }}
        subtitle={
          <>
            {model && <span className="m-ellipsis">{model}</span>}
            <span className="chat-socket" data-state={socket}>
              {SOCKET_LABEL[socket]}
            </span>
            {running && <span className="chat-working">작업 중</span>}
          </>
        }
        actions={
          <>
            {panelCount > 0 && (
              <IconButton label={`화면 패널 ${panelCount}개 보기`} onClick={() => onOpenPanel(null)}>
                <Icon name="screen" />
              </IconButton>
            )}
            <IconButton label="스레드" onClick={onThreads}>
              <Icon name="chat" />
            </IconButton>
            <IconButton label="대화 정보" onClick={() => setInfo(true)}>
              <Icon name="more" size={24} strokeWidth={3} />
            </IconButton>
          </>
        }
      />
      {info && (
        <BottomSheet title="대화 정보" onClose={() => setInfo(false)}>
          <dl className="chat-info">
            <dt>모델</dt>
            <dd>{model ?? '—'}</dd>
            <dt>연결</dt>
            <dd>
              <span className="chat-socket" data-state={socket}>
                {SOCKET_LABEL[socket]}
              </span>
            </dd>
            <dt>이번 대화 토큰</dt>
            <dd>
              입력 {tokens.input.toLocaleString()} · 출력 {tokens.output.toLocaleString()}
            </dd>
          </dl>
          {usage.length > 0 && (
            <div className="chat-info-usage">
              <UsageBadge usages={usage} />
            </div>
          )}
          <div className="chat-info-actions">
            {running && (
              <button
                type="button"
                className="danger"
                onClick={() => {
                  onCancel()
                  setInfo(false)
                }}
              >
                <Icon name="stop" size={18} /> 작업 중단
              </button>
            )}
            <button type="button" onClick={() => onOpenPanel('emulator')}>
              <Icon name="screen" size={18} /> 에뮬레이터 화면 열기
            </button>
            <button type="button" onClick={() => onOpenPanel('browser')}>
              <Icon name="globe" size={18} /> 브라우저 열기
            </button>
            {onOpenContext && (
              <button
                type="button"
                onClick={() => {
                  setInfo(false)
                  onOpenContext()
                }}
              >
                <Icon name="layers" size={18} /> 컨텍스트 보기
              </button>
            )}
            {onClear && (
              <button
                type="button"
                onClick={() => {
                  setInfo(false)
                  onClear()
                }}
              >
                <Icon name="rotate" size={18} /> 대화 비우기
              </button>
            )}
            {onOpenChanges && (
              <button
                type="button"
                onClick={() => {
                  setInfo(false)
                  onOpenChanges()
                }}
              >
                <Icon name="folder" size={18} /> 변경 사항 보기
              </button>
            )}
          </div>
        </BottomSheet>
      )}
    </>
  )
}
